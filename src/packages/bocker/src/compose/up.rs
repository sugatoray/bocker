//! `compose up`: images, containers in dependency order, and the options of
//! the command.

use std::{collections::BTreeSet, fs, time::Duration};

use anyhow::{Context, Result, ensure};
use clap::Args;
use fs2::FileExt;

use super::{
    attached::{self, Interrupted},
    build,
    model::{Project, order},
    project::Loaded,
    resources::ensure_networks,
    service::await_dependencies,
};
use crate::{
    containers::Create,
    networks::Joining,
    registry::{self, PullPolicy},
    store::Store,
};

#[derive(Args)]
pub struct Up {
    /// Leave the containers running in the background
    #[arg(short, long)]
    detach: bool,
    #[arg(long)]
    build: bool,
    #[arg(long)]
    force_recreate: bool,
    /// Stop every container when one ends, and exit with its status
    #[arg(long, conflicts_with = "detach")]
    abort_on_container_exit: bool,
    /// Stop every container when one fails, and exit with its status
    #[arg(long, conflicts_with_all = ["detach", "abort_on_container_exit"])]
    abort_on_container_failure: bool,
    /// Exit with this service's status; implies --abort-on-container-exit
    #[arg(
        long,
        value_name = "SERVICE",
        conflicts_with_all = ["detach", "abort_on_container_failure"]
    )]
    exit_code_from: Option<String>,
    /// Show the output of this service only; may be repeated
    #[arg(
        long,
        value_name = "SERVICE",
        conflicts_with_all = ["detach", "attach_dependencies"]
    )]
    attach: Vec<String>,
    /// Show the output of the named services' dependencies too
    #[arg(long, conflicts_with = "detach")]
    attach_dependencies: bool,
    /// Don't show the output of this service; may be repeated
    #[arg(long, value_name = "SERVICE", conflicts_with = "detach")]
    no_attach: Vec<String>,
    /// Show output without the container's name before each line
    #[arg(long, conflicts_with = "detach")]
    no_log_prefix: bool,
    /// Seconds before SIGKILL when an attached up stops its containers
    #[arg(
        short = 't',
        long,
        allow_negative_numbers = true,
        conflicts_with = "detach"
    )]
    timeout: Option<i64>,
    pub(super) services: Vec<String>,
}

/// What a start reports to, and whether it should go on.
pub struct Hooks<'a> {
    pub cancelled: &'a dyn Fn() -> bool,
    /// Called with a service and its container before that is started.
    pub starting: &'a dyn Fn(&str, &str) -> Result<()>,
    pub started: &'a dyn Fn(&str),
}

/// Keeps another `up` or `down` of the project out.
pub fn lock_project(store: &Store, name: &str) -> Result<fs::File> {
    let directory = store.root.join("compose");
    fs::create_dir_all(&directory)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(name))?;
    FileExt::lock_exclusive(&file)?;
    Ok(file)
}

/// Stops a container that is about to be removed. Without a grace period of
/// its own it gets a second.
pub fn stop_soon(store: &Store, container: &str) -> Result<()> {
    let grace = store.resolve_container(container)?.stop_timeout;
    store.stop_or_restart(container, None, grace.or(Some(1)), false)
}

/// The services to start: `names` with their dependencies, or all.
pub fn selection(loaded: &mut Loaded, names: &[String]) -> Result<Vec<String>> {
    loaded.project.activate(names);
    loaded.project.require(names)?;
    let selected: Vec<String> = order(&loaded.project, names)?
        .into_iter()
        .map(str::to_owned)
        .collect();
    ensure!(!selected.is_empty(), "no service selected");
    for service in &selected {
        loaded.resolve_environment(service)?;
    }
    Ok(selected)
}

/// The start of some services of a project.
pub struct Start<'a> {
    store: &'a Store,
    loaded: &'a Loaded,
    services: &'a [String],
    /// The project's containers from before.
    existing: BTreeSet<String>,
    build: bool,
    recreate: bool,
}

impl<'a> Start<'a> {
    pub fn new(
        store: &'a Store,
        loaded: &'a Loaded,
        services: &'a [String],
        build: bool,
        force_recreate: bool,
    ) -> Result<Self> {
        let existing = store
            .project_containers(&loaded.name)?
            .into_iter()
            .map(|container| container.name)
            .collect();
        Ok(Self {
            store,
            loaded,
            services,
            existing,
            build,
            recreate: force_recreate || build,
        })
    }

    /// Builds and pulls the images of the containers to create.
    pub fn prepare_images(&self) -> Result<()> {
        for service in self.services {
            let container = self.loaded.container(service);
            if self.recreate || !self.existing.contains(&container) {
                self.loaded
                    .prepare_image(self.store, service, self.build, None)?;
            }
        }
        Ok(())
    }

    /// Creates and starts the containers. If one fails, the new ones are
    /// removed again.
    pub fn run(&self, hooks: &Hooks) -> Result<()> {
        let names: Vec<&str> = self.services.iter().map(String::as_str).collect();
        let Loaded { project, name, .. } = self.loaded;
        ensure_networks(self.store, project, name, &names)?;
        let mut created = Vec::new();
        let result = names
            .iter()
            .try_for_each(|service| self.start(service, hooks, &mut created));
        if let Err(error) = &result
            && !error.is::<Interrupted>()
        {
            for container in created.iter().rev() {
                if self.store.resolve_container(container).is_err() {
                    continue; // Someone else removed it.
                }
                let _ = self.store.stop(container, Duration::from_secs(1));
                if let Err(error) = self.store.remove(container) {
                    eprintln!("bocker: could not roll back {container}: {error:#}");
                }
            }
        }
        result
    }

    fn start(&self, service: &str, hooks: &Hooks, created: &mut Vec<String>) -> Result<()> {
        let Self { store, loaded, .. } = self;
        let Loaded { project, name, .. } = loaded;
        ensure!(!(hooks.cancelled)(), Interrupted);
        let container = loaded.container(service);
        let exists = self.existing.contains(&container);
        if exists && self.recreate {
            stop_soon(store, &container)?;
            store.remove(&container)?;
        }
        if !exists || self.recreate {
            let options = loaded.create_options(store, service)?;
            created.push(loaded.create(store, service, &options)?);
        }
        (hooks.starting)(service, &container)?;
        await_dependencies(store, project, name, service, hooks.cancelled)?;
        let key = store.resolve_container(&container)?.key;
        if store.state(&key)?["status"] != "running" {
            ensure!(
                store.start(&container, true, false)?.success(),
                "could not start {container}; see compose logs"
            );
        }
        (hooks.started)(&container);
        Ok(())
    }
}

impl Project {
    /// Checks that the project has all of these services.
    pub fn require(&self, names: &[String]) -> Result<()> {
        for name in names {
            ensure!(self.services.contains_key(name), "no such service: {name}");
        }
        Ok(())
    }
}

impl Loaded {
    pub fn container(&self, service: &str) -> String {
        self.project.services[service].name(&self.name, service)
    }

    pub fn resolve_environment(&mut self, service: &str) -> Result<()> {
        self.project
            .services
            .get_mut(service)
            .context("unknown service")?
            .resolve_environment(&self.variables, &self.directory)
            .with_context(|| format!("service {service}"))
    }

    pub fn prepare_image(
        &self,
        store: &Store,
        service: &str,
        build: bool,
        pull: Option<registry::PullPolicy>,
    ) -> Result<()> {
        let config = &self.project.services[service];
        let image = config.image(&self.name, service);
        let build = build || config.always_builds();
        let ensure = |policy| {
            registry::ensure_image(
                store,
                &image,
                policy,
                false,
                config.platform.as_deref(),
                false,
            )
        };
        let pull = pull.map_or_else(|| config.pull_policy(), Ok)?;
        if config.build.is_none() {
            return ensure(pull);
        }
        // A newer image in the registry comes before a new build.
        if matches!(pull, PullPolicy::Always) && config.image.is_some() && !build {
            match ensure(pull) {
                Ok(()) => return Ok(()),
                Err(error) => eprintln!("bocker: warning: building {image} instead: {error:#}"),
            }
        }
        if build || store.index()?.lookup(&image)?.is_none() {
            self.build(store, service, &build::Options::default())?;
        }
        ensure(PullPolicy::Never)
    }

    pub fn create_options(&self, store: &Store, service: &str) -> Result<Create> {
        self.project.services[service].create(store, self, service)
    }

    /// Creates a container for a service and joins it to the service's other
    /// networks, with the aliases and address that `options` has for the
    /// first one or without.
    pub fn create(&self, store: &Store, service: &str, options: &Create) -> Result<String> {
        let container = store.create(options, None)?;
        let joined = self.project.services[service]
            .attachments(&self.project, service)?
            .into_iter()
            .skip(1)
            .try_for_each(|extra| {
                let named = !options.network_aliases.is_empty();
                let joining = Joining {
                    aliases: if named { extra.aliases } else { Vec::new() },
                    ip: extra.ip.filter(|_| named),
                    mac: extra.mac.filter(|_| named),
                    gw_priority: extra.gw_priority,
                };
                store.connect_network(&extra.network, &container, joining)
            })
            .and_then(|()| self.project.services[service].add_files(store, self, &container));
        if joined.is_err() {
            let _ = store.remove(&container);
        }
        joined.map(|()| container)
    }
}

pub fn run(store: &Store, mut loaded: Loaded, options: Up) -> Result<i32> {
    ensure!(
        options.timeout.is_none_or(|timeout| timeout >= -1),
        "stop timeout must be -1 or nonnegative"
    );
    let selected = selection(&mut loaded, &options.services)?;
    let project = &loaded.project;
    let watched: Vec<&String> = options
        .attach
        .iter()
        .chain(&options.no_attach)
        .chain(&options.exit_code_from)
        .collect();
    for name in watched {
        project.require(std::slice::from_ref(name))?;
        ensure!(
            selected.contains(name),
            "service {name:?} is not one that this up starts"
        );
    }
    let lock = lock_project(store, &loaded.name)?;
    let start = Start::new(
        store,
        &loaded,
        &selected,
        options.build,
        options.force_recreate,
    )?;
    start.prepare_images()?;
    if options.detach {
        start.run(&Hooks {
            cancelled: &|| false,
            starting: &|_, _| Ok(()),
            started: &|container| println!("{container}"),
        })?;
        return Ok(0);
    }
    let named =
        |service: &String| options.services.is_empty() || options.services.contains(service);
    let shown = |service: &String| {
        !options.no_attach.contains(service)
            && if options.attach.is_empty() {
                options.attach_dependencies || named(service)
            } else {
                options.attach.contains(service)
            }
    };
    let chosen = |service: &String| options.exit_code_from.as_ref() == Some(service);
    let prefix = format!("{}-", loaded.name);
    let services = selected
        .iter()
        .filter(|service| shown(service) || chosen(service))
        .map(|service| {
            let container = loaded.container(service);
            let label = container.strip_prefix(&prefix).unwrap_or(&container);
            attached::Watched {
                service: service.clone(),
                label: label.to_owned(),
                shown: shown(service),
            }
        })
        .collect();
    let stop: Vec<String> = selected
        .iter()
        .rev()
        .filter(|service| named(service) || chosen(service))
        .map(|service| loaded.container(service))
        .collect();
    let abort = if options.abort_on_container_failure {
        attached::Abort::OnFailure
    } else if options.abort_on_container_exit || options.exit_code_from.is_some() {
        attached::Abort::OnExit
    } else {
        attached::Abort::Never
    };
    attached::follow(
        store,
        attached::Options {
            services,
            stop,
            abort,
            exit_code_from: options.exit_code_from.clone(),
            prefix: !options.no_log_prefix,
            timeout: options.timeout,
        },
        |hooks| {
            let result = start.run(hooks);
            // Other commands on the project needn't wait for the end.
            drop(lock);
            result
        },
    )
}

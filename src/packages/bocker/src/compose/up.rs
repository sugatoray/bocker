//! `compose up`: images, containers in dependency order, and the options of
//! the command.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use clap::Args;
use fs2::FileExt;

use super::{
    attached::{self, Interrupted},
    build,
    create::Creation,
    dry_run,
    lifecycle::check_timeout,
    model::{Project, order},
    owned::{self, active},
    project::Loaded,
    quiet,
    resources::ensure_networks,
    say,
    service::await_dependencies,
    tell,
};
use crate::{
    containers::{Container, Create},
    networks::Joining,
    registry::{self, PullPolicy},
    store::Store,
};

#[derive(Args)]
pub struct Up {
    /// Leave the containers running in the background
    #[arg(short, long)]
    detach: bool,
    #[command(flatten)]
    creation: Creation,
    /// Replace the containers of the services that the named ones depend on
    #[arg(long, conflicts_with = "no_recreate")]
    always_recreate_deps: bool,
    /// Create the containers without starting them
    #[arg(long)]
    no_start: bool,
    /// When to pull the images [default: what each service says]
    #[arg(long, value_enum)]
    pull: Option<PullPolicy>,
    /// Give a container that is replaced new anonymous volumes
    #[arg(short = 'V', long)]
    renew_anon_volumes: bool,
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
    /// Seconds before SIGKILL when up stops or replaces a container
    #[arg(short = 't', long, allow_negative_numbers = true)]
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

impl Hooks<'_> {
    pub fn none() -> Self {
        Self {
            cancelled: &|| false,
            starting: &|_, _| Ok(()),
            started: &|_| (),
        }
    }
}

/// Where the images come from.
#[derive(Clone, Copy, Default)]
pub struct Images {
    /// Whether to build them: always, never, or if they are missing.
    pub build: Option<bool>,
    /// Instead of what each service says.
    pub pull: Option<PullPolicy>,
    /// Whether to hide the pulls, and the builds.
    pub quiet: bool,
    pub quiet_build: bool,
}

/// Which of the existing containers a new one replaces.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Recreate {
    Never,
    /// Those whose service or image changed.
    #[default]
    Changed,
    Always,
}

/// What a start does.
pub struct Plan {
    pub images: Images,
    /// For the services that the command is about.
    pub recreate: Recreate,
    /// For those that they depend on.
    pub dependencies: Recreate,
    pub renew_volumes: bool,
    /// Whether the containers start, or are only created.
    pub start: bool,
    /// Seconds before SIGKILL for a container that is replaced.
    pub timeout: Option<i64>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            images: Images::default(),
            recreate: Recreate::default(),
            dependencies: Recreate::default(),
            renew_volumes: false,
            start: true,
            timeout: None,
        }
    }
}

/// Keeps another `up` or `down` of the project out.
pub fn lock_project(store: &Store, name: &str) -> Result<Option<fs::File>> {
    if dry_run() {
        return Ok(None);
    }
    let directory = store.root.join("compose");
    fs::create_dir_all(&directory)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(name))?;
    FileExt::lock_exclusive(&file)?;
    Ok(Some(file))
}

/// Stops a container that is about to be removed. Without a `timeout` or a
/// grace period of its own it gets a second.
pub fn stop_soon(store: &Store, container: &str, timeout: Option<i64>) -> Result<()> {
    let grace = store.resolve_container(container)?.stop_timeout;
    store.stop_or_restart(container, None, timeout.or(grace).or(Some(1)), false)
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
    /// The services that the command is about, or none for all.
    named: &'a [String],
    /// The services' containers from before.
    existing: BTreeMap<String, Container>,
    plan: Plan,
    /// The services whose containers were replaced.
    replaced: RefCell<BTreeSet<&'a str>>,
}

impl<'a> Start<'a> {
    pub fn new(
        store: &'a Store,
        loaded: &'a Loaded,
        services: &'a [String],
        named: &'a [String],
        plan: Plan,
    ) -> Result<Self> {
        Ok(Self {
            store,
            loaded,
            services,
            named,
            existing: loaded.service_containers(store)?,
            plan,
            replaced: RefCell::default(),
        })
    }

    fn recreate(&self, service: &str) -> Recreate {
        if self.named.is_empty() || self.named.iter().any(|name| name == service) {
            self.plan.recreate
        } else {
            self.plan.dependencies
        }
    }

    /// Builds and pulls the images of the containers to create, and those
    /// that can have changed since a container was made.
    pub fn prepare_images(&self) -> Result<()> {
        for service in self.services {
            if let Some(container) = self.existing.get(service) {
                let keeps = self.recreate(service) == Recreate::Never
                    || (self.recreate(service) == Recreate::Changed
                        && !self.may_change(service, container)?);
                if keeps {
                    continue;
                }
            }
            self.loaded
                .prepare_image(self.store, service, self.plan.images)?;
        }
        Ok(())
    }

    /// Whether the image of an existing container can become another one.
    fn may_change(&self, service: &str, container: &Container) -> Result<bool> {
        let config = &self.loaded.project.services[service];
        let Images { build, pull, .. } = self.plan.images;
        let pull = pull.map_or_else(|| config.pull_policy(), Ok)?;
        Ok(matches!(pull, PullPolicy::Always)
            || build == Some(true)
            || config.always_builds()
            || self.loaded.outdated(self.store, service, container)?)
    }

    /// Whether a new container takes the place of this one.
    fn replaces(&self, service: &str, container: &Container) -> Result<bool> {
        Ok(match self.recreate(service) {
            Recreate::Never => false,
            Recreate::Always => true,
            Recreate::Changed => {
                let replaced = self.replaced.borrow();
                let shares = self.loaded.project.services[service].shares_with();
                shares.iter().any(|name| replaced.contains(name.as_str()))
                    || self.loaded.outdated(self.store, service, container)?
            }
        })
    }

    /// The anonymous volumes of a container, by their place in it.
    fn anonymous_volumes(&self, container: &Container) -> Result<BTreeMap<String, String>> {
        let mut kept = BTreeMap::new();
        for mount in &container.mounts {
            if let Some(name) = &mount.name
                && self
                    .store
                    .volume(name)?
                    .is_some_and(|volume| volume.anonymous())
            {
                kept.insert(mount.destination.clone(), name.clone());
            }
        }
        Ok(kept)
    }

    /// Creates and starts the containers. If one fails, the new ones are
    /// removed again, except those that replaced another.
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

    fn start(&self, service: &'a str, hooks: &Hooks, created: &mut Vec<String>) -> Result<()> {
        let Self { store, loaded, .. } = self;
        let Loaded { project, name, .. } = loaded;
        ensure!(!(hooks.cancelled)(), Interrupted);
        let existing = self.existing.get(service);
        let container = match existing {
            Some(container) if !self.replaces(service, container)? => container.name.clone(),
            _ => self.create(service, existing, created)?,
        };
        if !self.plan.start {
            return Ok(());
        }
        if dry_run() {
            let runs = match existing {
                Some(old) if !self.replaced.borrow().contains(service) => active(store, old)?,
                _ => false,
            };
            let state = if runs { "Running" } else { "Started" };
            say(format_args!("Container {container} {state}"));
            return Ok(());
        }
        (hooks.starting)(service, &container)?;
        await_dependencies(store, project, name, service, hooks.cancelled)?;
        owned::start(store, &container)?;
        (hooks.started)(&container);
        Ok(())
    }

    /// Creates the container of a service, in place of `old` if there is one.
    fn create(
        &self,
        service: &'a str,
        old: Option<&Container>,
        created: &mut Vec<String>,
    ) -> Result<String> {
        let Self { store, loaded, .. } = self;
        if dry_run() {
            let container = loaded.container(service);
            let state = if old.is_some() {
                self.replaced.borrow_mut().insert(service);
                "Recreated"
            } else {
                "Created"
            };
            say(format_args!("Container {container} {state}"));
            return Ok(container);
        }
        let mut options = loaded.create_options(store, service)?;
        options.labels.extend(loaded.service_labels(service)?);
        if let Some(old) = old {
            if !self.plan.renew_volumes {
                options.kept_volumes = self.anonymous_volumes(old)?;
            }
            stop_soon(store, &old.name, self.plan.timeout)?;
            store.remove(&old.name)?;
            self.replaced.borrow_mut().insert(service);
        }
        let container = loaded.create(store, service, &options)?;
        if old.is_some() {
            say(format_args!("Container {container} Recreated"));
        } else {
            created.push(container.clone());
            if !self.plan.start {
                say(format_args!("Container {container} Created"));
            }
        }
        Ok(container)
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

/// Says which image a pull would fetch. Fails if the registry doesn't have it.
pub fn would_pull(
    store: &Store,
    image: &str,
    policy: PullPolicy,
    platform: Option<&str>,
) -> Result<()> {
    if registry::needs_pull(store, image, policy, platform)? {
        registry::fetch_manifest(store, image, false, false)
            .with_context(|| format!("pull {image}"))?;
        say(format_args!("Image {image} Pulled"));
    }
    Ok(())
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

    pub fn prepare_image(&self, store: &Store, service: &str, images: Images) -> Result<()> {
        let config = &self.project.services[service];
        let image = config.image(&self.name, service);
        let build = images.build.unwrap_or_else(|| config.always_builds());
        let ensure = |policy| {
            if dry_run() {
                return would_pull(store, &image, policy, config.platform.as_deref());
            }
            registry::ensure_image(
                store,
                &image,
                policy,
                false,
                config.platform.as_deref(),
                images.quiet || quiet(),
            )
        };
        let pull = images.pull.map_or_else(|| config.pull_policy(), Ok)?;
        if config.build.is_none() {
            return ensure(pull);
        }
        if images.build == Some(false) {
            // No registry has an image that the files don't name.
            return ensure(match config.image {
                Some(_) => pull,
                None => PullPolicy::Never,
            });
        }
        // A newer image in the registry comes before a new build.
        if matches!(pull, PullPolicy::Always) && config.image.is_some() && !build {
            match ensure(pull) {
                Ok(()) => return Ok(()),
                Err(error) => eprintln!("bocker: warning: building {image} instead: {error:#}"),
            }
        }
        if build || store.index()?.lookup(&image)?.is_none() {
            self.build(store, service, &build::Options::quiet(images.quiet_build))?;
            if dry_run() {
                return Ok(());
            }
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
    check_timeout(options.timeout)?;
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
    let creation = &options.creation;
    let plan = Plan {
        images: creation.images(options.pull),
        recreate: creation.recreate(),
        dependencies: if options.always_recreate_deps {
            Recreate::Always
        } else {
            creation.unforced()
        },
        renew_volumes: options.renew_anon_volumes,
        start: !options.no_start,
        timeout: options.timeout,
    };
    let start = Start::new(store, &loaded, &selected, &options.services, plan)?;
    start.prepare_images()?;
    loaded.settle_orphans(store, creation.remove_orphans, options.timeout)?;
    if options.no_start {
        start.run(&Hooks::none())?;
        return Ok(0);
    }
    if dry_run() {
        start.run(&Hooks::none())?;
        if !options.detach {
            say(format_args!(
                "end of 'compose up' output, interactive run is not supported in dry-run mode"
            ));
        }
        return Ok(0);
    }
    if options.detach {
        start.run(&Hooks {
            cancelled: &|| false,
            starting: &|_, _| Ok(()),
            started: &|container| tell(container),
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

//! `compose up`: images, containers in dependency order, and the options of
//! the command.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use clap::Args;
use fs2::FileExt;

use super::{
    attached::{self, Interrupted},
    build,
    create::Creation,
    dependencies::{self, Awaited, Condition},
    down, dry_run,
    lifecycle::check_timeout,
    model::{Project, order},
    owned::{self, Numbered, active},
    project::Loaded,
    quiet,
    resources::ensure_networks,
    say, scale,
    service::await_dependencies,
    tell,
    watch::{self, Watcher},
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
    /// Wait until the containers run, or are healthy if they have a health
    /// check; implies --detach
    #[arg(
        long,
        conflicts_with_all = [
            "abort_on_container_exit",
            "abort_on_container_failure",
            "exit_code_from",
            "attach",
            "attach_dependencies",
        ]
    )]
    wait: bool,
    /// Follow the files of develop.watch, as compose watch does
    #[arg(short, long, conflicts_with_all = ["detach", "wait"])]
    watch: bool,
    /// Seconds after which --wait gives up; 0 is no limit
    #[arg(long, value_name = "SECONDS", allow_negative_numbers = true)]
    wait_timeout: Option<i64>,
    pub(super) services: Vec<String>,
}

/// What a start reports to, and whether it should go on.
pub struct Hooks<'a> {
    pub cancelled: &'a dyn Fn() -> bool,
    /// Called with a container before it is started.
    pub starting: &'a dyn Fn(&str) -> Result<()>,
    /// Called with a container that runs, and whether it did not before.
    pub started: &'a dyn Fn(&str, bool),
}

impl Hooks<'_> {
    pub fn none() -> Self {
        Self {
            cancelled: &|| false,
            starting: &|_| Ok(()),
            started: &|_, _| (),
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

/// One of the containers that a service will have.
struct Replica {
    number: u32,
    name: String,
    old: Option<Container>,
    /// Whether the old container stays.
    kept: bool,
}

/// What happens to the containers of a service.
struct Step<'a> {
    service: &'a str,
    replicas: Vec<Replica>,
    /// Those that are too many, which go first.
    surplus: Vec<Container>,
}

/// The start of some services of a project.
pub struct Start<'a> {
    store: &'a Store,
    loaded: &'a Loaded,
    services: &'a [String],
    /// The services that the command is about, or none for all.
    named: &'a [String],
    /// The services' containers from before.
    existing: BTreeMap<String, Vec<Numbered>>,
    plan: Plan,
    steps: Vec<Step<'a>>,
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
            steps: Vec::new(),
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
    /// that can have changed since a container was made. Then it decides what
    /// happens to each container.
    pub fn prepare(&mut self) -> Result<()> {
        for service in self.services {
            if !self.keeps_all(service)? {
                self.loaded
                    .prepare_image(self.store, service, self.plan.images)?;
            }
        }
        let mut existing = std::mem::take(&mut self.existing);
        // The services whose first container becomes another one.
        let mut moved = BTreeSet::new();
        for service in self.services {
            let old = existing.remove(service).unwrap_or_default();
            let step = self.step(service, old, &mut moved)?;
            self.steps.push(step);
        }
        Ok(())
    }

    /// Whether no container is created, whatever the images turn out to be.
    fn keeps_all(&self, service: &str) -> Result<bool> {
        let wanted = self.loaded.project.services[service].replicas() as usize;
        let containers = self.existing.get(service).map_or(&[][..], Vec::as_slice);
        if containers.len() < wanted {
            return Ok(false);
        }
        Ok(wanted == 0
            || match self.recreate(service) {
                Recreate::Never => true,
                Recreate::Always => false,
                Recreate::Changed => !self.may_change(service, containers)?,
            })
    }

    /// Whether the image of an existing container can become another one.
    fn may_change(&self, service: &str, containers: &[Numbered]) -> Result<bool> {
        let config = &self.loaded.project.services[service];
        let Images { build, pull, .. } = self.plan.images;
        let pull = pull.map_or_else(|| config.pull_policy(), Ok)?;
        if matches!(pull, PullPolicy::Always) || build == Some(true) || config.always_builds() {
            return Ok(true);
        }
        for container in containers {
            if self.loaded.outdated(self.store, service, container)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Decides which of the `old` containers of a service stay, are replaced
    /// or go, and the numbers of the new ones.
    fn step(
        &self,
        service: &'a str,
        old: Vec<Numbered>,
        moved: &mut BTreeSet<&'a str>,
    ) -> Result<Step<'a>> {
        let config = &self.loaded.project.services[service];
        let recreate = self.recreate(service);
        let shares = config.shares_with();
        let replaced = recreate == Recreate::Always
            || (recreate == Recreate::Changed
                && shares.iter().any(|name| moved.contains(name.as_str())));
        let first = old.first().map(|container| container.record.id.clone());
        let highest = old.last().map_or(0, |container| container.number);
        let mut found = Vec::with_capacity(old.len());
        for container in old {
            let replaced = replaced
                || (recreate == Recreate::Changed
                    && self.loaded.outdated(self.store, service, &container)?);
            found.push((replaced, container));
        }
        // Those that are still right stay, and then those with low numbers.
        found.sort_by_key(|(replaced, container)| (*replaced, container.number));
        let wanted = config.replicas() as usize;
        let surplus = found.split_off(wanted.min(found.len()));
        found.sort_by_key(|(_, container)| container.number);
        let mut replicas: Vec<Replica> = found
            .into_iter()
            .map(|(replaced, Numbered { number, record })| Replica {
                number,
                name: if replaced {
                    self.loaded.container(service, number)
                } else {
                    record.name.clone()
                },
                old: Some(record),
                kept: !replaced,
            })
            .collect();
        let missing = (wanted - replicas.len()) as u32;
        replicas.extend((1..=missing).map(|next| Replica {
            number: highest + next,
            name: self.loaded.container(service, highest + next),
            old: None,
            kept: false,
        }));
        let stays = |replica: &Replica| {
            replica.kept && replica.old.as_ref().map(|old| &old.id) == first.as_ref()
        };
        if first.is_some() && !replicas.first().is_some_and(stays) {
            moved.insert(service);
        }
        Ok(Step {
            service,
            replicas,
            surplus: surplus
                .into_iter()
                .rev()
                .map(|(_, container)| container.record)
                .collect(),
        })
    }

    /// The containers that there will be, with their services.
    fn containers(&self) -> impl DoubleEndedIterator<Item = (&'a str, &str)> {
        self.steps.iter().flat_map(|step| {
            let replicas = step.replicas.iter();
            replicas.map(|replica| (step.service, replica.name.as_str()))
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
        let result = self
            .steps
            .iter()
            .try_for_each(|step| self.start(step, hooks, &mut created));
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

    fn start(&self, step: &Step, hooks: &Hooks, created: &mut Vec<String>) -> Result<()> {
        let Self { store, loaded, .. } = self;
        let service = step.service;
        ensure!(!(hooks.cancelled)(), Interrupted);
        for container in &step.surplus {
            down::remove(store, &container.name, self.plan.timeout, false)?;
        }
        for replica in step.replicas.iter().filter(|replica| !replica.kept) {
            self.create(service, replica, created)?;
        }
        if !self.plan.start {
            return Ok(());
        }
        for (place, replica) in step.replicas.iter().enumerate() {
            let container = &replica.name;
            if dry_run() {
                let runs = match &replica.old {
                    Some(old) if replica.kept => active(store, old)?,
                    _ => false,
                };
                let state = if runs { "Running" } else { "Started" };
                say(format_args!("Container {container} {state}"));
                continue;
            }
            ensure!(!(hooks.cancelled)(), Interrupted);
            (hooks.starting)(container)?;
            if place == 0 {
                await_dependencies(store, loaded, service, hooks.cancelled)?;
            }
            let started = owned::start(store, container)?;
            (hooks.started)(container, started);
        }
        Ok(())
    }

    /// Creates a container of a service, in place of the old one if there is
    /// one.
    fn create(&self, service: &str, replica: &Replica, created: &mut Vec<String>) -> Result<()> {
        let Self { store, loaded, .. } = self;
        let Replica {
            number, name, old, ..
        } = replica;
        if dry_run() {
            let state = if old.is_some() {
                "Recreated"
            } else {
                "Created"
            };
            say(format_args!("Container {name} {state}"));
            return Ok(());
        }
        let mut options = loaded.create_options(store, service, *number)?;
        options
            .labels
            .extend(loaded.service_labels(service, *number)?);
        if let Some(old) = old {
            if !self.plan.renew_volumes {
                options.kept_volumes = self.anonymous_volumes(old)?;
            }
            stop_soon(store, &old.name, self.plan.timeout)?;
            store.remove(&old.name)?;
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
        Ok(())
    }
}

/// Waits until these containers of services run or are healthy. Those of a
/// service that another one waits for to complete must do that. Gives up
/// after `limit` seconds, unless it isn't positive.
pub fn wait<'a>(
    store: &Store,
    project: &Project,
    containers: impl Iterator<Item = (&'a str, &'a str)>,
    limit: i64,
) -> Result<()> {
    if dry_run() {
        for (_, container) in containers {
            say(format_args!("Container {container} Healthy"));
        }
        return Ok(());
    }
    let jobs: BTreeSet<&str> = project
        .services
        .values()
        .flat_map(|config| config.depends_on.needs())
        .filter(|need| need.condition == Some(Condition::Completed))
        .map(|need| need.service)
        .collect();
    let awaited = containers
        .map(|(service, container)| Awaited {
            service: service.to_owned(),
            container: container.to_owned(),
            condition: if jobs.contains(service) {
                Condition::Completed
            } else {
                Condition::Ready
            },
            required: true,
        })
        .collect();
    let seconds = u64::try_from(limit).unwrap_or(0);
    let began = Instant::now();
    let over = || seconds > 0 && began.elapsed() >= Duration::from_secs(seconds);
    match dependencies::wait(store, awaited, &over) {
        Err(error) if error.is::<Interrupted>() => {
            let message = format!("application not healthy after {seconds}s");
            Err(dependencies::Failed(message).into())
        }
        result => result,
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
    /// The name of the container of a service with this number.
    pub fn container(&self, service: &str, number: u32) -> String {
        self.project.services[service].name(&self.name, service, number)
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

    pub fn create_options(&self, store: &Store, service: &str, number: u32) -> Result<Create> {
        self.project.services[service].create(store, self, service, number)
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
    let limit = options.wait_timeout.unwrap_or(0);
    ensure!(limit >= 0, "--wait-timeout must be a non-negative integer");
    let scales = scale::options(&options.creation.scale)?;
    let selected = selection(&mut loaded, &options.services)?;
    loaded.project.set_replicas(&scales, &selected)?;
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
    let mut watcher = if options.watch {
        let watcher = Watcher::new(store, &loaded, &selected)?;
        Some(watcher.marked(options.creation.quiet_build))
    } else {
        None
    };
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
    let mut start = Start::new(store, &loaded, &selected, &options.services, plan)?;
    start.prepare()?;
    loaded.settle_orphans(store, creation.remove_orphans, options.timeout)?;
    if options.no_start {
        start.run(&Hooks::none())?;
        return Ok(0);
    }
    if dry_run() {
        start.run(&Hooks::none())?;
        if options.wait {
            wait(store, &loaded.project, start.containers(), limit)?;
        } else if !options.detach {
            watch::end_dry_run("up");
        }
        return Ok(0);
    }
    if options.detach || options.wait {
        start.run(&Hooks {
            cancelled: &|| false,
            starting: &|_| Ok(()),
            started: &|container, _| tell(container),
        })?;
        // Other commands on the project needn't wait for the end.
        drop(lock);
        if options.wait {
            wait(store, &loaded.project, start.containers(), limit)?;
        }
        return Ok(0);
    }
    let has = |names: &[String], service: &str| names.iter().any(|name| name == service);
    let named = |service: &str| options.services.is_empty() || has(&options.services, service);
    let shown = |service: &str| {
        !has(&options.no_attach, service)
            && if options.attach.is_empty() {
                options.attach_dependencies || named(service)
            } else {
                has(&options.attach, service)
            }
    };
    let chosen = |service: &str| options.exit_code_from.as_deref() == Some(service);
    let prefix = format!("{}-", loaded.name);
    let services = start
        .containers()
        .filter(|(service, _)| shown(service) || chosen(service))
        .map(|(service, container)| attached::Watched {
            service: service.to_owned(),
            container: container.to_owned(),
            label: container
                .strip_prefix(&prefix)
                .unwrap_or(container)
                .to_owned(),
            shown: shown(service),
        })
        .collect();
    let stop: Vec<String> = start
        .containers()
        .rev()
        .filter(|(service, _)| named(service) || chosen(service))
        .map(|(_, container)| container.to_owned())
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
        watcher.as_mut(),
    )
}

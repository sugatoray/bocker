//! `compose run` and `compose exec`: one-off commands for a service.

use std::{
    io::{IsTerminal, stdin, stdout},
    path::PathBuf,
    process::Stdio,
};

use anyhow::{Context, Result, ensure};
use clap::Args;
use serde_yaml_ng::Value;

use super::{
    dry_run,
    model::{Arguments, Environment, bind_source, volume_mapping},
    project::Loaded,
    resources::ensure_networks,
    say,
    service::await_dependencies,
    up::{Hooks, Images, Plan, Recreate, Start, lock_project, selection},
    variables::Variables,
};
use crate::{
    containers::{Client, ExecSpec, exit_status, identity::new_id},
    registry::PullPolicy,
    status_code,
    store::Store,
};

/// How a command is connected to the terminal. Compose asks for one by
/// default, where there is one.
#[derive(Args)]
struct Terminal {
    /// Keep standard input open
    #[arg(
        short,
        long,
        hide = true,
        num_args = 0..=1,
        require_equals = true,
        default_value_t = true,
        default_missing_value = "true",
        action = clap::ArgAction::Set
    )]
    interactive: bool,
    #[arg(short, long, hide = true, conflicts_with = "no_tty")]
    tty: bool,
    /// Don't allocate a terminal (default when there is none)
    #[arg(short = 'T', long, visible_alias = "no-TTY")]
    no_tty: bool,
}

impl Terminal {
    fn tty(&self) -> bool {
        self.tty || (!self.no_tty && stdin().is_terminal() && stdout().is_terminal())
    }
}

#[derive(Args)]
pub struct Run {
    // `-p` publishes ports here, so the project's name has only its long form.
    #[arg(long, id = "project_name", value_name = "PROJECT_NAME", hide = true)]
    _project_name: Option<String>,
    /// Build the service's image first
    #[arg(long)]
    build: bool,
    #[arg(long)]
    cap_add: Vec<String>,
    #[arg(long)]
    cap_drop: Vec<String>,
    /// Leave the container running in the background and print its name
    #[arg(short, long)]
    detach: bool,
    /// Replace the entrypoint, and drop the service's command
    #[arg(long)]
    entrypoint: Option<String>,
    /// Set a variable; without a value, take it from the project's variables
    #[arg(short, long, value_name = "KEY[=VALUE]")]
    env: Vec<String>,
    /// Read variables from a file, below those of -e
    #[arg(long, value_name = "FILE")]
    env_from_file: Vec<PathBuf>,
    #[arg(short, long, value_name = "KEY=VALUE")]
    label: Vec<String>,
    /// Name the container
    #[arg(long)]
    name: Option<String>,
    /// Don't start the services that this one depends on
    #[arg(long)]
    no_deps: bool,
    /// Keep the containers of those services, even if they changed
    #[arg(long)]
    no_recreate: bool,
    /// Publish a port of the container
    #[arg(
        short = 'p',
        long,
        value_name = "PORT",
        conflicts_with = "service_ports"
    )]
    publish: Vec<crate::containers::ports::PortSpec>,
    /// Publish the service's ports, which are left out by default
    #[arg(short = 'P', long)]
    service_ports: bool,
    /// When to pull the image [default: what the service says]
    #[arg(long, value_enum)]
    pull: Option<PullPolicy>,
    /// Print only what the command prints
    #[arg(short, long)]
    quiet: bool,
    /// Don't print the pulled images
    #[arg(long)]
    quiet_pull: bool,
    /// Print nothing of a build, except the output of a step that fails
    #[arg(long)]
    quiet_build: bool,
    /// Remove the containers of services that the files no longer have
    #[arg(long)]
    remove_orphans: bool,
    /// Remove the container when the command ends
    #[arg(long)]
    rm: bool,
    #[command(flatten)]
    terminal: Terminal,
    /// Give the container the service's names on its networks
    #[arg(long)]
    use_aliases: bool,
    #[arg(short, long, value_name = "USER[:GROUP]")]
    user: Option<String>,
    /// Mount another volume or folder
    #[arg(short = 'v', long, value_name = "[SOURCE:]TARGET[:OPTIONS]")]
    volume: Vec<String>,
    #[arg(short, long)]
    workdir: Option<String>,
    pub(super) service: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

#[derive(Args)]
pub struct Exec {
    /// Run the command in the background
    #[arg(short, long)]
    detach: bool,
    /// Set a variable; without a value, take it from the project's variables
    #[arg(short, long, value_name = "KEY[=VALUE]")]
    env: Vec<String>,
    #[command(flatten)]
    terminal: Terminal,
    #[arg(short, long, value_name = "USER[:GROUP]")]
    user: Option<String>,
    #[arg(short, long)]
    workdir: Option<String>,
    service: String,
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

/// The values of `-e` options. A name that is unset everywhere is left out.
fn variables(options: &[String], variables: &Variables) -> Result<Vec<(String, String)>> {
    options
        .iter()
        .map(|option| {
            let (name, value) = match option.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (option.as_str(), variables.get(option)),
            };
            ensure!(!name.is_empty(), "invalid environment variable: {option}");
            Ok(value.map(|value| (name.to_owned(), value)))
        })
        .filter_map(Result::transpose)
        .collect()
}

pub fn exec(store: &Store, loaded: &Loaded, options: Exec) -> Result<i32> {
    let service = &options.service;
    loaded.project.require(std::slice::from_ref(service))?;
    let container = loaded.container(service);
    let running = store
        .project_containers(&loaded.name)?
        .iter()
        .find(|record| record.name == container)
        .map(|record| store.state(&record.key))
        .transpose()?
        .is_some_and(|state| state["status"] == "running");
    ensure!(running, "service {service:?} is not running");
    if dry_run() {
        ensure!(
            options.detach,
            "interactive exec is not supported in dry-run mode"
        );
        return Ok(0);
    }
    let spec = ExecSpec {
        args: options.command,
        tty: !options.detach && options.terminal.tty(),
        user: options.user,
        env: variables(&options.env, &loaded.variables)?
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect(),
        workdir: options.workdir,
        privileged: false,
    };
    if options.detach {
        return store.exec_detached(&container, &spec).map(|()| 0);
    }
    let (mut command, files) = store.exec_command(&container, &spec)?;
    if !options.terminal.interactive {
        command.stdin(Stdio::null());
    }
    let code = status_code(command.status()?);
    match files.failure(code) {
        Some(failure) => exit_status(Err(failure.into())),
        None => Ok(code),
    }
}

/// Adds the capabilities in `more` to one list and takes them off the other.
fn capabilities(list: &mut Vec<String>, opposite: &mut Vec<String>, more: &[String]) {
    list.extend_from_slice(more);
    opposite.retain(|name| !more.contains(name));
}

pub fn run(store: &Store, mut loaded: Loaded, mut options: Run) -> Result<i32> {
    if options.quiet {
        super::be_quiet();
    }
    let service = options.service.clone();
    let mut services = selection(&mut loaded, std::slice::from_ref(&service))?;
    services.retain(|name| *name != service);
    if options.no_deps {
        services.clear();
    }
    for label in &options.label {
        ensure!(label.contains('='), "label must be set as KEY=VALUE");
    }

    let mut environment = Vec::new();
    let explicit = variables(&options.env, &loaded.variables)?;
    // As in Docker, the first file with a variable wins.
    for file in options.env_from_file.iter().rev() {
        environment.extend(loaded.variables.read(file, &|name| {
            explicit
                .iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })?);
    }
    environment.extend(explicit);

    let volumes: Vec<String> = loaded.project.volumes.keys().cloned().collect();
    let config = loaded
        .project
        .services
        .get_mut(&service)
        .context("unknown service")?;
    if let Environment::Mapping(values) = &mut config.environment {
        values.extend(
            environment
                .into_iter()
                .map(|(name, value)| (name, Value::String(value))),
        );
    }
    if let Some(entrypoint) = &options.entrypoint {
        config.entrypoint = Some(Arguments::Words(shell_words::split(entrypoint)?));
        config.command = Some(Arguments::Words(Vec::new()));
    }
    if !options.command.is_empty() {
        config.command = Some(Arguments::Words(options.command));
    }
    capabilities(&mut config.cap_add, &mut config.cap_drop, &options.cap_add);
    capabilities(&mut config.cap_drop, &mut config.cap_add, &options.cap_drop);
    config.user = options.user.or(config.user.take());
    config.working_dir = options.workdir.or(config.working_dir.take());
    config.restart = None;
    if !options.service_ports {
        config.ports.clear();
    }
    // A volume of the project goes by its name in the file.
    options.volume.retain(|volume| {
        let own = volume_mapping(volume)
            .is_ok_and(|(source, _)| !bind_source(source) && volumes.iter().any(|v| v == source));
        if own {
            config.volumes.push(volume.clone().into());
        }
        !own
    });

    {
        let _lock = lock_project(store, &loaded.name)?;
        loaded.settle_orphans(store, options.remove_orphans, None)?;
        if !services.is_empty() {
            let recreate = if options.no_recreate {
                Recreate::Never
            } else {
                Recreate::Changed
            };
            let plan = Plan {
                images: Images {
                    quiet: options.quiet || options.quiet_pull,
                    quiet_build: options.quiet || options.quiet_build,
                    ..Default::default()
                },
                recreate,
                ..Default::default()
            };
            let start = Start::new(store, &loaded, &services, &[], plan)?;
            start.prepare_images()?;
            start.run(&Hooks {
                cancelled: &|| false,
                starting: &|_, _| Ok(()),
                started: &|container| say(format_args!("Container {container} Started")),
            })?;
        }
        let images = Images {
            build: options.build.then_some(true),
            pull: options.pull,
            quiet: options.quiet || options.quiet_pull,
            quiet_build: options.quiet || options.quiet_build,
        };
        loaded.prepare_image(store, &service, images)?;
        ensure_networks(store, &loaded.project, &loaded.name, &[&service])?;
    }
    let container = match options.name {
        Some(name) => name,
        None => format!("{}-{service}-run-{}", loaded.name, &new_id()?[..12]),
    };
    if dry_run() {
        say(format_args!("Container {container} Created"));
        ensure!(
            options.detach,
            "interactive run is not supported in dry-run mode"
        );
        println!("{container}");
        return Ok(0);
    }
    if !options.no_deps {
        await_dependencies(store, &loaded.project, &loaded.name, &service, &|| false)?;
    }

    let mut create = loaded.create_options(store, &service)?;
    create.name = Some(container);
    create.tty = options.terminal.tty();
    create.interactive = options.terminal.interactive;
    create.publish.extend(options.publish);
    create.mounts.extend(options.volume);
    if !options.use_aliases {
        create.network_aliases.clear();
        create.ip = None;
        create.mac_address = None;
    }
    create.labels.extend(options.label);
    create.labels.extend(loaded.one_off_labels(&service));
    let container = loaded.create(store, &service, &create)?;
    let record = store.resolve_container(&container)?;
    if options.detach {
        let status = store.start_detached(&record, create.interactive, options.rm)?;
        if status.success() {
            println!("{container}");
        }
        return Ok(status_code(status));
    }
    crate::cli::run_attached(
        store,
        &record.id,
        create.interactive,
        Client {
            auto_remove: options.rm,
            ..Default::default()
        },
    )
}

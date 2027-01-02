//! The full command line, where Bocker runs containers itself (Linux).

mod build;
mod exec;
mod images;
mod logs;
mod port;
mod run;

#[allow(unused_imports)]
use crate::*;
use std::{os::unix::process::ExitStatusExt, path::PathBuf, process::ExitStatus};

use anyhow::{Context, Result, ensure};
use clap::{
    Parser, Subcommand,
    error::{ContextKind, ContextValue, ErrorKind},
};
use containers::identity::NoSuchContainer;
pub(crate) use run::{attach, run_attached};
use store::Store;

#[derive(Parser)]
#[command(
    version,
    disable_version_flag = true,
    about = "Build and run Linux container images with Bocker"
)]
pub(crate) struct Cli {
    /// Print the version
    // Docker's short form, and clap's own, which Bocker had first.
    #[arg(short = 'v', long, visible_short_alias = 'V', action = clap::ArgAction::Version)]
    version: (),
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum SystemAction {
    /// Serve the Docker Engine API on a Unix socket for Docker clients
    Service {
        /// unix:///PATH (default: $XDG_RUNTIME_DIR/bocker/docker.sock), or
        /// vsock://:PORT in the Bocker VM; repeat to serve on several
        #[arg(short = 'H', long)]
        host: Vec<String>,
        /// Relay each connection to the Engine API at unix:///PATH or
        /// vsock://CID:PORT, such as the Bocker VM's (default with
        /// BOCKER_HOST=vsock://CID:PORT: vsock://CID:2375)
        #[arg(long, value_name = "ADDRESS", conflicts_with_all = ["install", "uninstall"])]
        forward: Option<String>,
        /// Exit after this long with no open connections (such as 10m),
        /// for socket activation
        #[arg(long, value_name = "DURATION")]
        idle_timeout: Option<String>,
        /// Install and enable systemd user units that start the service on
        /// demand (idle timeout 10m unless given)
        #[arg(long, conflicts_with = "uninstall")]
        install: bool,
        /// Disable and remove the systemd user units
        #[arg(long)]
        uninstall: bool,
    },
    /// Show events from the store, as docker system events does
    Events(events::Options),
    /// Show the engine's settings and what the store holds
    Info(system::FormatOptions),
    /// Show the disk space that images, containers, volumes and caches use
    Df(system::UsageOptions),
    /// Remove stopped containers, unused networks, images and build cache
    Prune(system::PruneOptions),
}

#[derive(Subcommand)]
enum Action {
    /// Pull a compatible image from an OCI registry
    Pull(images::PullOptions),
    /// Push a tagged local image to an OCI registry
    Push(registry::Push),
    /// Search Docker Hub or a registry for repositories
    Search(registry::search::Search),
    /// Log in to an OCI registry
    Login(registry::Login),
    /// Create, annotate and push multi-platform manifest lists
    Manifest {
        #[command(subcommand)]
        command: image::manifest_list::ManifestAction,
    },
    /// Serve and manage a local container registry
    Registry {
        #[command(subcommand)]
        command: local_registry::Action,
    },
    /// Remove saved credentials for an OCI registry
    Logout {
        #[arg(default_value = "docker.io")]
        registry: String,
    },
    /// Build an image from a Dockerfile and a local context
    Build(Box<builder::Build>),
    /// Manage a Compose project
    Compose(compose::Compose),
    /// Manage the build cache
    Builder {
        #[command(subcommand)]
        command: builder::cache::BuilderAction,
    },
    /// Find and manage rootless BuildKit for docker build
    Buildkit {
        #[command(subcommand)]
        command: buildkit::BuildkitAction,
    },
    /// Show the published ports for a running container
    Port(port::PortOptions),
    /// Show events from the store: containers, images, networks and volumes
    Events(events::Options),
    /// Manage Bocker as a service
    System {
        #[command(subcommand)]
        command: SystemAction,
    },
    /// Show the versions of the Bocker client and engine
    Version(system::FormatOptions),
    /// Show the engine's settings and what the store holds
    Info(system::FormatOptions),
    /// Manage the Linux VM that Bocker on macOS and Windows runs containers in
    Machine {
        #[command(subcommand)]
        command: machine::Action,
    },
    /// Open the browser interface for this computer's containers
    Ui(crate::desktop::ui::Options),
    /// Serve commands from Bocker clients on macOS and Windows (runs in the Bocker VM)
    #[command(hide = true)]
    GuestAgent {
        /// unix:PATH or vsock:PORT
        #[arg(long, required_unless_present = "stdio", conflicts_with = "stdio")]
        listen: Option<String>,
        /// Serve one command on standard input and output (WSL)
        #[arg(long)]
        stdio: bool,
        /// Where a service of the guest listens: PORT=ADDRESS, repeatable
        #[arg(long, value_name = "PORT=ADDRESS")]
        service: Vec<String>,
        /// The named pipe that takes a request to power the guest off
        #[arg(long, value_name = "PIPE", conflicts_with = "stdio")]
        power: Option<PathBuf>,
        /// Run this program instead of bocker (for tests)
        #[arg(long, hide = true)]
        exec: Option<PathBuf>,
    },
    /// The shell that `bocker ui` shows (runs in the Bocker VM)
    #[command(hide = true)]
    InternalShell,
    #[command(hide = true)]
    InternalLoopback,
    /// Shares the `/dev/shm` of a container, as a hook of the runtime
    #[command(hide = true)]
    InternalShareMemory { pid: i64, bundle: PathBuf },
    #[command(hide = true)]
    InternalPortProxy { bundle: PathBuf },
    /// Works on files as root of a user namespace, for `rm`, `cp` and others
    #[command(hide = true)]
    InternalAsContainerRoot {
        caller: i32,
        task: std::ffi::OsString,
    },
    /// Changes files of a container as its root, for `compose watch`
    #[command(hide = true)]
    InternalUpdateFiles { users: PathBuf },
    /// Forwards the Bocker VM's ports to this computer (macOS)
    #[command(hide = true)]
    InternalPortForwarder { directory: PathBuf },
    /// Carries one connection to a guest service on standard input and
    /// output, starting the service first (WSL)
    #[command(hide = true)]
    InternalRelay {
        service: crate::engine_api::wsl_relay::Service,
    },
    /// Starts a command in a container and waits for its end, for `exec`
    #[command(hide = true)]
    InternalExec {
        #[arg(long)]
        terminal: bool,
        container: String,
        id: String,
        process: PathBuf,
    },
    #[command(hide = true)]
    InternalMonitor { name: String, execution: String },
    /// Runs the runtime for a foreground client, and outlives that client
    #[command(hide = true)]
    InternalKeeper {
        name: String,
        execution: String,
        client: u32,
    },
    #[command(hide = true)]
    InternalNetworkHolder {
        #[arg(long)]
        join_userns: Option<PathBuf>,
    },
    #[command(hide = true)]
    InternalNetworkRequest { body: String },
    /// Load a Docker archive or OCI image layout from a file or stdin
    Load(images::LoadOptions),
    /// Export local images as a Docker or OCI archive
    Save(image::save::Save),
    /// Create an image from a root filesystem archive
    Import(image::Import),
    /// Show the recorded history of an image
    History(image::History),
    /// List imported images
    Images(image::list::Options),
    /// Manage networks
    Network {
        #[command(subcommand)]
        command: networks::Action,
    },
    /// Manage volumes
    Volume {
        #[command(subcommand)]
        command: volumes::Action,
    },
    /// Manage images
    Image {
        #[command(subcommand)]
        command: ImageAction,
    },
    /// Create a local tag that refers to an existing image
    Tag { source: String, target: String },
    /// Remove one or more local images or tags
    Rmi(image::remove::Options),
    /// Create a container without starting it
    Create(run::CreateOptions),
    /// Change container resource limits and restart policies
    Update(containers::Update),
    /// Copy files between a container and the local filesystem
    Cp(containers::files::Copy),
    /// List a container's processes
    Top(containers::Top),
    /// Display container resource usage
    Stats(containers::Stats),
    /// Connect to a detached container
    Attach(containers::Attach),
    /// Change a container name without restarting it
    Rename { container: String, new_name: String },
    /// Freeze all processes in one or more running containers
    Pause {
        #[arg(required = true, value_name = "CONTAINER")]
        names: Vec<String>,
    },
    /// Resume processes in one or more paused containers
    Unpause {
        #[arg(required = true, value_name = "CONTAINER")]
        names: Vec<String>,
    },
    /// Create an image from a container's changes
    Commit(containers::files::Commit),
    /// Inspect changes to a container's filesystem
    Diff { container: String },
    /// Export a container's filesystem as a tar archive
    Export(containers::files::Export),
    /// Manage containers
    Container {
        #[command(subcommand)]
        command: ContainerAction,
    },
    /// Create and start a container
    Run(run::RunOptions),
    /// Run with the current directory mounted at /workspace
    Workspace(run::WorkspaceOptions),
    /// Start existing containers
    Start(StartOptions),
    /// Send a stop signal and wait before forcing shutdown
    Stop(StopOptions),
    /// Stop and start one or more containers
    Restart(StopOptions),
    /// Remove containers
    Rm(RemoveOptions),
    /// Send a signal to one or more running containers
    Kill(KillOptions),
    /// Wait for containers and print their exit codes
    Wait(WaitOptions),
    /// List containers
    Ps(containers::PsOptions),
    /// Show details of containers, images, networks and volumes
    Inspect(engine_api::inspect::Options),
    /// Execute a command in a running container
    Exec(exec::ExecOptions),
    /// Read the saved stdout and stderr of a container
    Logs(logs::LogsOptions),
}

#[derive(Subcommand)]
enum ImageAction {
    /// Build an image from a Dockerfile and a local context
    Build(Box<builder::Build>),
    /// Load a Docker archive or OCI image layout from a file or stdin
    Load(images::LoadOptions),
    /// List imported images
    #[command(alias = "list")]
    Ls(image::list::Options),
    /// Pull a compatible image from an OCI registry
    Pull(images::PullOptions),
    /// Push a tagged local image to an OCI registry
    Push(registry::Push),
    /// Export local images as a Docker or OCI archive
    Save(image::save::Save),
    /// Create an image from a root filesystem archive
    Import(image::Import),
    /// Show the recorded history of an image
    History(image::History),
    /// Create a local tag that refers to an existing image
    Tag { source: String, target: String },
    /// Show details of one or more images
    Inspect(engine_api::inspect::ImageOptions),
    /// Remove one or more local images or tags
    #[command(alias = "remove")]
    Rm(image::remove::Options),
    /// Remove unused local images
    Prune(image::prune::Options),
}

#[derive(clap::Args)]
struct KillOptions {
    /// Signal to send
    #[arg(short, long, default_value = "KILL")]
    signal: String,
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

#[derive(clap::Args)]
struct WaitOptions {
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

#[derive(Subcommand)]
enum ContainerAction {
    /// Create a container without starting it
    Create(run::CreateOptions),
    /// Create and start a container
    Run(run::RunOptions),
    /// Execute a command in a running container
    Exec(exec::ExecOptions),
    /// Read the saved stdout and stderr of a container
    Logs(logs::LogsOptions),
    /// Show the published ports for a running container
    Port(port::PortOptions),
    /// Change container resource limits and restart policies
    Update(containers::Update),
    /// Send a signal to one or more running containers
    Kill(KillOptions),
    /// Wait for containers and print their exit codes
    Wait(WaitOptions),
    /// List containers
    #[command(visible_aliases = ["list", "ps"])]
    Ls(containers::PsOptions),
    /// Show the configuration and state of one or more containers
    Inspect(engine_api::inspect::ContainerOptions),

    /// Start existing containers
    Start(StartOptions),
    /// Send a stop signal and wait before forcing shutdown
    Stop(StopOptions),
    /// Stop and start one or more containers
    Restart(StopOptions),
    /// Remove containers
    Rm(RemoveOptions),
    /// Remove stopped containers
    Prune(containers::Prune),
    /// Copy files between a container and the local filesystem
    Cp(containers::files::Copy),
    /// List a container's processes
    Top(containers::Top),
    /// Display container resource usage
    Stats(containers::Stats),
    /// Connect to a detached container
    Attach(containers::Attach),
    /// Change a container name without restarting it
    Rename { container: String, new_name: String },
    /// Freeze all processes in one or more running containers
    Pause {
        #[arg(required = true, value_name = "CONTAINER")]
        names: Vec<String>,
    },
    /// Resume processes in one or more paused containers
    Unpause {
        #[arg(required = true, value_name = "CONTAINER")]
        names: Vec<String>,
    },
    /// Create an image from a container's changes
    Commit(containers::files::Commit),
    /// Inspect changes to a container's filesystem
    Diff { container: String },
    /// Export a container's filesystem as a tar archive
    Export(containers::files::Export),
}

#[derive(clap::Args)]
struct StartOptions {
    #[arg(short, long)]
    attach: bool,
    #[arg(short, long, requires = "attach")]
    interactive: bool,
    /// Comma-separated keys for disconnecting from a terminal
    #[arg(long, default_value = containers::DEFAULT_DETACH_KEYS)]
    detach_keys: String,
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

#[derive(clap::Args)]
struct StopOptions {
    /// Seconds before SIGKILL. Use -1 for an indefinite wait
    #[arg(
        short = 't',
        long = "timeout",
        visible_alias = "time",
        allow_negative_numbers = true
    )]
    timeout: Option<i64>,
    #[arg(short, long)]
    signal: Option<String>,
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

#[derive(clap::Args)]
struct RemoveOptions {
    /// Kill running containers before removal
    #[arg(short, long)]
    force: bool,
    /// Remove anonymous volumes associated with the container
    #[arg(short, long)]
    volumes: bool,
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

impl StopOptions {
    fn execute(self, store: &Store, restart: bool) -> Result<()> {
        ensure!(
            self.timeout.is_none_or(|t| t >= -1),
            "stop timeout must be -1 or nonnegative"
        );
        run_named_operations(self.names, |name| {
            store.stop_or_restart(name, self.signal.as_deref(), self.timeout, restart)
        })
    }
}

pub(crate) fn status_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}

fn run_named_operations(
    names: Vec<String>,
    mut operation: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    run_batch(names, |name| {
        operation(name).map(|()| Some(name.to_owned()))
    })
}

fn run_batch<T: std::fmt::Display>(
    names: Vec<String>,
    mut operation: impl FnMut(&str) -> Result<Option<T>>,
) -> Result<()> {
    let mut errors = Vec::new();
    for name in names {
        match operation(&name) {
            Ok(Some(value)) => println!("{value}"),
            Ok(None) => {}
            Err(error) => errors.push(format!("{name}: {error:#}")),
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

fn dispatch(action: Action) -> Result<i32> {
    match &action {
        Action::Machine { command } => return machine::run(command),
        Action::Ui(options) => return crate::desktop::ui::run(options),
        Action::GuestAgent {
            listen,
            stdio,
            service,
            power,
            exec,
        } => {
            return match listen {
                Some(listen) if !*stdio => {
                    bridge::agent::serve(listen, exec.clone(), service, power.clone())
                }
                _ => bridge::agent::serve_stdio(exec.clone()),
            };
        }
        Action::System {
            command:
                SystemAction::Service {
                    host,
                    idle_timeout,
                    install,
                    uninstall,
                    forward,
                },
        } => {
            return if *install {
                engine_api::service_units::install(
                    host.first().map(String::as_str),
                    idle_timeout.as_deref(),
                )
            } else if *uninstall {
                engine_api::service_units::uninstall()
            } else {
                engine_api::serve(host, idle_timeout.as_deref(), forward.as_deref())
            };
        }
        Action::Version(options) => return system::version(options),
        Action::InternalLoopback => return containers::ports::loopback_up().map(|()| 0),
        Action::InternalShareMemory { pid, bundle } => {
            return containers::namespaces::share_memory(*pid, bundle).map(|()| 0);
        }
        Action::InternalAsContainerRoot { caller, task } => {
            return containers::user_namespace::serve(*caller, task).map(|()| 0);
        }
        Action::InternalUpdateFiles { users } => {
            return containers::files::serve_update(users).map(|()| 0);
        }
        Action::InternalShell => {
            let home = std::env::var_os("HOME").context("set HOME")?;
            return Err(std::os::unix::process::CommandExt::exec(
                std::process::Command::new("/bin/sh")
                    .arg("-l")
                    .current_dir(home),
            ))
            .context("run /bin/sh");
        }
        Action::InternalRelay { service } => return crate::engine_api::wsl_relay::run(*service),
        Action::InternalPortProxy { bundle } => {
            return containers::ports::proxy(bundle).map(|()| 0);
        }
        #[cfg(unix)]
        Action::InternalPortForwarder { directory } => {
            return machine::ports::run(directory.clone());
        }
        _ => {}
    }
    let store = Store::open()?;
    match action {
        Action::Events(options)
        | Action::System {
            command: SystemAction::Events(options),
        } => events::print(&store, &options)?,
        Action::Info(options)
        | Action::System {
            command: SystemAction::Info(options),
        } => return system::info(&store, &options),
        Action::System {
            command: SystemAction::Df(options),
        } => return system::disk_usage(&store, &options),
        Action::System {
            command: SystemAction::Prune(options),
        } => return system::prune(&store, &options),
        Action::GuestAgent { .. }
        | Action::Machine { .. }
        | Action::Ui(_)
        | Action::System { .. }
        | Action::Version(_)
        | Action::InternalShell
        | Action::InternalLoopback
        | Action::InternalShareMemory { .. }
        | Action::InternalPortForwarder { .. }
        | Action::InternalUpdateFiles { .. }
        | Action::InternalAsContainerRoot { .. }
        | Action::InternalRelay { .. }
        | Action::InternalPortProxy { .. } => {
            unreachable!()
        }
        Action::InternalMonitor { name, execution } => return store.monitor(&name, &execution),
        Action::InternalKeeper {
            name,
            execution,
            client,
        } => return store.keep(&name, &execution, client),
        Action::InternalExec {
            terminal,
            container,
            id,
            process,
        } => store.keep_exec(&container, &id, &process, terminal)?,
        Action::InternalNetworkHolder { join_userns } => {
            return networks::holder::serve(&store.root, join_userns).map(|()| 0);
        }
        Action::InternalNetworkRequest { body } => {
            let body = serde_json::from_str(&body).context("invalid request JSON")?;
            println!("{}", networks::holder::request(&store.root, &body)?);
        }
        Action::Search(options) => registry::search::search(&store, options)?,
        Action::Manifest { command } => image::manifest_list::run(&store, command)?,
        Action::Pull(options)
        | Action::Image {
            command: ImageAction::Pull(options),
        } => options.execute(&store)?,
        Action::Push(options)
        | Action::Image {
            command: ImageAction::Push(options),
        } => registry::push(&store, &options)?,
        Action::Login(options) => {
            let registry = registry::login(&store, options)?;
            println!("Login succeeded for {registry}");
        }
        Action::Network { command } => return networks::run(&store, command),
        Action::Volume { command } => return volumes::run(&store, command),
        Action::Registry { command } => local_registry::run(&store, command)?,
        Action::Logout { registry } => {
            let registry = registry::logout(&store, &registry)?;
            println!("Logged out of {registry}");
        }
        Action::Builder {
            command: builder::cache::BuilderAction::Prune(options),
        } => builder::cache::prune_command(&store, options)?,
        Action::Buildkit { command } => buildkit::run(command)?,
        Action::Build(options)
        | Action::Image {
            command: ImageAction::Build(options),
        } => build::build(&store, *options)?,
        Action::Save(options)
        | Action::Image {
            command: ImageAction::Save(options),
        } => image::save::save(&store, options)?,
        Action::Import(options)
        | Action::Image {
            command: ImageAction::Import(options),
        } => println!("{}", image::import(&store, options)?),
        Action::History(options)
        | Action::Image {
            command: ImageAction::History(options),
        } => image::history(&store, options)?,
        Action::Compose(options) => return compose::run(&store, options),
        Action::Port(options)
        | Action::Container {
            command: ContainerAction::Port(options),
        } => options.execute(&store)?,
        Action::Load(options)
        | Action::Image {
            command: ImageAction::Load(options),
        } => options.execute(&store)?,
        Action::Images(options)
        | Action::Image {
            command: ImageAction::Ls(options),
        } => image::list::list(&store, options)?,
        Action::Image {
            command: ImageAction::Inspect(options),
        } => return engine_api::inspect::images(&store, &options),
        Action::Rmi(options)
        | Action::Image {
            command: ImageAction::Rm(options),
        } => return image::remove::remove(&store, &options),
        Action::Image {
            command: ImageAction::Prune(options),
        } => image::prune::prune(&store, options)?,
        Action::Tag { source, target }
        | Action::Image {
            command: ImageAction::Tag { source, target },
        } => {
            let target = image::reference::parse_tag(&target)?;
            store.tag_image(&source, &target)?;
        }
        Action::Create(options)
        | Action::Container {
            command: ContainerAction::Create(options),
        } => return options.execute(&store),
        Action::Container {
            command: ContainerAction::Prune(options),
        } => store.prune_containers(options)?,
        Action::Cp(options)
        | Action::Container {
            command: ContainerAction::Cp(options),
        } => containers::files::copy(&store, options)?,
        Action::Attach(options)
        | Action::Container {
            command: ContainerAction::Attach(options),
        } => return attach(&store, options),
        Action::Stats(options)
        | Action::Container {
            command: ContainerAction::Stats(options),
        } => store.stats(options)?,
        Action::Top(options)
        | Action::Container {
            command: ContainerAction::Top(options),
        } => store.top(options)?,
        Action::Rename {
            container,
            new_name,
        }
        | Action::Container {
            command:
                ContainerAction::Rename {
                    container,
                    new_name,
                },
        } => store.rename_container(&container, &new_name)?,
        Action::Pause { names }
        | Action::Container {
            command: ContainerAction::Pause { names },
        } => run_named_operations(names, |name| store.set_paused(name, true))?,
        Action::Unpause { names }
        | Action::Container {
            command: ContainerAction::Unpause { names },
        } => run_named_operations(names, |name| store.set_paused(name, false))?,
        Action::Commit(options)
        | Action::Container {
            command: ContainerAction::Commit(options),
        } => println!("{}", containers::files::commit(&store, options)?),
        Action::Diff { container }
        | Action::Container {
            command: ContainerAction::Diff { container },
        } => containers::files::diff(&store, &container)?,
        Action::Export(options)
        | Action::Container {
            command: ContainerAction::Export(options),
        } => containers::files::export(&store, options)?,
        Action::Run(options)
        | Action::Container {
            command: ContainerAction::Run(options),
        } => return options.execute(&store),
        Action::Workspace(options) => return options.execute(&store),
        Action::Start(options)
        | Action::Container {
            command: ContainerAction::Start(options),
        } => {
            if options.attach {
                ensure!(
                    options.names.len() == 1,
                    "cannot attach to multiple containers"
                );
                let client = containers::Client {
                    detach_keys: options.detach_keys,
                    ..Default::default()
                };
                return Ok(status_code(
                    store
                        .start_attached(&options.names[0], options.interactive, &client)?
                        .status(),
                ));
            }
            run_named_operations(options.names, |name| {
                ensure!(
                    store.start(name, true, false)?.success(),
                    "container startup failed"
                );
                Ok(())
            })?;
        }
        Action::Stop(options)
        | Action::Container {
            command: ContainerAction::Stop(options),
        } => {
            options.execute(&store, false)?;
        }
        Action::Restart(options)
        | Action::Container {
            command: ContainerAction::Restart(options),
        } => options.execute(&store, true)?,
        Action::Rm(options)
        | Action::Container {
            command: ContainerAction::Rm(options),
        } => {
            run_batch(options.names, |name| {
                match store.remove_container(name, options.force, options.volumes) {
                    // Gone, as asked.
                    Err(error) if options.force && error.is::<NoSuchContainer>() => Ok(None),
                    result => result.map(|()| Some(name.to_owned())),
                }
            })?;
        }
        Action::Kill(KillOptions { signal, names })
        | Action::Container {
            command: ContainerAction::Kill(KillOptions { signal, names }),
        } => {
            let signal = image::config::normalize_signal(&signal)?;
            run_named_operations(names, |name| store.kill(name, &signal))?;
        }
        Action::Wait(WaitOptions { names })
        | Action::Container {
            command: ContainerAction::Wait(WaitOptions { names }),
        } => {
            run_batch(names, |name| store.wait_exit(name).map(Some))?;
        }
        Action::Ps(options)
        | Action::Container {
            command: ContainerAction::Ls(options),
        } => store.ps(&options)?,
        Action::Update(options)
        | Action::Container {
            command: ContainerAction::Update(options),
        } => {
            ensure!(
                !options.resources.is_empty() || options.restart.is_some(),
                "you must provide one or more flags when using this command"
            );
            let names = options.containers.clone();
            run_named_operations(names, |name| store.update(name, &options))?;
        }
        Action::Inspect(options) => return engine_api::inspect::any(&store, &options),
        Action::Container {
            command: ContainerAction::Inspect(options),
        } => return engine_api::inspect::containers(&store, &options),
        Action::Exec(options)
        | Action::Container {
            command: ContainerAction::Exec(options),
        } => return options.execute(&store),
        Action::Logs(options)
        | Action::Container {
            command: ContainerAction::Logs(options),
        } => options.execute(&store)?,
    }
    Ok(0)
}

/// Adds a tip to the error of a `bocker build` without a build context,
/// because the name `<CONTEXT>` alone doesn't say what is missing.
fn explain(mut error: clap::Error) -> clap::Error {
    let no_context = error.kind() == ErrorKind::MissingRequiredArgument
        && matches!(
            error.get(ContextKind::InvalidArg),
            Some(ContextValue::Strings(missing)) if missing.iter().any(|arg| arg == "<CONTEXT>")
        );
    if no_context {
        let tip = "<CONTEXT> is the folder with the files for the build; \
                   to use the current folder, add '.' to the end of the command";
        error.insert(
            ContextKind::Suggested,
            ContextValue::StyledStrs(vec![tip.into()]),
        );
    }
    error
}

pub(crate) fn main() -> ! {
    let args = crate::arguments();
    let cli = Cli::try_parse().unwrap_or_else(|error| crate::usage(&explain(error), &args));
    let result = (|| {
        ensure!(
            matches!(
                cli.command,
                Action::InternalLoopback | Action::InternalShareMemory { .. }
            ) || unsafe { libc::geteuid() } != 0,
            "run Bocker as a regular, non-root user"
        );
        dispatch(cli.command)
    })();
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("bocker: {error:#}");
            std::process::exit(crate::failure_status(&args));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_error(args: &[&str]) -> String {
        match Cli::try_parse_from(args) {
            Ok(_) => panic!("{args:?} was accepted"),
            Err(error) => explain(error).to_string(),
        }
    }

    #[test]
    fn a_build_without_a_context_suggests_the_current_folder() {
        for args in [
            &["bocker", "build"][..],
            &["bocker", "build", "-t", "app", "-f", "docker/Dockerfile"],
        ] {
            let message = parse_error(args);
            assert!(message.contains("<CONTEXT>"), "{message}");
            assert!(
                message.contains(
                    "tip: <CONTEXT> is the folder with the files for the build; \
                     to use the current folder, add '.' to the end of the command"
                ),
                "{message}"
            );
        }
    }

    #[test]
    fn other_usage_errors_have_no_build_tip() {
        for args in [
            &["bocker", "run"][..],
            &["bocker", "build", "--no-such-option", "."],
        ] {
            let message = parse_error(args);
            assert!(!message.contains("current folder"), "{message}");
        }
    }

    /// The options of a command, without their help.
    fn options(command: &clap::Command) -> Vec<(Option<String>, Option<char>)> {
        command
            .get_arguments()
            .map(|arg| (arg.get_long().map(str::to_owned), arg.get_short()))
            .collect()
    }

    // The lists are those of Docker 29.10.2.
    #[test]
    fn the_groups_have_every_form_that_docker_has() {
        let cli = <Cli as clap::CommandFactory>::command();
        let container = "attach commit cp create diff exec export inspect kill logs ls pause port \
                         prune rename restart rm run start stats stop top unpause update wait";
        let image = "build history import inspect load ls prune pull push rm save tag";
        for (group, names) in [("container", container), ("image", image)] {
            let forms = cli.find_subcommand(group).unwrap();
            for name in names.split_whitespace() {
                let form = forms
                    .find_subcommand(name)
                    .unwrap_or_else(|| panic!("bocker {group} {name} is missing"));
                assert!(form.get_about().is_some(), "bocker {group} {name}: no help");
                let short = match (group, name) {
                    // These have no short form, or one for every kind of object.
                    (_, "prune" | "inspect") => continue,
                    ("container", "ls") => "ps",
                    ("image", "ls") => "images",
                    ("image", "rm") => "rmi",
                    _ => name,
                };
                let short = cli.find_subcommand(short).unwrap();
                assert_eq!(options(form), options(short), "bocker {group} {name}");
            }
        }
    }
}

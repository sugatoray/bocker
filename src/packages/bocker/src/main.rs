#![recursion_limit = "256"]

mod archive;
mod bridge;
mod build_cache;
mod builder;
mod buildkit;
mod buildkit_serve;
mod compose;
mod container_files;
mod containers;
mod docker_config;
mod engine_api;
mod events;
mod history_format;
mod image;
mod image_config;
mod image_list;
mod image_platform;
mod image_prune;
mod layers;
mod local_registry;
mod machine;
mod manifest_list;
mod networks;
mod oci_archive;
mod ports;
mod reference;
mod registry;
mod registry_auth;
mod registry_search;
mod service_units;
mod store;
mod substitution;
mod volumes;

use std::{
    fs::File, io::IsTerminal, os::unix::process::ExitStatusExt, path::PathBuf, process::ExitStatus,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use containers::{Create, Workspace};
use store::Store;

#[derive(Parser)]
#[command(version, about = "Build and run Linux container images with Bocker")]
struct Cli {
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
}

#[derive(Subcommand)]
enum Action {
    /// Pull a compatible image from an OCI registry
    Pull {
        #[arg(long)]
        insecure_registry: bool,
        /// Select OS/ARCH[/VARIANT] from a multi-platform image
        #[arg(long)]
        platform: Option<String>,
        image: String,
    },
    /// Push a tagged local image to an OCI registry
    Push(registry::Push),
    /// Search Docker Hub or a registry for repositories
    Search(registry_search::Search),
    /// Log in to an OCI registry
    Login(registry::Login),
    /// Create, annotate and push multi-platform manifest lists
    Manifest {
        #[command(subcommand)]
        command: manifest_list::ManifestAction,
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
    Build(builder::Build),
    /// Manage a Compose project
    Compose(compose::Compose),
    /// Manage the build cache
    Builder {
        #[command(subcommand)]
        command: build_cache::BuilderAction,
    },
    /// Find and manage rootless BuildKit for docker build
    Buildkit {
        #[command(subcommand)]
        command: buildkit::BuildkitAction,
    },
    /// Show the published ports for a running container
    Port { name: String, port: Option<String> },
    /// Show events from the store: containers and images
    Events(events::Options),
    /// Manage Bocker as a service
    System {
        #[command(subcommand)]
        command: SystemAction,
    },
    /// Manage the Linux VM that Bocker on macOS and Windows runs containers in
    Machine {
        #[command(subcommand)]
        command: MachineAction,
    },
    /// Serve commands from Bocker clients on macOS and Windows (runs in the Bocker VM)
    #[command(hide = true)]
    GuestAgent {
        /// unix:PATH or vsock:PORT
        #[arg(long, required_unless_present = "stdio", conflicts_with = "stdio")]
        listen: Option<String>,
        /// Serve one command on standard input and output (WSL)
        #[arg(long)]
        stdio: bool,
        /// Run this program instead of bocker (for tests)
        #[arg(long, hide = true)]
        exec: Option<PathBuf>,
    },
    #[command(hide = true)]
    InternalLoopback,
    #[command(hide = true)]
    InternalPortProxy { bundle: PathBuf },
    /// Forwards the Bocker VM's ports to this computer (macOS)
    #[command(hide = true)]
    InternalPortForwarder { directory: PathBuf },
    #[command(hide = true)]
    InternalMonitor { name: String, execution: String },
    #[command(hide = true)]
    InternalNetworkHolder {
        #[arg(long)]
        join_userns: Option<PathBuf>,
    },
    #[command(hide = true)]
    InternalNetworkRequest { body: String },
    /// Load a Docker archive or OCI image layout from a file or stdin
    Load {
        #[arg(short, long)]
        input: Option<PathBuf>,
        /// Select an image platform as OS/ARCH[/VARIANT]
        #[arg(long)]
        platform: Option<String>,
    },
    /// Export local images as a Docker or OCI archive
    Save(archive::Save),
    /// Create an image from a root filesystem archive
    Import(image::Import),
    /// Show the recorded history of an image
    History(image::History),
    /// List imported images
    Images(image_list::Options),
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
    Rmi {
        #[arg(required = true, value_name = "IMAGE")]
        images: Vec<String>,
    },
    /// Create a container without starting it
    #[command(name = "create")]
    CreateContainer {
        /// Mount the container's root filesystem read-only
        #[arg(long)]
        read_only: bool,
        #[command(flatten)]
        create: Create,
    },
    /// Change container resource limits and restart policies
    Update(containers::Update),
    /// Copy files between a container and the local filesystem
    Cp(container_files::Copy),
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
    Commit(container_files::Commit),
    /// Inspect changes to a container's filesystem
    Diff { container: String },
    /// Export a container's filesystem as a tar archive
    Export(container_files::Export),
    /// Manage containers
    Container {
        #[command(subcommand)]
        command: ContainerAction,
    },
    /// Create and start a container
    Run {
        #[arg(long, conflicts_with = "detach")]
        rm: bool,
        #[arg(short, long)]
        detach: bool,
        /// Mount the container's root filesystem read-only
        #[arg(long)]
        read_only: bool,
        #[command(flatten)]
        client: ClientOptions,
        #[command(flatten)]
        create: Create,
    },
    /// Run with the current directory mounted at /workspace
    Workspace {
        #[arg(long)]
        read_only: bool,
        #[arg(long)]
        keep: bool,
        #[arg(long, conflicts_with = "tty")]
        no_tty: bool,
        #[command(flatten)]
        create: Create,
    },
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
    Ps(PsOptions),
    /// Show the configuration and state of one or more containers
    Inspect(InspectOptions),
    /// Execute a command in a running container
    Exec {
        #[arg(short, long)]
        interactive: bool,
        #[arg(short, long)]
        tty: bool,
        /// Run as USER[:GROUP] within the container's ID mapping
        #[arg(short, long, value_name = "USER[:GROUP]")]
        user: Option<String>,
        name: String,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Read stdout and stderr captured from a detached container
    Logs {
        /// Stream new output until the container stops
        #[arg(short, long)]
        follow: bool,
        name: String,
    },
}

#[derive(Subcommand)]
enum ImageAction {
    #[command(alias = "list")]
    Ls(image_list::Options),
    /// Pull a compatible image from an OCI registry
    Pull {
        #[arg(long)]
        insecure_registry: bool,
        /// Select OS/ARCH[/VARIANT] from a multi-platform image
        #[arg(long)]
        platform: Option<String>,
        image: String,
    },
    /// Push a tagged local image to an OCI registry
    Push(registry::Push),
    /// Export local images as a Docker or OCI archive
    Save(archive::Save),
    /// Create an image from a root filesystem archive
    Import(image::Import),
    /// Show the recorded history of an image
    History(image::History),
    /// Create a local tag that refers to an existing image
    Tag {
        source: String,
        target: String,
    },
    Inspect {
        image: String,
    },
    /// Remove one or more local images or tags
    #[command(alias = "remove")]
    Rm {
        #[arg(required = true, value_name = "IMAGE")]
        images: Vec<String>,
    },
    /// Remove unused local images
    Prune(image_prune::Options),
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

#[derive(clap::Args)]
struct PsOptions {
    /// Show all containers, not only running and paused ones
    #[arg(short, long)]
    all: bool,
    /// Only print container IDs
    #[arg(short, long)]
    quiet: bool,
    /// Show full IDs and commands
    #[arg(long)]
    no_trunc: bool,
}

#[derive(Subcommand)]
enum ContainerAction {
    /// Change container resource limits and restart policies
    Update(containers::Update),
    /// Send a signal to one or more running containers
    Kill(KillOptions),
    /// Wait for containers and print their exit codes
    Wait(WaitOptions),
    /// List containers
    #[command(visible_aliases = ["list", "ps"])]
    Ls(PsOptions),
    /// Show the configuration and state of one or more containers
    Inspect(InspectOptions),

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
    Cp(container_files::Copy),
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
    Commit(container_files::Commit),
    /// Inspect changes to a container's filesystem
    Diff { container: String },
    /// Export a container's filesystem as a tar archive
    Export(container_files::Export),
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
struct ClientOptions {
    /// Comma-separated keys for disconnecting from a terminal
    #[arg(long, default_value = containers::DEFAULT_DETACH_KEYS)]
    detach_keys: String,
    /// Forward received signals to the workload
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    sig_proxy: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            detach_keys: containers::DEFAULT_DETACH_KEYS.to_owned(),
            sig_proxy: true,
        }
    }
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

#[derive(clap::Args)]
struct InspectOptions {
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

/// Prints every container found as one JSON array, as Docker does, and
/// fails with status 1 if any name was not found.
fn inspect_containers(store: &Store, names: &[String]) -> Result<i32> {
    let mut found = Vec::new();
    let mut code = 0;
    for name in names {
        if store.resolve_container(name).is_err() {
            eprintln!("bocker: No such object: {name}");
            code = 1;
            continue;
        }
        match store.inspect(name) {
            Ok(details) => found.push(details),
            Err(error) => {
                eprintln!("bocker: {error:#}");
                code = 1;
            }
        }
    }
    print_json(&found)?;
    Ok(code)
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn status_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}

fn create_and_run(
    store: &Store,
    create: Create,
    workspace: Option<Workspace>,
    detach: bool,
    rm: bool,
    client: ClientOptions,
) -> Result<i32> {
    prepare_image(store, &create)?;
    let record = store.create_record(&create, workspace)?;
    let name = record.name;
    let result = if detach {
        store.start(&record.id, true, create.interactive)
    } else {
        let client = containers::Client {
            detach_keys: client.detach_keys,
            sig_proxy: client.sig_proxy,
            auto_remove: rm,
        };
        match store.start_attached(&record.id, create.interactive, &client) {
            // The workload keeps running and removes itself on exit.
            Ok(containers::Launched::Detached) => return Ok(0),
            result => result.map(containers::Launched::status),
        }
    };
    if rm {
        store
            .remove_container(&record.id, false, true)
            .context("remove temporary container")?;
    }
    let status = result?;
    if detach && status.success() {
        println!("{name}");
    }
    Ok(status_code(status))
}

fn prepare_image(store: &Store, create: &Create) -> Result<()> {
    create.validate()?;
    registry::ensure_image(
        store,
        &create.image,
        create.pull,
        create.insecure_registry,
        create.platform.as_deref(),
    )
}

fn run_named_operations(
    names: Vec<String>,
    mut operation: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    run_batch(names, |name| operation(name).map(|()| name.to_owned()))
}

fn run_batch<T: std::fmt::Display>(
    names: Vec<String>,
    mut operation: impl FnMut(&str) -> Result<T>,
) -> Result<()> {
    let mut errors = Vec::new();
    for name in names {
        match operation(&name) {
            Ok(value) => println!("{value}"),
            Err(error) => errors.push(format!("{name}: {error:#}")),
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

#[derive(Subcommand)]
enum MachineAction {
    /// Download and check the guest image for this Bocker
    Fetch,
    /// Start the Bocker VM, creating it on first use
    Start {
        /// Virtual CPUs (default: half of this machine's)
        #[arg(long)]
        cpus: Option<u32>,
        /// Memory in MiB (default 4096)
        #[arg(long)]
        memory: Option<u64>,
        /// Data disk size in GiB, when the disk is created (default 64)
        #[arg(long = "disk-size")]
        disk_size: Option<u64>,
    },
    /// Stop the Bocker VM
    Stop,
    /// Show the Bocker VM's state and settings
    Status,
    /// Remove the Bocker VM and its data disk (the downloaded image stays)
    Rm {
        /// Stop it first if it is running
        #[arg(short, long)]
        force: bool,
    },
}

fn run(action: Action) -> Result<i32> {
    match &action {
        Action::Machine { command } => {
            let driver = machine::Driver::current()?;
            return match command {
                MachineAction::Fetch => {
                    let directory = machine::fetch(driver)?;
                    println!(
                        "Guest image for Bocker {} is ready in {}",
                        machine::VERSION,
                        directory.display()
                    );
                    Ok(0)
                }
                MachineAction::Start {
                    cpus,
                    memory,
                    disk_size,
                } => machine::start(driver, *cpus, *memory, *disk_size).map(|()| 0),
                MachineAction::Stop => machine::stop(driver).map(|()| 0),
                MachineAction::Status => machine::status(driver).map(|()| 0),
                MachineAction::Rm { force } => machine::remove(driver, *force).map(|()| 0),
            };
        }
        Action::GuestAgent {
            listen,
            stdio,
            exec,
        } => {
            return match listen {
                Some(listen) if !*stdio => bridge::agent::serve(listen, exec.clone()),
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
                service_units::install(host.first().map(String::as_str), idle_timeout.as_deref())
            } else if *uninstall {
                service_units::uninstall()
            } else {
                engine_api::serve(host, idle_timeout.as_deref(), forward.as_deref())
            };
        }
        Action::InternalLoopback => return ports::loopback_up().map(|()| 0),
        Action::InternalPortProxy { bundle } => return ports::proxy(bundle).map(|()| 0),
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
        Action::GuestAgent { .. }
        | Action::Machine { .. }
        | Action::System { .. }
        | Action::InternalLoopback
        | Action::InternalPortForwarder { .. }
        | Action::InternalPortProxy { .. } => {
            unreachable!()
        }
        Action::InternalMonitor { name, execution } => return store.monitor(&name, &execution),
        Action::InternalNetworkHolder { join_userns } => {
            return networks::holder::serve(&store.root, join_userns).map(|()| 0);
        }
        Action::InternalNetworkRequest { body } => {
            let body = serde_json::from_str(&body).context("invalid request JSON")?;
            println!("{}", networks::holder::request(&store.root, &body)?);
        }
        Action::Search(options) => registry_search::search(&store, options)?,
        Action::Manifest { command } => manifest_list::run(&store, command)?,
        Action::Pull {
            insecure_registry,
            platform,
            image,
        }
        | Action::Image {
            command:
                ImageAction::Pull {
                    insecure_registry,
                    platform,
                    image,
                },
        } => println!(
            "Pulled {}",
            registry::pull(&store, &image, insecure_registry, platform.as_deref())?
        ),
        Action::Push(options)
        | Action::Image {
            command: ImageAction::Push(options),
        } => {
            let (reference, digest) = registry::push(&store, options)?;
            println!("Pushed {reference} ({digest})");
        }
        Action::Login(options) => {
            let registry = registry::login(&store, options)?;
            println!("Login succeeded for {registry}");
        }
        Action::Network { command } => networks::run(&store, command)?,
        Action::Volume { command } => volumes::run(&store, command)?,
        Action::Registry { command } => local_registry::run(&store, command)?,
        Action::Logout { registry } => {
            let registry = registry::logout(&store, &registry)?;
            println!("Logged out of {registry}");
        }
        Action::Builder {
            command: build_cache::BuilderAction::Prune(options),
        } => build_cache::prune_command(&store, options)?,
        Action::Buildkit { command } => buildkit::run(command)?,
        Action::Build(options) => println!("Built {}", builder::build(&store, &options)?),
        Action::Save(options)
        | Action::Image {
            command: ImageAction::Save(options),
        } => archive::save(&store, options)?,
        Action::Import(options)
        | Action::Image {
            command: ImageAction::Import(options),
        } => println!("{}", image::import(&store, options)?),
        Action::History(options)
        | Action::Image {
            command: ImageAction::History(options),
        } => image::history(&store, options)?,
        Action::Compose(options) => compose::run(&store, options)?,
        Action::Port { name, port } => {
            let bindings = store.published_ports(&name)?;
            if let Some(port) = port {
                let (target, protocol) = ports::port_and_protocol(&port)?;
                let target: u16 = target.parse().context("invalid container port")?;
                let matching: Vec<_> = bindings
                    .into_iter()
                    .filter(|b| b.target == target && b.protocol == protocol)
                    .collect();
                ensure!(
                    !matching.is_empty(),
                    "container {name} does not publish port {target}/{}",
                    protocol.as_str()
                );
                for binding in matching {
                    println!("{}", binding.address);
                }
            } else {
                for binding in bindings {
                    println!(
                        "{}/{} -> {}",
                        binding.target,
                        binding.protocol.as_str(),
                        binding.address
                    );
                }
            }
        }
        Action::Load { input, platform } => {
            let platform = platform
                .as_deref()
                .map(image_platform::ImagePlatform::parse)
                .transpose()?;
            let loaded = match input {
                Some(path) => store.load(
                    File::open(&path).with_context(|| format!("open {}", path.display()))?,
                    platform.as_ref(),
                )?,
                None => store.load(std::io::stdin().lock(), platform.as_ref())?,
            };
            for reference in loaded {
                println!("Loaded image: {reference}");
            }
        }
        Action::Images(options)
        | Action::Image {
            command: ImageAction::Ls(options),
        } => image_list::list(&store, options)?,
        Action::Image {
            command: ImageAction::Inspect { image },
        } => print_json(store.index()?.resolve(&image)?)?,
        Action::Rmi { images }
        | Action::Image {
            command: ImageAction::Rm { images },
        } => store.remove_images(&images)?,
        Action::Image {
            command: ImageAction::Prune(options),
        } => image_prune::prune(&store, options)?,
        Action::Tag { source, target }
        | Action::Image {
            command: ImageAction::Tag { source, target },
        } => {
            let target = reference::parse_tag(&target)?;
            store.tag_image(&source, &target)?;
        }
        Action::CreateContainer {
            read_only,
            mut create,
        } => {
            create.runtime.read_only = read_only;
            prepare_image(&store, &create)?;
            println!("{}", store.create(&create, None)?);
        }
        Action::Container {
            command: ContainerAction::Prune(options),
        } => store.prune_containers(options)?,
        Action::Cp(options)
        | Action::Container {
            command: ContainerAction::Cp(options),
        } => container_files::copy(&store, options)?,
        Action::Attach(options)
        | Action::Container {
            command: ContainerAction::Attach(options),
        } => {
            if store.attach(options)? {
                eprintln!("read escape sequence");
                return Ok(1);
            }
        }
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
        } => println!("{}", container_files::commit(&store, options)?),
        Action::Diff { container }
        | Action::Container {
            command: ContainerAction::Diff { container },
        } => container_files::diff(&store, &container)?,
        Action::Export(options)
        | Action::Container {
            command: ContainerAction::Export(options),
        } => container_files::export(&store, options)?,
        Action::Run {
            rm,
            detach,
            read_only,
            client,
            mut create,
        } => {
            create.runtime.read_only = read_only;
            ensure!(
                !(rm && create.restarts()),
                "conflicting options: --restart and --rm"
            );
            return create_and_run(&store, create, None, detach, rm, client);
        }
        Action::Workspace {
            read_only,
            keep,
            no_tty,
            mut create,
        } => {
            create.interactive = true;
            create.tty |=
                !no_tty && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            return create_and_run(
                &store,
                create,
                Some(Workspace { read_only }),
                false,
                !keep,
                ClientOptions::default(),
            );
        }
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
            run_named_operations(options.names, |name| {
                store.remove_container(name, options.force, options.volumes)
            })?;
        }
        Action::Kill(KillOptions { signal, names })
        | Action::Container {
            command: ContainerAction::Kill(KillOptions { signal, names }),
        } => {
            let signal = image_config::normalize_signal(&signal)?;
            run_named_operations(names, |name| store.kill(name, &signal))?;
        }
        Action::Wait(WaitOptions { names })
        | Action::Container {
            command: ContainerAction::Wait(WaitOptions { names }),
        } => {
            run_batch(names, |name| store.wait_exit(name))?;
        }
        Action::Ps(PsOptions {
            all,
            quiet,
            no_trunc,
        })
        | Action::Container {
            command:
                ContainerAction::Ls(PsOptions {
                    all,
                    quiet,
                    no_trunc,
                }),
        } => store.ps(all, quiet, no_trunc)?,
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
        Action::Inspect(InspectOptions { names })
        | Action::Container {
            command: ContainerAction::Inspect(InspectOptions { names }),
        } => return inspect_containers(&store, &names),
        Action::Exec {
            name,
            command,
            interactive,
            tty,
            user,
        } => {
            return Ok(status_code(store.exec(
                &name,
                &command,
                interactive,
                tty,
                user.as_deref(),
            )?));
        }
        Action::Logs { follow, name } => store.logs(&name, follow)?,
    }
    Ok(0)
}

/// Whether a command runs where Bocker's containers are (the guest), rather
/// than in this process: everything but the agent, `machine`, help and
/// version, and the host-side services that forward to the guest.
fn routed(args: &[String]) -> bool {
    let pair = |a: &str, b: &str| args.get(..2) == Some(&[a.to_string(), b.to_string()][..]);
    !args.is_empty()
        && !matches!(
            args[0].as_str(),
            "guest-agent"
                | "machine"
                | "internal-port-forwarder"
                | "help"
                | "--help"
                | "-h"
                | "--version"
                | "-V"
        )
        && !pair("system", "service")
        && !pair("buildkit", "serve")
}

fn main() {
    // With BOCKER_HOST set, or on macOS and Windows, this process is a
    // client of a Bocker guest.
    let host = std::env::var_os("BOCKER_HOST");
    let machine = if host.is_none() {
        machine::automatic()
    } else {
        None
    };
    if host.is_some() || machine.is_some() {
        let args: Option<Vec<String>> = std::env::args_os()
            .skip(1)
            .map(|a| a.into_string().ok())
            .collect();
        match args {
            Some(args) if routed(&args) => {
                let shares = std::env::var("BOCKER_SHARES").ok();
                let (host, shares) = match (host, machine) {
                    (Some(host), _) => (host.to_string_lossy().into_owned(), shares),
                    (None, Some(driver)) => match driver.and_then(machine::ensure) {
                        Ok(target) => (target.host, shares.or(target.shares)),
                        Err(error) => {
                            eprintln!("bocker: can't start the Bocker VM: {error:#}");
                            std::process::exit(125);
                        }
                    },
                    (None, None) => unreachable!(),
                };
                std::process::exit(bridge::client::run(&host, args, shares.as_deref()))
            }
            Some(_) => {}
            None => {
                eprintln!("bocker: arguments must be valid UTF-8 to reach the Bocker VM");
                std::process::exit(125);
            }
        }
    }
    let cli = Cli::parse();
    let result = (|| {
        ensure!(
            matches!(cli.command, Action::InternalLoopback) || unsafe { libc::geteuid() } != 0,
            "run Bocker as a regular, non-root user"
        );
        run(cli.command)
    })();
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("bocker: {error:#}");
            std::process::exit(125);
        }
    }
}

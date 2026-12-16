//! The client-only build, for macOS and Windows (and Linux built with
//! `--no-default-features`, which leaves out the `engine` feature, for
//! tests). Containers run in the Bocker VM, so
//! every command but these few goes there through the command bridge
//! (`crate::main` routes it before this runs). Here: managing the VM, help
//! and version, and the host sockets that Docker tools use to reach it.

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use crate::machine;

#[derive(Parser)]
#[command(
    name = "bocker",
    version,
    about = "Build and run Linux container images with Bocker",
    after_help = "Other commands (run, ps, build, compose and the rest) run in the Bocker VM, \
which starts when needed. `bocker COMMAND --help` shows their help."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Manage the Bocker VM that runs containers
    Machine {
        #[command(subcommand)]
        command: machine::Action,
    },
    /// Serve the Bocker VM's Docker Engine API on this computer
    System {
        #[command(subcommand)]
        command: SystemAction,
    },
    /// Serve the Bocker VM's BuildKit on this computer
    Buildkit {
        #[command(subcommand)]
        command: BuildkitAction,
    },
    #[cfg(unix)]
    #[command(hide = true)]
    InternalPortForwarder { directory: std::path::PathBuf },
}

#[derive(Subcommand)]
enum SystemAction {
    /// Serve the Bocker VM's Docker Engine API on a Unix socket for Docker
    /// clients
    Service {
        /// unix:///PATH (default: docker.sock in Bocker's data folder)
        #[arg(short = 'H', long)]
        host: Option<String>,
        /// Relay to the Engine API at unix:///PATH instead of the Bocker VM's
        #[arg(long, value_name = "ADDRESS")]
        forward: Option<String>,
    },
}

#[derive(Subcommand)]
enum BuildkitAction {
    /// Serve the Bocker VM's BuildKit on a Unix socket for docker buildx
    Serve {
        /// unix:///PATH (default: buildkitd.sock in Bocker's data folder)
        #[arg(short = 'H', long)]
        host: Option<String>,
        /// Relay to the BuildKit at unix:///PATH instead of the Bocker VM's
        #[arg(long, value_name = "ADDRESS")]
        forward: Option<String>,
    },
}

/// The Engine API's and BuildKit's ports in the guest.
const ENGINE_PORT: u32 = 2375;
const BUILDKIT_PORT: u32 = 2376;

pub(crate) fn main() -> ! {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `crate::main` sends these to the VM when there is one.
    if crate::routed(&args) {
        eprintln!(
            "bocker: this Bocker runs containers in the Bocker VM, which runs only on macOS and Windows; set BOCKER_MACHINE_DRIVER to use one here"
        );
        std::process::exit(125);
    }
    let cli = Cli::parse();
    let result = match cli.command {
        None => {
            use clap::CommandFactory;
            Cli::command().print_help().map(|()| 0).map_err(Into::into)
        }
        Some(Action::Machine { command }) => machine::run(&command),
        Some(Action::System {
            command: SystemAction::Service { host, forward },
        }) => serve(
            host.as_deref(),
            forward.as_deref(),
            ENGINE_PORT,
            "Docker Engine API",
            "docker.sock",
        ),
        Some(Action::Buildkit {
            command: BuildkitAction::Serve { host, forward },
        }) => serve(
            host.as_deref(),
            forward.as_deref(),
            BUILDKIT_PORT,
            "BuildKit",
            "buildkitd.sock",
        ),
        #[cfg(unix)]
        Some(Action::InternalPortForwarder { directory }) => machine::ports::run(directory),
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("bocker: {error:#}");
            std::process::exit(125);
        }
    }
}

/// Where the service relays to: `--forward`, else the Bocker VM's socket for
/// `port`, starting the VM if it isn't running.
fn target(forward: Option<&str>, port: u32) -> Result<String> {
    use crate::bridge::client::Address;
    let address = match forward {
        Some(forward) => Address::parse(forward)
            .map_err(|_| anyhow::anyhow!("--forward must be unix:///PATH, not {forward:?}"))?,
        None => {
            let driver = machine::automatic().context(
                "there is no Bocker VM here; set BOCKER_MACHINE_DRIVER, or name a socket with --forward",
            )??;
            machine::forward(driver, port)?
        }
    };
    match address {
        Address::Unix(path) => Ok(path),
        other => bail!("--forward must be unix:///PATH, not {other}"),
    }
}

/// Serves a Unix socket on this computer and relays each connection, byte
/// for byte, to the same service in the Bocker VM. vfkit shares the home
/// folder at the same path, so paths in requests need no rewriting.
#[cfg(unix)]
fn serve(
    host: Option<&str>,
    forward: Option<&str>,
    port: u32,
    what: &str,
    name: &str,
) -> Result<i32> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    let path = match host {
        Some(host) => match host.strip_prefix("unix://") {
            Some(path) if path.starts_with('/') => PathBuf::from(path),
            _ => bail!("--host must be unix:///PATH, not {host:?}"),
        },
        None => machine::home()?
            .parent()
            .context("Bocker's data folder")?
            .join(name),
    };
    let target = target(forward, port)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::symlink_metadata(&path)
        .is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()))
    {
        std::fs::remove_file(&path)?;
    }
    let listener =
        UnixListener::bind(&path).with_context(|| format!("listen on {}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    println!(
        "bocker: serving the {what} on unix://{}, forwarded to the Bocker VM at unix://{target}",
        path.display()
    );
    if port == ENGINE_PORT {
        println!(
            "bocker: point Docker at it with: export DOCKER_HOST=unix://{}",
            path.display()
        );
    } else {
        println!(
            "bocker: add it to buildx with: docker buildx create --name bocker --driver remote unix://{}",
            path.display()
        );
    }
    for client in listener.incoming() {
        let Ok(client) = client else { continue };
        let target = target.clone();
        std::thread::spawn(move || match UnixStream::connect(&target) {
            Ok(upstream) => crate::bridge::splice::join(client, upstream),
            Err(error) => {
                eprintln!("bocker: can't reach the Bocker VM at unix://{target}: {error}")
            }
        });
    }
    Ok(0)
}

/// Windows: the WSL VM has no socket that reaches Windows yet.
#[cfg(not(unix))]
fn serve(
    _host: Option<&str>,
    forward: Option<&str>,
    port: u32,
    _what: &str,
    _name: &str,
) -> Result<i32> {
    if forward.is_some() {
        bail!("on Windows, Docker tools can't use --forward yet");
    }
    target(None, port).map(|_| 0)
}

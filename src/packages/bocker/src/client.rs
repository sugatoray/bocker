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
    disable_version_flag = true,
    about = "Build and run Linux container images with Bocker",
    after_help = vm_help()
)]
struct Cli {
    /// Print the version
    #[arg(short = 'v', long, visible_short_alias = 'V', action = clap::ArgAction::Version)]
    version: (),
    #[command(subcommand)]
    command: Option<Action>,
}

fn vm_help() -> String {
    let cli = crate::cli_command();
    let mut names: Vec<_> = cli
        .get_subcommands()
        .map(|command| command.get_name())
        .filter(|name| {
            !name.starts_with("internal-")
                && !matches!(*name, "machine" | "ui" | "help" | "guest-agent")
        })
        .collect();
    names.sort_unstable();
    let mut help = String::from("VM commands:\n");
    for row in names.chunks(6) {
        help.push_str("  ");
        help.push_str(&row.join("  "));
        help.push('\n');
    }
    help.push_str(
        "\nThese commands run in the Bocker VM, which starts when needed. \
         Use `bocker COMMAND --help` for details.",
    );
    help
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
    /// Serve and manage a local container registry
    Registry {
        #[command(subcommand)]
        command: RegistryAction,
    },
    /// Open the browser interface for the containers in the Bocker VM
    Ui(crate::desktop::ui::Options),
    #[cfg(unix)]
    #[command(hide = true)]
    InternalPortForwarder { directory: std::path::PathBuf },
}

#[derive(Subcommand)]
enum SystemAction {
    /// Serve the Bocker VM's Docker Engine API for Docker clients (a Unix
    /// socket; a named pipe on Windows)
    Service {
        /// unix:///PATH (default: docker.sock in Bocker's data folder); on
        /// Windows npipe:////./pipe/NAME (default: bocker_engine)
        #[arg(short = 'H', long)]
        host: Option<String>,
        /// Relay to the Engine API at unix:///PATH instead of the Bocker VM's
        #[arg(long, value_name = "ADDRESS")]
        forward: Option<String>,
    },
}

/// The rest of `bocker registry` runs in the VM.
#[derive(Subcommand)]
enum RegistryAction {
    /// Manage this computer's certificate for a local registry over HTTPS
    Https {
        #[command(subcommand)]
        command: crate::local_https::Action,
    },
}

#[derive(Subcommand)]
enum BuildkitAction {
    /// Serve the Bocker VM's BuildKit for docker buildx (a Unix socket; a
    /// named pipe on Windows)
    Serve {
        /// unix:///PATH (default: buildkitd.sock in Bocker's data folder); on
        /// Windows npipe:////./pipe/NAME (default: bocker_buildkit)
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
    let args = crate::arguments();
    // `crate::main` sends these to the VM when there is one.
    if crate::routed(&args) {
        eprintln!(
            "bocker: this Bocker runs containers in the Bocker VM, which runs only on macOS and Windows; set BOCKER_MACHINE_DRIVER to use one here"
        );
        std::process::exit(1);
    }
    let cli = Cli::try_parse().unwrap_or_else(|error| crate::usage(&error, &args));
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
        Some(Action::Registry {
            command: RegistryAction::Https { command },
        }) => crate::local_https::run(&command).map(|()| 0),
        Some(Action::Ui(options)) => crate::desktop::ui::run(&options),
        #[cfg(unix)]
        Some(Action::InternalPortForwarder { directory }) => machine::ports::run(directory),
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("bocker: {error:#}");
            std::process::exit(1);
        }
    }
}

/// Where the service relays to: `--forward`, else the Bocker VM's service on
/// `port` (vfkit's socket, or the WSL distribution's relay), starting the VM
/// if it isn't running.
fn target(forward: Option<&str>, port: u32) -> Result<crate::bridge::client::Address> {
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
        Address::Unix(_) | Address::WslService { .. } => Ok(address),
        #[cfg(unix)]
        Address::AgentService { .. } => Ok(address),
        other => bail!("--forward must be unix:///PATH, not {other}"),
    }
}

/// Serves a Unix socket on this computer and relays each connection, byte
/// for byte, to the same service in the Bocker VM. vfkit shares the home
/// folder at the same path, so paths in requests need no rewriting; under
/// WSL the guest's relay rewrites them.
#[cfg(unix)]
fn serve(
    host: Option<&str>,
    forward: Option<&str>,
    port: u32,
    what: &str,
    name: &str,
) -> Result<i32> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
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
    // A guest service that isn't up is an error now, not a dead socket
    // later (under WSL this also starts it).
    target
        .connect()
        .with_context(|| format!("the {what} in the Bocker VM at {target} doesn't answer"))?;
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
        "bocker: serving the {what} on unix://{}, forwarded to the Bocker VM at {target}",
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
        std::thread::spawn(move || match target.connect() {
            Ok(upstream) => crate::bridge::splice::join(client, upstream),
            Err(error) => eprintln!("bocker: can't reach the Bocker VM at {target}: {error}"),
        });
    }
    Ok(0)
}

/// Windows: serves a named pipe, as Docker Desktop does, and relays each
/// connection to the service in the WSL distribution through the guest's
/// relay (`wsl.exe`), which also maps Windows paths in Engine API requests.
#[cfg(windows)]
fn serve(
    host: Option<&str>,
    forward: Option<&str>,
    port: u32,
    what: &str,
    _name: &str,
) -> Result<i32> {
    use crate::bridge::npipe::{self, Pipe};

    if forward.is_some() {
        bail!("on Windows, Docker tools reach the Bocker VM through WSL; leave out --forward");
    }
    let address = match host {
        Some(host) => host.to_string(),
        None if port == ENGINE_PORT => "npipe:////./pipe/bocker_engine".to_string(),
        None => "npipe:////./pipe/bocker_buildkit".to_string(),
    };
    let path = npipe::path(&address)
        .with_context(|| format!("--host must be npipe:////./pipe/NAME, not {address:?}"))?;
    let target = target(None, port)?;
    // A guest service that isn't up is an error now (this also starts it).
    drop(
        target
            .open()
            .with_context(|| format!("the {what} in the Bocker VM at {target} doesn't answer"))?,
    );
    let mut pipe = Pipe::create(&path, true)
        .with_context(|| format!("serve {address} (is another program serving it?)"))?;
    println!("bocker: serving the {what} on {address}, forwarded to the Bocker VM at {target}");
    if port == ENGINE_PORT {
        println!("bocker: point Docker at it with: $env:DOCKER_HOST = \"{address}\"");
    } else {
        println!(
            "bocker: add it to buildx with: docker buildx create --name bocker --driver remote {address}"
        );
    }
    loop {
        pipe.accept()?;
        let client = pipe;
        // The next client gets a new instance of the pipe.
        pipe = Pipe::create(&path, false)?;
        let target = target.clone();
        std::thread::spawn(move || match target.open() {
            Ok(connection) => relay_pipe(client, connection),
            Err(error) => eprintln!("bocker: can't reach the Bocker VM at {target}: {error}"),
        });
    }
}

/// Carries one pipe client to and from a guest connection until the guest
/// side ends, then ends the client's.
#[cfg(windows)]
fn relay_pipe(client: crate::bridge::npipe::Pipe, connection: crate::bridge::client::Connection) {
    use crate::bridge::client::pump;
    let (mut reader, mut writer, child) = connection.into_parts();
    let inbound = client.clone();
    let forward = std::thread::spawn(move || {
        let _ = pump(&mut &inbound, &mut writer);
        // Dropping the writer ends the guest's input.
    });
    let _ = pump(&mut reader, &mut &client);
    client.cancel();
    let _ = forward.join();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_has_a_short_form_in_either_case() {
        for option in ["--version", "-v", "-V"] {
            let error = Cli::try_parse_from(["bocker", option]).err().unwrap();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::DisplayVersion,
                "{option}"
            );
        }
    }
}

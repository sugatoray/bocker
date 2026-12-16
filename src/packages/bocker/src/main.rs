#![recursion_limit = "256"]

#[cfg(engine)]
mod archive;
mod bridge;
#[cfg(engine)]
mod build_cache;
#[cfg(engine)]
mod builder;
#[cfg(engine)]
mod buildkit;
#[cfg(engine)]
mod buildkit_serve;
#[cfg(engine)]
mod cli;
#[cfg(engine)]
mod compose;
#[cfg(engine)]
mod container_files;
#[cfg(engine)]
mod containers;
#[cfg(not(engine))]
mod desktop;
#[cfg(engine)]
mod docker_config;
#[cfg(engine)]
mod engine_api;
#[cfg(engine)]
mod events;
#[cfg(engine)]
mod history_format;
#[cfg(engine)]
mod image;
#[cfg(engine)]
mod image_config;
#[cfg(engine)]
mod image_list;
#[cfg(engine)]
mod image_platform;
#[cfg(engine)]
mod image_prune;
#[cfg(engine)]
mod layers;
#[cfg(engine)]
mod local_registry;
mod machine;
#[cfg(engine)]
mod manifest_list;
#[cfg(engine)]
mod networks;
#[cfg(engine)]
mod oci_archive;
#[cfg(engine)]
mod ports;
#[cfg(engine)]
mod reference;
#[cfg(engine)]
mod registry;
#[cfg(engine)]
mod registry_auth;
#[cfg(engine)]
mod registry_search;
#[cfg(engine)]
mod service_units;
#[cfg(engine)]
mod store;
#[cfg(engine)]
mod substitution;
#[cfg(engine)]
mod volumes;
#[cfg(engine)]
mod wsl_relay;

#[cfg(engine)]
use cli::status_code;

/// The full command line, for path rewriting in the command bridge: the
/// live definition where the engine is built, else `src/cli.json`, which
/// the full build writes (`bocker internal-cli-schema`) and a test keeps
/// current.
pub(crate) fn cli_command() -> clap::Command {
    #[cfg(engine)]
    {
        <cli::Cli as clap::CommandFactory>::command()
    }
    #[cfg(not(engine))]
    {
        bridge::paths::command(
            &serde_json::from_str(include_str!("cli.json"))
                .expect("src/cli.json describes the CLI"),
        )
    }
}

/// Whether a command runs where Bocker's containers are (the guest), rather
/// than in this process: everything but the agent, `machine`, help and
/// version, and the host-side services that forward to the guest.
pub(crate) fn routed(args: &[String]) -> bool {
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
    #[cfg(engine)]
    cli::main();
    #[cfg(not(engine))]
    desktop::main();
}

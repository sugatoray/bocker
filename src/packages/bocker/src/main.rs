#![recursion_limit = "256"]

mod bridge;
#[cfg(engine)]
mod builder;
#[cfg(engine)]
mod buildkit;
#[cfg(engine)]
mod cli;
#[cfg(not(engine))]
mod client;
#[cfg(engine)]
mod compose;
#[cfg(engine)]
mod containers;
mod credentials;
mod desktop;
#[cfg(engine)]
mod engine_api;
#[cfg(engine)]
mod events;
mod hub;
#[cfg(engine)]
mod image;
mod local_https;
#[cfg(engine)]
mod local_registry;
mod machine;
#[cfg(engine)]
mod networks;
#[cfg(engine)]
mod registry;
#[cfg(engine)]
mod store;
mod system;
#[cfg(engine)]
mod volumes;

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
/// version, the browser interface, the registry's certificate for this
/// computer, and the host-side services that forward to the guest.
pub(crate) fn routed(args: &[String]) -> bool {
    let pair = |a: &str, b: &str| args.get(..2) == Some(&[a.to_string(), b.to_string()][..]);
    !args.is_empty()
        && !matches!(
            args[0].as_str(),
            "guest-agent"
                | "machine"
                | "ui"
                | "internal-port-forwarder"
                | "help"
                | "--help"
                | "-h"
                | "--version"
                | "-V"
                | "-v"
        )
        && !pair("system", "service")
        && !pair("buildkit", "serve")
        && !local_https::is_local(args)
}

fn main() {
    // First, because the rest reads a container's environment and arguments.
    #[cfg(engine)]
    containers::init::dispatch();
    #[cfg(engine)]
    credentials::adopt();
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
                if let Err(error) = local_https::prepare(&args) {
                    eprintln!("bocker: {error:#}");
                    std::process::exit(125);
                }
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
    client::main();
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    #[cfg(engine)]
    #[test]
    fn every_option_that_creates_a_container_has_help() {
        let cli = <crate::cli::Cli as clap::CommandFactory>::command();
        for name in ["run", "create", "workspace"] {
            let command = cli.find_subcommand(name).unwrap();
            let missing: Vec<_> = command
                .get_arguments()
                .filter(|arg| !arg.is_hide_set() && arg.get_help().is_none())
                .map(|arg| arg.get_id().as_str())
                .collect();
            assert!(missing.is_empty(), "bocker {name}: {missing:?}");
        }
    }

    // Each top-level module is an entry point (main, cli, client), a module
    // nearly everything uses, or the root of a folder of the same name that
    // holds its helpers.
    #[test]
    fn top_level_modules_keep_their_helpers_in_folders() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut files, mut folders) = (BTreeSet::new(), BTreeSet::new());
        for entry in fs::read_dir(&src).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                folders.insert(name);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.insert(name);
            }
        }
        let expected = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            files,
            expected(&[
                "bridge",
                "builder",
                "buildkit",
                "cli",
                "client",
                "compose",
                "containers",
                "credentials",
                "desktop",
                "engine_api",
                "events",
                "hub",
                "image",
                "machine",
                "main",
                "networks",
                "registry",
                "store",
                "system",
                "volumes",
            ])
        );
        assert_eq!(
            folders,
            expected(&[
                "bridge",
                "builder",
                "buildkit",
                "cli",
                "compose",
                "containers",
                "credentials",
                "desktop",
                "engine_api",
                "events",
                "hub",
                "image",
                "local_https",
                "local_registry",
                "machine",
                "networks",
                "registry",
                "system",
            ])
        );
        for folder in &folders {
            assert!(
                files.contains(folder) || src.join(folder).join("mod.rs").is_file(),
                "src/{folder}/ has no module file"
            );
        }
    }
}

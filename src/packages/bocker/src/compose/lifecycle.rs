//! The commands on containers that exist: `start`, `stop`, `restart`,
//! `pause`, `unpause` and `kill`.

use anyhow::{Context, Result, ensure};
use clap::Args;

use super::{
    dry_run,
    model::{all_services, order},
    owned::{self, active, paused},
    project::Loaded,
    say,
    service::await_dependencies,
    tell, up,
};
use crate::{containers::Container, image::config::normalize_signal, store::Store};

/// Which services come first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Dependencies,
    Dependents,
}

#[derive(Args)]
pub struct Start {
    /// Wait until the containers run, or are healthy if they have a health
    /// check
    #[arg(long)]
    wait: bool,
    /// Seconds after which --wait gives up; 0 is no limit
    #[arg(long, value_name = "SECONDS", allow_negative_numbers = true)]
    wait_timeout: Option<i64>,
    services: Vec<String>,
}

#[derive(Args)]
pub struct Kill {
    /// Kill the containers of services that the files no longer have, too
    #[arg(long)]
    remove_orphans: bool,
    /// Signal to send
    #[arg(short, long, default_value = "SIGKILL")]
    signal: String,
    services: Vec<String>,
}

/// Checks the `--timeout` of a command.
pub fn check_timeout(timeout: Option<i64>) -> Result<()> {
    ensure!(
        timeout.is_none_or(|timeout| timeout >= -1),
        "stop timeout must be -1 or nonnegative"
    );
    Ok(())
}

/// The services with these names, or all.
fn selected<'a>(loaded: &'a Loaded, names: &[String], first: Order) -> Result<Vec<&'a str>> {
    loaded.project.require(names)?;
    let mut selected = all_services(&loaded.project);
    selected.retain(|service| names.is_empty() || names.iter().any(|name| name == service));
    if first == Order::Dependents {
        selected.reverse();
    }
    Ok(selected)
}

/// The containers that these services have, or all services.
pub fn containers(
    store: &Store,
    loaded: &Loaded,
    names: &[String],
    first: Order,
) -> Result<Vec<Container>> {
    let services = selected(loaded, names, first)?;
    let mut existing = loaded.service_containers(store)?;
    Ok(services
        .into_iter()
        .filter_map(|service| existing.remove(service))
        .flatten()
        .map(|container| container.record)
        .collect())
}

/// Stops or restarts the containers that the services have.
pub fn stop_or_restart(
    store: &Store,
    loaded: &Loaded,
    services: &[String],
    timeout: Option<i64>,
    restart: bool,
) -> Result<()> {
    check_timeout(timeout)?;
    let first = if restart {
        Order::Dependencies
    } else {
        Order::Dependents
    };
    for container in containers(store, loaded, services, first)? {
        if dry_run() {
            let state = if restart { "Started" } else { "Stopped" };
            say(format_args!("Container {} {state}", container.name));
            continue;
        }
        store.stop_or_restart(&container.name, None, timeout, restart)?;
        tell(&container.name);
    }
    Ok(())
}

/// Starts the containers of the services and of what they depend on.
pub fn start(store: &Store, loaded: &Loaded, options: &Start) -> Result<()> {
    let Loaded { project, .. } = loaded;
    let names = &options.services;
    project.require(names)?;
    let existing = loaded.service_containers(store)?;
    let mut services = order(project, names)?;
    services.retain(|service| {
        let config = &project.services[*service];
        // Nobody asked for the service of a profile that never started.
        existing.contains_key(*service)
            || (config.replicas() > 0 && (!names.is_empty() || config.profiles.is_empty()))
    });
    let services = services
        .into_iter()
        .map(|service| {
            let containers = existing
                .get(service)
                .with_context(|| format!("service {service:?} has no container to start"))?;
            Ok((service, containers))
        })
        .collect::<Result<Vec<_>>>()?;
    for &(service, containers) in &services {
        let mut waited = false;
        for container in containers.iter().map(|container| &container.record) {
            let runs = active(store, container)?;
            if dry_run() {
                if !runs {
                    say(format_args!("Container {} Started", container.name));
                }
                continue;
            }
            if !runs && !waited {
                await_dependencies(store, loaded, service, &|| false)?;
                waited = true;
            }
            if owned::start(store, &container.name)? {
                say(format_args!("Container {} Started", container.name));
            }
        }
    }
    if options.wait {
        let containers = services.iter().flat_map(|(service, containers)| {
            let names = containers.iter().map(|one| one.record.name.as_str());
            names.map(|name| (*service, name))
        });
        up::wait(
            store,
            project,
            containers,
            options.wait_timeout.unwrap_or(0),
        )?;
    }
    Ok(())
}

/// Pauses the running containers of the services, or lets the paused ones go
/// on.
pub fn set_paused(store: &Store, loaded: &Loaded, names: &[String], pause: bool) -> Result<()> {
    let first = if pause {
        Order::Dependents
    } else {
        Order::Dependencies
    };
    for container in containers(store, loaded, names, first)? {
        let name = &container.name;
        if !active(store, &container)? {
            continue;
        }
        let held = paused(store, &container)?;
        ensure!(!(pause && held), "container {name} is already paused");
        ensure!(pause || held, "container {name} is not paused");
        if !dry_run() {
            store.set_paused(name, pause)?;
        }
        let state = if pause { "Paused" } else { "Unpaused" };
        say(format_args!("Container {name} {state}"));
    }
    Ok(())
}

/// Sends a signal to the containers of the services, one-off ones too.
pub fn kill(store: &Store, loaded: &Loaded, options: &Kill) -> Result<()> {
    let signal = normalize_signal(&options.signal)?;
    let services = selected(loaded, &options.services, Order::Dependents)?;
    let place = |service: &Option<String>| match service {
        Some(service) => services.iter().position(|name| name == service),
        None => (options.remove_orphans && options.services.is_empty()).then_some(services.len()),
    };
    let mut targets: Vec<_> = loaded
        .owned(store)?
        .into_iter()
        .filter_map(|owned| Some((place(&owned.service)?, owned.container)))
        .collect();
    targets.sort_by_key(|(place, _)| *place);
    let mut killed = false;
    for (_, container) in targets {
        if active(store, &container)? {
            if !dry_run() {
                store.kill(&container.name, &signal)?;
            }
            say(format_args!("Container {} Killed", container.name));
            killed = true;
        }
    }
    if !killed {
        say(format_args!("No container to kill"));
    }
    Ok(())
}

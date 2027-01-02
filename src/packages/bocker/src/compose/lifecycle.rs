//! `compose stop` and `compose restart`.

use std::collections::BTreeSet;

use anyhow::{Result, ensure};

use super::{model::all_services, project::Loaded};
use crate::store::Store;

/// Stops or restarts the containers that the services have.
pub fn stop_or_restart(
    store: &Store,
    loaded: &Loaded,
    services: &[String],
    timeout: Option<i64>,
    restart: bool,
) -> Result<()> {
    ensure!(
        timeout.is_none_or(|timeout| timeout >= -1),
        "stop timeout must be -1 or nonnegative"
    );
    loaded.project.require(services)?;
    let mut selected = all_services(&loaded.project);
    selected.retain(|service| services.is_empty() || services.iter().any(|name| name == service));
    if !restart {
        selected.reverse();
    }
    let existing: BTreeSet<_> = store
        .project_containers(&loaded.name)?
        .into_iter()
        .map(|container| container.name)
        .collect();
    for service in selected {
        let container = loaded.container(service);
        if existing.contains(&container) {
            store.stop_or_restart(&container, None, timeout, restart)?;
            println!("{container}");
        }
    }
    Ok(())
}

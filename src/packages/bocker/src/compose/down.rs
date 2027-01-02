//! `compose down`.

use std::{collections::BTreeSet, fs, time::Duration};

use anyhow::Result;

use super::{model::all_services, project::Loaded, up};
use crate::store::Store;

/// Removes the containers and networks of the project, and with `volumes`
/// also its volumes.
pub fn run(store: &Store, loaded: &Loaded, volumes: bool) -> Result<()> {
    let Loaded { project, name, .. } = loaded;
    let _lock = up::lock_project(store, name)?;
    let existing: BTreeSet<_> = store
        .project_containers(name)?
        .into_iter()
        .map(|c| c.name)
        .collect();
    let known = all_services(project)
        .iter()
        .rev()
        .map(|service| project.services[*service].name(name, service))
        .collect::<Vec<_>>();
    for container in known
        .iter()
        .filter(|container| existing.contains(*container))
        .chain(
            existing
                .iter()
                .filter(|container| !known.contains(container)),
        )
    {
        let removed = store
            .stop(container, Duration::from_secs(1))
            // A `compose run` in the foreground may still hold it.
            .and_then(|()| store.remove_container(container, true, false));
        // One made with `run --rm` removes itself.
        if removed.is_err() && store.resolve_container(container).is_ok() {
            removed?;
        }
    }
    {
        let _lock = store.lock()?;
        for network in store.networks()? {
            if network.labels.get("com.docker.compose.project") == Some(name)
                && network.containers.is_empty()
            {
                store.remove_network_locked(&network)?;
                eprintln!("Network {} Removed", network.name);
            }
        }
    }
    if volumes {
        let _lock = store.lock()?;
        let users = store.volume_users()?;
        for volume in store.volumes()? {
            if volume.labels.get("com.docker.compose.project") == Some(name)
                && !users.contains_key(&volume.name)
            {
                store.remove_volume_locked(&volume.name)?;
            }
        }
        let volumes_root = store.root.join("volumes").join(name);
        if volumes_root.is_dir() && !volumes_root.join("volume.json").exists() {
            fs::remove_dir_all(&volumes_root)?;
        }
    }
    Ok(())
}

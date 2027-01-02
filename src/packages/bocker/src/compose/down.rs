//! `compose down`.

use std::{collections::BTreeSet, fs};

use anyhow::Result;
use clap::{Args, ValueEnum};

use super::{
    dry_run, lifecycle::check_timeout, model::all_services, owned::active, project::Loaded, say, up,
};
use crate::{image::remove::Refusal, store::Store};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Rmi {
    /// Those that Compose builds
    Local,
    All,
}

#[derive(Args, Default)]
pub struct Down {
    /// Remove the containers of services that the files no longer have
    #[arg(long)]
    remove_orphans: bool,
    /// Remove the images of the services too
    #[arg(long, value_enum)]
    rmi: Option<Rmi>,
    /// Seconds before SIGKILL. Use -1 for an indefinite wait
    #[arg(short = 't', long, allow_negative_numbers = true)]
    timeout: Option<i64>,
    /// Remove the project's volumes and the anonymous ones of its containers
    #[arg(short = 'v', long)]
    volumes: bool,
    services: Vec<String>,
}

impl Down {
    /// Removes the project as `down` does without options. Of one that is
    /// only a name, no service is known, and thus all containers are orphans.
    pub fn all(loaded: &Loaded) -> Self {
        Self {
            remove_orphans: loaded.files.is_empty(),
            ..Self::default()
        }
    }
}

/// Stops and removes a container.
pub fn remove(store: &Store, container: &str, timeout: Option<i64>, volumes: bool) -> Result<()> {
    if dry_run() {
        say(format_args!("Container {container} Removed"));
        return Ok(());
    }
    let removed = up::stop_soon(store, container, timeout)
        // A `compose run` in the foreground may still hold it.
        .and_then(|()| store.remove_container(container, true, volumes));
    // One made with `run --rm` removes itself.
    if removed.is_err() && store.resolve_container(container).is_ok() {
        removed?;
    }
    say(format_args!("Container {container} Removed"));
    Ok(())
}

/// Removes the containers and networks of the project, and on request also
/// its volumes, images and orphans.
pub fn run(store: &Store, loaded: &Loaded, options: &Down) -> Result<()> {
    let Loaded { project, name, .. } = loaded;
    check_timeout(options.timeout)?;
    project.require(&options.services)?;
    let mut services = all_services(project);
    if !options.services.is_empty() {
        services.retain(|service| options.services.iter().any(|name| name == service));
    }
    let _lock = up::lock_project(store, name)?;
    let owned = loaded.owned(store)?;
    // A dry run leaves them, so they still seem to use the rest.
    let mut gone = BTreeSet::new();
    for service in services.iter().rev() {
        for owned in &owned {
            // One that `compose run` made is an orphan once it has ended.
            if owned.service.as_deref() == Some(*service)
                && (!owned.one_off || active(store, &owned.container)?)
            {
                remove(
                    store,
                    &owned.container.name,
                    options.timeout,
                    options.volumes,
                )?;
                gone.insert(owned.container.id.clone());
            }
        }
    }
    if options.remove_orphans {
        for container in loaded.orphans(store)? {
            remove(store, &container.name, options.timeout, options.volumes)?;
            gone.insert(container.id);
        }
    }
    remove_networks(store, loaded, options, &services, &gone)?;
    if options.volumes {
        remove_volumes(store, loaded, options, &services, &gone)?;
    }
    if let Some(rmi) = options.rmi {
        remove_images(store, loaded, rmi, &services, &gone)?;
    }
    Ok(())
}

fn remove_networks(
    store: &Store,
    loaded: &Loaded,
    options: &Down,
    services: &[&str],
    gone: &BTreeSet<String>,
) -> Result<()> {
    let Loaded { project, name, .. } = loaded;
    let used: BTreeSet<String> = services
        .iter()
        .flat_map(|service| project.services[*service].network_names())
        .map(|network| project.network_name(network))
        .collect();
    let _lock = store.lock()?;
    for network in store.networks()? {
        if network.labels.get("com.docker.compose.project") == Some(name)
            && network.containers.keys().all(|id| gone.contains(id))
            && !project.is_external(false, &network.name)
            && (options.services.is_empty() || used.contains(&network.name))
        {
            if !dry_run() {
                store.remove_network_locked(&network)?;
            }
            say(format_args!("Network {} Removed", network.name));
        }
    }
    Ok(())
}

fn remove_volumes(
    store: &Store,
    loaded: &Loaded,
    options: &Down,
    services: &[&str],
    gone: &BTreeSet<String>,
) -> Result<()> {
    let Loaded { project, name, .. } = loaded;
    let used: BTreeSet<String> = services
        .iter()
        .flat_map(|service| &project.services[*service].volumes)
        .filter_map(|mount| Some(project.volume_name(mount.volume()?)))
        .collect();
    let _lock = store.lock()?;
    let users = store.volume_users()?;
    for volume in store.volumes()? {
        if volume.labels.get("com.docker.compose.project") == Some(name)
            && users
                .get(&volume.name)
                .is_none_or(|users| users.iter().all(|id| gone.contains(id)))
            && !project.is_external(true, &volume.name)
            && (options.services.is_empty() || used.contains(&volume.name))
        {
            if !dry_run() {
                store.remove_volume_locked(&volume.name)?;
            }
            say(format_args!("Volume {} Removed", volume.name));
        }
    }
    let volumes_root = store.root.join("volumes").join(name);
    if !dry_run()
        && options.services.is_empty()
        && volumes_root.is_dir()
        && !volumes_root.join("volume.json").exists()
    {
        fs::remove_dir_all(&volumes_root)?;
    }
    Ok(())
}

/// Removes images, except those that other containers use.
fn remove_images(
    store: &Store,
    loaded: &Loaded,
    rmi: Rmi,
    services: &[&str],
    gone: &BTreeSet<String>,
) -> Result<()> {
    let Loaded { project, name, .. } = loaded;
    let images: BTreeSet<String> = services
        .iter()
        .map(|service| (*service, &project.services[*service]))
        .filter(|(_, config)| rmi == Rmi::All || config.build.is_some())
        .map(|(service, config)| config.image(name, service))
        .collect();
    if dry_run() {
        let index = store.index()?;
        let containers = store.container_records()?;
        for image in images {
            let Some(found) = index.lookup(&image)? else {
                continue;
            };
            let id = &found.image.id;
            let used = containers
                .iter()
                .any(|container| container.image_id == *id && !gone.contains(&container.id));
            // With another name left, only this one goes.
            let state = if used && index.tags.values().filter(|tag| *tag == id).count() < 2 {
                "Resource is still in use"
            } else {
                "Removed"
            };
            say(format_args!("Image {image} {state}"));
        }
        return Ok(());
    }
    for image in images {
        for removed in store.remove_images(std::slice::from_ref(&image), &[], false)? {
            match removed {
                Ok(_) => say(format_args!("Image {image} Removed")),
                Err(error) => match error.downcast_ref() {
                    Some(Refusal::NotLoaded(_)) => {}
                    Some(Refusal::Conflict(_)) => {
                        say(format_args!("Image {image} Resource is still in use"));
                    }
                    Some(Refusal::NoPlatform(_) | Refusal::EveryName) | None => return Err(error),
                },
            }
        }
    }
    Ok(())
}

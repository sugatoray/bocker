//! Which containers belong to which service, and which to none any more.

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::{down, project::Loaded, resources::Mount, say};
use crate::{
    containers::Container,
    store::{Store, digest},
};

const SERVICE: &str = "com.docker.compose.service";
const NUMBER: &str = "com.docker.compose.container-number";
const ONE_OFF: &str = "com.docker.compose.oneoff";
/// What the service was when its container was made.
const CONFIG_HASH: &str = "com.docker.compose.config-hash";

/// Settings that don't change the container itself.
const NOT_HASHED: [&str; 6] = [
    "build",
    "depends_on",
    "develop",
    "profiles",
    "pull_policy",
    "scale",
];

/// A container of the project.
pub struct Owned {
    /// None if the project has no such service now.
    pub service: Option<String>,
    /// Made by `compose run`.
    pub one_off: bool,
    pub container: Container,
}

impl Owned {
    /// Whether nothing in the project is about it any more.
    fn orphan(&self, store: &Store) -> Result<bool> {
        Ok(self.service.is_none() || (self.one_off && !active(store, &self.container)?))
    }
}

/// A container of a service, with its number.
pub struct Numbered {
    pub number: u32,
    pub record: Container,
}

/// Whether a container runs or is paused.
pub fn active(store: &Store, container: &Container) -> Result<bool> {
    let state = store.state(&container.key)?;
    Ok(matches!(
        state["status"].as_str(),
        Some("running" | "paused")
    ))
}

pub fn paused(store: &Store, container: &Container) -> Result<bool> {
    Ok(store.state(&container.key)?["status"] == "paused")
}

/// Starts a container that doesn't run, and says whether it did.
pub fn start(store: &Store, name: &str) -> Result<bool> {
    let container = store.resolve_container(name)?;
    let state = store.state(&container.key)?;
    ensure!(
        state["status"] != "paused",
        "{name}: cannot start a paused container, try unpause instead"
    );
    if state["status"] == "running" {
        return Ok(false);
    }
    ensure!(
        store.start(name, true, false)?.success(),
        "could not start {name}; see compose logs"
    );
    Ok(true)
}

impl Loaded {
    /// The project's containers. Those of an older Bocker have no labels, and
    /// are known by their names.
    pub fn owned(&self, store: &Store) -> Result<Vec<Owned>> {
        let services = || {
            let Self { project, .. } = self;
            project.services.iter().chain(&project.inactive)
        };
        let owned = store
            .project_containers(&self.name)?
            .into_iter()
            .map(|container| {
                let label = container.labels.get(SERVICE);
                let service = services()
                    .find(|(service, config)| match label {
                        Some(label) => label == *service,
                        None => config.name(&self.name, service, 1) == container.name,
                    })
                    .map(|(service, _)| service.clone());
                Owned {
                    service,
                    one_off: container
                        .labels
                        .get(ONE_OFF)
                        .is_some_and(|value| value == "True"),
                    container,
                }
            })
            .collect();
        Ok(owned)
    }

    /// The containers that each service has, by their numbers. They can have
    /// other names than the files give them now.
    pub fn service_containers(&self, store: &Store) -> Result<BTreeMap<String, Vec<Numbered>>> {
        let mut found = BTreeMap::<String, Vec<Numbered>>::new();
        for owned in self.owned(store)? {
            let Some(service) = owned.service.filter(|_| !owned.one_off) else {
                continue;
            };
            let record = owned.container;
            let number = record.labels.get(NUMBER);
            found.entry(service).or_default().push(Numbered {
                number: number.and_then(|number| number.parse().ok()).unwrap_or(1),
                record,
            });
        }
        for containers in found.values_mut() {
            containers.sort_by_key(|container| container.number);
        }
        Ok(found)
    }

    /// The name of the first container that a service has, or would get.
    pub fn first_container(&self, store: &Store, service: &str) -> Result<String> {
        let found = self.service_containers(store)?;
        match found.get(service).and_then(|containers| containers.first()) {
            Some(first) => Ok(first.record.name.clone()),
            None => self.project.container(service),
        }
    }

    pub fn orphans(&self, store: &Store) -> Result<Vec<Container>> {
        let mut orphans = Vec::new();
        for owned in self.owned(store)? {
            if owned.orphan(store)? {
                orphans.push(owned.container);
            }
        }
        Ok(orphans)
    }

    /// Removes the orphans, or says that they are there.
    pub fn settle_orphans(&self, store: &Store, remove: bool, timeout: Option<i64>) -> Result<()> {
        let on = |name| {
            self.variables.get(name).is_some_and(|value| {
                matches!(value.as_str(), "1" | "t" | "T" | "true" | "TRUE" | "True")
            })
        };
        let orphans = self.orphans(store)?;
        if remove || on("COMPOSE_REMOVE_ORPHANS") {
            for container in &orphans {
                down::remove(store, &container.name, timeout, false)?;
            }
        } else if !orphans.is_empty() && !on("COMPOSE_IGNORE_ORPHANS") {
            let names: Vec<_> = orphans.iter().map(|orphan| orphan.name.as_str()).collect();
            say(format_args!(
                "bocker: warning: Found orphan containers ({}) for this project. If you removed or renamed this service in your Compose file, run this command with --remove-orphans to remove them.",
                names.join(", ")
            ));
        }
        Ok(())
    }

    /// The labels by which Compose finds the container of a service again.
    pub fn service_labels(&self, service: &str, number: u32) -> Result<Vec<String>> {
        let mut labels = self.source_labels(service, "False");
        labels.extend([
            format!("{NUMBER}={number}"),
            format!("{CONFIG_HASH}={}", self.config_hash(service)?),
        ]);
        Ok(labels)
    }

    /// The labels of a container that `compose run` makes.
    pub fn one_off_labels(&self, service: &str) -> Vec<String> {
        self.source_labels(service, "True")
    }

    /// The labels that say where a container comes from.
    fn source_labels(&self, service: &str, one_off: &str) -> Vec<String> {
        let files: Vec<_> = self
            .files
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        let directory = self.directory.display();
        vec![
            format!("com.docker.compose.project={}", self.name),
            format!(
                "com.docker.compose.project.config_files={}",
                files.join(",")
            ),
            format!("com.docker.compose.project.working_dir={directory}"),
            format!("{SERVICE}={service}"),
            format!("{ONE_OFF}={one_off}"),
        ]
    }

    pub fn config_hash(&self, service: &str) -> Result<String> {
        let config = &self.project.services[service];
        // Its maps are sorted, so the order in the file makes no difference.
        let mut settings = serde_json::to_value(config)?;
        let map = settings.as_object_mut().context("service settings")?;
        map.retain(|key, _| !NOT_HASHED.contains(&key.as_str()));
        if let Some(deploy) = map.get_mut("deploy").and_then(Value::as_object_mut) {
            deploy.remove("replicas");
            if deploy.is_empty() {
                map.remove("deploy");
            }
        }
        let mut text = settings.to_string();
        let mut paths = config.volumes.iter().filter_map(Mount::host_path);
        if paths.any(|path| !path.starts_with('/')) {
            text += &self.directory.display().to_string();
        }
        digest(text.as_bytes())
    }

    /// Whether the container is no longer what the files ask for.
    pub fn outdated(&self, store: &Store, service: &str, container: &Numbered) -> Result<bool> {
        let Numbered { number, record } = container;
        let Some(hash) = record.labels.get(CONFIG_HASH) else {
            return Ok(false); // An older Bocker made it, so nobody knows.
        };
        if *hash != self.config_hash(service)? || record.name != self.container(service, *number) {
            return Ok(true);
        }
        if record
            .joined()
            .any(|shared| store.resolve_container(shared).is_err())
        {
            return Ok(true);
        }
        let image = self.project.services[service].image(&self.name, service);
        Ok(store
            .index()?
            .lookup(&image)?
            .is_some_and(|image| image.image.id != record.image_id))
    }
}

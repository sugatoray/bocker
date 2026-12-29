//! What a running container is connected to, for Docker's network `connect`
//! and `disconnect` and volume `mount` and `unmount` events.
//!
//! Each execution lists its networks and volumes in a file, written as they
//! are connected and removed as they are let go. So whoever sees the end of
//! the execution (the monitor, an attached start or a failed launch) records
//! exactly what was opened, once.
use std::{collections::BTreeMap, fs, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{Container, execution};
use crate::{
    networks::Network,
    store::{Store, read_json},
};

const ATTACHED: &str = "attached.json";

#[derive(Default, Deserialize, Serialize)]
struct Attached {
    networks: Vec<Joined>,
    volumes: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Joined {
    id: String,
    name: String,
    driver: String,
}

impl Joined {
    fn new(network: &Network) -> Self {
        Self {
            id: network.id.clone(),
            name: network.name.clone(),
            driver: network.driver.clone(),
        }
    }
}

/// Bocker has no other volume driver.
fn volume_attributes(container: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("driver".into(), "local".into()),
        ("container".into(), container.into()),
    ])
}

impl Store {
    /// Records an event of a network, with Docker's attributes.
    pub(crate) fn network_event(&self, action: &str, network: &Network, container: Option<&str>) {
        self.joined_event(action, &Joined::new(network), container);
    }

    fn joined_event(&self, action: &str, network: &Joined, container: Option<&str>) {
        let mut attributes = BTreeMap::from([
            ("name".into(), network.name.clone()),
            ("type".into(), network.driver.clone()),
        ]);
        if let Some(container) = container {
            attributes.insert("container".into(), container.into());
        }
        self.record_event("network", action, &network.id, attributes);
    }

    /// Records Docker's event for a prune of networks or volumes.
    pub(crate) fn prune_event(&self, kind: &str, reclaimed: u64) {
        let attributes = BTreeMap::from([("reclaimed".into(), reclaimed.to_string())]);
        self.record_event(kind, "prune", "", attributes);
    }

    /// Records the networks and volumes an execution starts with.
    pub(super) fn record_attached(&self, record: &Container, execution: &Path) {
        let mut attached = Attached::default();
        let endpoints = crate::networks::ordered_endpoints(record);
        let mut references: Vec<&str> = endpoints.map(|e| e.network_id.as_str()).collect();
        if references.is_empty() {
            references.extend(record.network_mode.as_deref());
        }
        for reference in references {
            if let Ok(network) = self.find_network(reference) {
                self.network_event("connect", &network, Some(&record.id));
                attached.networks.push(Joined::new(&network));
            }
        }
        for mount in &record.mounts {
            let Some(name) = &mount.name else { continue };
            let mut attributes = volume_attributes(&record.id);
            attributes.insert("destination".into(), mount.destination.clone());
            // Docker leaves a volume's propagation empty.
            attributes.insert("propagation".into(), String::new());
            attributes.insert("read/write".into(), mount.rw.to_string());
            self.record_event("volume", "mount", name, attributes);
            attached.volumes.push(name.clone());
        }
        save(execution, &attached);
    }

    /// Records that an execution let go of its networks and volumes, unless
    /// that has been recorded already. Docker does so before `die`.
    pub(super) fn record_detached(&self, container: &str, execution: &Path) {
        let path = execution.join(ATTACHED);
        let Ok(attached) = read_json::<Attached>(&path) else {
            return;
        };
        if fs::remove_file(&path).is_err() {
            return;
        }
        for network in &attached.networks {
            self.joined_event("disconnect", network, Some(container));
        }
        for volume in &attached.volumes {
            self.record_event("volume", "unmount", volume, volume_attributes(container));
        }
    }

    /// Records that a running container joined `network`.
    pub(crate) fn record_connected(&self, record: &Container, network: &Network) {
        self.change_attached(record, |attached| {
            attached.networks.push(Joined::new(network));
            self.network_event("connect", network, Some(&record.id));
        });
    }

    /// Records that a running container left `network`, if it was on it.
    pub(crate) fn record_disconnected(&self, record: &Container, network: &Network) {
        self.change_attached(record, |attached| {
            let before = attached.networks.len();
            attached.networks.retain(|joined| joined.id != network.id);
            if attached.networks.len() < before {
                self.network_event("disconnect", network, Some(&record.id));
            }
        });
    }

    fn change_attached(&self, record: &Container, change: impl FnOnce(&mut Attached)) {
        let Ok(bundle) = self.bundle(&record.key) else {
            return;
        };
        let Ok(Some(execution)) = execution::current(&bundle) else {
            return;
        };
        if let Ok(mut attached) = read_json::<Attached>(&execution.join(ATTACHED)) {
            change(&mut attached);
            save(&execution, &attached);
        }
    }
}

/// Like an event, the list never fails the change it describes.
fn save(execution: &Path, attached: &Attached) {
    let result: Result<()> = serde_json::to_string(attached)
        .map_err(Into::into)
        .and_then(|text| execution::write_atomic(&execution.join(ATTACHED), &text));
    if let Err(error) = result {
        eprintln!("bocker: warning: could not save the container's connections: {error:#}");
    }
}

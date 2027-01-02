//! Joins containers on user-defined networks to the network holder at each
//! start: their spec then names the holder's user namespace and the
//! container's endpoint network namespace by path, with no ID mappings of
//! its own. The container's own mappings are kept in the bundle so they come
//! back when it leaves every network, and so `exec --user` can check them.

use std::{fs, path::Path};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{holder, ordered_endpoints};
use crate::{containers::Container, store::Store};

/// The container's own `uidMappings` and `gidMappings`, while it uses the
/// holder's user namespace.
const SAVED_MAPPINGS: &str = "id-mappings.json";

/// Whether every range of OCI `mappings` lies inside one line of a kernel
/// `uid_map`/`gid_map` with the same host IDs.
fn covers(map: &str, mappings: &Value) -> bool {
    let lines: Vec<[u64; 3]> = map
        .lines()
        .filter_map(|line| {
            let fields: Vec<u64> = line
                .split_whitespace()
                .filter_map(|field| field.parse().ok())
                .collect();
            <[u64; 3]>::try_from(fields).ok()
        })
        .collect();
    mappings.as_array().into_iter().flatten().all(|mapping| {
        let [inside, outside, size] =
            ["containerID", "hostID", "size"].map(|key| mapping[key].as_u64().unwrap_or(0));
        lines.iter().any(|[start, host, count]| {
            inside >= *start && inside + size <= start + count && outside == host + (inside - start)
        })
    })
}

/// Points `spec` at the given namespaces, dropping its own ID mappings.
fn use_namespaces(spec: &mut Value, userns: &str, netns: &str) -> Result<()> {
    let linux = spec["linux"].as_object_mut().context("spec linux")?;
    linux.remove("uidMappings");
    linux.remove("gidMappings");
    for namespace in linux["namespaces"]
        .as_array_mut()
        .context("spec namespaces")?
    {
        match namespace["type"].as_str() {
            Some("user") => namespace["path"] = json!(userns),
            Some("network") => namespace["path"] = json!(netns),
            _ => {}
        }
    }
    Ok(())
}

/// Gives `spec` its own namespaces and `mappings` back.
fn own_namespaces(spec: &mut Value, mappings: &Value) -> Result<()> {
    let linux = spec["linux"].as_object_mut().context("spec linux")?;
    for key in ["uidMappings", "gidMappings"] {
        linux.insert(key.into(), mappings[key].clone());
    }
    for namespace in linux["namespaces"]
        .as_array_mut()
        .context("spec namespaces")?
    {
        if let Some(entry) = namespace.as_object_mut() {
            entry.remove("path");
        }
    }
    Ok(())
}

/// The spec to check `exec --user` against: the container's own mappings
/// while it uses the holder's namespace.
pub fn mapping_spec(bundle: &Path, spec: &Value) -> Result<Value> {
    let saved = bundle.join(SAVED_MAPPINGS);
    if !saved.exists() {
        return Ok(spec.clone());
    }
    Ok(json!({"linux": crate::store::read_json::<Value>(&saved)?}))
}

fn reply_ok(reply: Value) -> Result<Value> {
    if reply["ok"] != true {
        bail!(
            "network holder: {}",
            reply["error"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(reply)
}

/// Gives `spec` the user namespace at `path`, which must map its IDs.
pub(crate) fn share_user_namespace(
    bundle: &Path,
    spec: &mut Value,
    path: &str,
    missing: &str,
) -> Result<()> {
    let own = json!({
        "uidMappings": spec["linux"]["uidMappings"],
        "gidMappings": spec["linux"]["gidMappings"],
    });
    let process = Path::new(path).parent().and_then(Path::parent);
    let process = process.context("bad namespace path")?;
    for (file, key) in [("uid_map", "uidMappings"), ("gid_map", "gidMappings")] {
        let map = fs::read_to_string(process.join(file))?;
        ensure!(covers(&map, &own[key]), "{missing}");
    }
    fs::write(bundle.join(SAVED_MAPPINGS), own.to_string())?;
    let linux = spec["linux"].as_object_mut().context("spec linux")?;
    linux.remove("uidMappings");
    linux.remove("gidMappings");
    for namespace in linux["namespaces"].as_array_mut().context("namespaces")? {
        if namespace["type"] == "user" {
            namespace["path"] = json!(path);
        }
    }
    Ok(())
}

impl Store {
    /// What the holder needs for each of `record`'s networks, in interface
    /// order.
    fn attachments(&self, record: &Container) -> Result<Vec<Value>> {
        ordered_endpoints(record)
            .map(|endpoint| {
                let network = self.find_network(&endpoint.network_id)?;
                Ok(super::attachment(
                    &record.name,
                    &record.id,
                    endpoint,
                    network.internal,
                ))
            })
            .collect()
    }

    /// Prepares `spec` for a start of `record`. On a user-defined network
    /// the container is attached to the holder and its ID is returned, so
    /// the caller can report the workload with [`Store::network_started`].
    pub(crate) fn join_networks(
        &self,
        record: &Container,
        bundle: &Path,
        spec: &mut Value,
    ) -> Result<Option<String>> {
        let saved = bundle.join(SAVED_MAPPINGS);
        let endpoints = self.attachments(record)?;
        if endpoints.is_empty() {
            if saved.exists() {
                own_namespaces(spec, &crate::store::read_json(&saved)?)?;
                fs::remove_file(&saved)?;
            }
            return Ok(None);
        }
        if holder::request_running(&self.root, &json!({"op": "status"}))?.is_none() {
            self.reattach_running(&record.id);
        }
        let reply = reply_ok(holder::request(
            &self.root,
            &json!({"op": "attach", "container": record.id, "endpoints": endpoints,
                "dns": record.dns.dns}),
        )?)?;
        let (Some(userns), Some(netns)) =
            (reply["userns_path"].as_str(), reply["netns_path"].as_str())
        else {
            bail!("network holder: incomplete attach reply");
        };
        let result = (|| {
            if !saved.exists() {
                let own = json!({
                    "uidMappings": spec["linux"]["uidMappings"],
                    "gidMappings": spec["linux"]["gidMappings"],
                });
                fs::write(&saved, own.to_string())?;
            }
            let own: Value = crate::store::read_json(&saved)?;
            let holder_proc = Path::new(userns).parent().and_then(Path::parent);
            let holder_proc = holder_proc.context("network holder: bad namespace path")?;
            for (file, key) in [("uid_map", "uidMappings"), ("gid_map", "gidMappings")] {
                let map = fs::read_to_string(holder_proc.join(file))
                    .with_context(|| format!("read the network holder's {file}"))?;
                ensure!(
                    covers(&map, &own[key]),
                    "container {} uses user or group IDs that the shared network namespace does not map; \
                     install newuidmap and newgidmap (the uidmap package), then start it again once no \
                     container on a user-defined network is running",
                    record.name
                );
            }
            use_namespaces(spec, userns, netns)
        })();
        if result.is_err() {
            self.leave_networks(&record.id);
        }
        result.map(|()| Some(record.id.clone()))
    }

    /// Tells the holder the workload's process, so it detaches the container
    /// when that process exits.
    pub(crate) fn network_started(&self, container: &str, pid: i32) -> Result<()> {
        let reply = holder::request(
            &self.root,
            &json!({"op": "started", "container": container, "pid": pid}),
        )?;
        // Already detached: the workload exited and its monitor said so.
        if reply["error"]
            .as_str()
            .is_some_and(|error| error.ends_with(holder::NOT_ATTACHED))
        {
            return Ok(());
        }
        reply_ok(reply).map(drop)
    }

    /// Detaches a container whose workload is gone. Best effort: a holder
    /// that is not running, or does not know it, has nothing to do.
    pub(crate) fn leave_networks(&self, container: &str) {
        let _ =
            holder::request_running(&self.root, &json!({"op": "detach", "container": container}));
    }

    /// After the holder died, rebuilds the links of members that still run,
    /// so the new holder shares their user namespace.
    fn reattach_running(&self, except: &str) {
        let Ok(records) = self.container_records() else {
            return;
        };
        for record in records {
            if record.id == except || record.networks.is_empty() {
                continue;
            }
            let Ok(state) = self.state(&record.key) else {
                continue;
            };
            let pid = state["pid"].as_i64().filter(|pid| *pid > 0);
            let (true, Some(pid)) = (state["status"] == "running", pid) else {
                continue;
            };
            let endpoints = match self.attachments(&record) {
                Ok(endpoints) => endpoints,
                Err(error) => {
                    eprintln!("bocker: reconnect {}: {error:#}", record.name);
                    continue;
                }
            };
            let body = json!({"op": "attach", "container": record.id, "endpoints": endpoints, "pid": pid,
                    "dns": record.dns.dns});
            let result = holder::request(&self.root, &body)
                .and_then(reply_ok)
                .and_then(|_| self.network_started(&record.id, pid as i32));
            if let Err(error) = result {
                eprintln!("bocker: reconnect {}: {error:#}", record.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_needs_matching_host_ids_inside_one_range() {
        let map = "         0      30033          1\n         1     100000      65536\n";
        let root = json!([{"containerID": 0, "hostID": 30033, "size": 1}]);
        assert!(covers(map, &root));
        let user = json!([{"containerID": 0, "hostID": 30033, "size": 1},
            {"containerID": 1, "hostID": 100000, "size": 65536}]);
        assert!(covers(map, &user));
        assert!(!covers("0 30033 1\n", &user));
        let other_host = json!([{"containerID": 0, "hostID": 1000, "size": 1}]);
        assert!(!covers(map, &other_host));
        let too_wide = json!([{"containerID": 1, "hostID": 100000, "size": 65537}]);
        assert!(!covers(map, &too_wide));
    }

    #[test]
    fn specs_switch_between_joined_and_own_namespaces() {
        let mappings = json!({"uidMappings": [{"containerID": 0, "hostID": 5, "size": 1}],
            "gidMappings": [{"containerID": 0, "hostID": 6, "size": 1}]});
        let own = json!({"linux": {
            "uidMappings": mappings["uidMappings"], "gidMappings": mappings["gidMappings"],
            "namespaces": [{"type": "pid"}, {"type": "user"}, {"type": "network"}]}});
        let mut spec = own.clone();
        use_namespaces(&mut spec, "/proc/9/ns/user", "/proc/9/fd/4").unwrap();
        assert!(spec["linux"].get("uidMappings").is_none());
        assert_eq!(
            spec["linux"]["namespaces"],
            json!([{"type": "pid"}, {"type": "user", "path": "/proc/9/ns/user"},
                {"type": "network", "path": "/proc/9/fd/4"}])
        );
        own_namespaces(&mut spec, &mappings).unwrap();
        assert_eq!(spec, own);
    }
}

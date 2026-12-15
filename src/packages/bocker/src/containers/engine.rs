//! Containers in the shapes the Docker Engine API returns: the summaries of
//! `GET /containers/json` and the document of `GET /containers/{id}/json`.

use std::{path::Path, time::SystemTime};

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use super::{Container, Store, execution, listing, read_json, supervision};
use crate::ports;

/// Docker's zero time, used for times that never happened.
const ZERO_TIME: &str = "0001-01-01T00:00:00Z";

/// The `docker ps` status column and the run times it was built from.
pub(super) fn status_text(
    bundle: &Path,
    status: &str,
    now: SystemTime,
) -> Result<(String, execution::RunTimes)> {
    let times = execution::run_times(
        bundle,
        !matches!(status, "running" | "paused" | "created" | "creating"),
    )?;
    let up = || listing::human_duration(now, times.started.unwrap_or(now));
    let text = match status {
        "running" => format!("Up {}{}", up(), supervision::health_suffix(bundle)?),
        "paused" => format!("Up {} (Paused)", up()),
        "created" | "creating" => "Created".to_owned(),
        _ => match times.exited {
            Some((code, at)) => {
                format!("Exited ({code}) {} ago", listing::human_duration(now, at))
            }
            None => "Exited".to_owned(),
        },
    };
    Ok((text, times))
}

/// Docker's name for a runtime status.
fn docker_state(status: &str) -> &'static str {
    match status {
        "running" => "running",
        "paused" => "paused",
        "created" | "creating" => "created",
        _ => "exited",
    }
}

fn rfc3339(time: SystemTime) -> String {
    DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn unix_created(container: &Container) -> i64 {
    container
        .created
        .as_deref()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map_or(0, |at| at.timestamp())
}

fn network_mode(container: &Container) -> String {
    container
        .network_mode
        .clone()
        .unwrap_or_else(|| "none".into())
}

fn networks(container: &Container) -> Value {
    let mut networks = Map::new();
    for (name, endpoint) in &container.networks {
        networks.insert(
            name.clone(),
            json!({
                "NetworkID": endpoint.network_id,
                "EndpointID": endpoint.endpoint_id,
                "Gateway": endpoint.gateway.to_string(),
                "IPAddress": endpoint.ip_address.to_string(),
                "IPPrefixLen": endpoint.prefix,
                "Aliases": endpoint.aliases,
                "MacAddress": "",
            }),
        );
    }
    Value::Object(networks)
}

fn protocol(binding: &ports::Binding) -> &'static str {
    match binding.protocol {
        ports::Protocol::Tcp => "tcp",
        ports::Protocol::Udp => "udp",
    }
}

/// `{"80/tcp": [{"HostIp": "127.0.0.1", "HostPort": "8080"}]}`
fn port_map(bindings: &[ports::Binding]) -> Value {
    let mut map = Map::new();
    for binding in bindings {
        let key = format!("{}/{}", binding.target, protocol(binding));
        let entry = map.entry(key).or_insert_with(|| json!([]));
        entry.as_array_mut().expect("array").push(json!({
            "HostIp": binding.address.ip().to_string(),
            "HostPort": binding.address.port().to_string(),
        }));
    }
    Value::Object(map)
}

fn process_args(config: &Value) -> Vec<String> {
    config["process"]["args"]
        .as_array()
        .map(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The entrypoint the container started from: `--entrypoint`, or else its
/// image's. `None` when the image is gone and the split can't be known.
fn entrypoint(store: &Store, container: &Container) -> Result<Option<Vec<String>>> {
    match container.entrypoint_override.as_deref() {
        Some("") => return Ok(Some(Vec::new())),
        Some(value) => return Ok(Some(vec![value.to_owned()])),
        None => {}
    }
    let index = store.index()?;
    Ok(index.images.get(&container.image_id).map(|image| {
        image.config["config"]["Entrypoint"]
            .as_array()
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }))
}

/// Docker's `Config.Entrypoint` and `Config.Cmd` for the stored arguments:
/// null for an empty part, and the whole command as `Cmd` when the
/// entrypoint can't be known.
fn split_command(entrypoint: Option<Vec<String>>, args: &[String]) -> (Value, Value) {
    let list = |parts: &[String]| {
        if parts.is_empty() {
            Value::Null
        } else {
            json!(parts)
        }
    };
    match entrypoint {
        Some(entrypoint) if args.starts_with(&entrypoint) => {
            (list(&entrypoint), list(&args[entrypoint.len()..]))
        }
        _ => (Value::Null, list(args)),
    }
}

/// Splits a restart policy such as `on-failure:3` into Docker's name and count.
fn restart_policy(policy: Option<&str>) -> Value {
    let policy = policy.unwrap_or("no");
    let (name, count) = policy.split_once(':').unwrap_or((policy, "0"));
    json!({ "Name": name, "MaximumRetryCount": count.parse::<u32>().unwrap_or(0) })
}

impl Store {
    /// One `GET /containers/json` summary per container, running or not.
    pub(crate) fn engine_containers(&self) -> Result<Vec<Value>> {
        let now = SystemTime::now();
        let mut summaries = Vec::new();
        let mut records = self.container_records()?;
        records.sort_by_key(|record| std::cmp::Reverse(unix_created(record)));
        for container in records {
            let bundle = self.bundle(&container.key)?;
            let state = self.state(&container.key)?;
            let status = state["status"].as_str().context("missing runtime status")?;
            let (status_text, _) = status_text(&bundle, status, now)?;
            let config: Value = read_json(&bundle.join("config.json"))?;
            let running = matches!(status, "running" | "paused");
            let ports: Vec<Value> = if running {
                ports::bindings(&bundle)?
                    .iter()
                    .map(|binding| {
                        json!({
                            "IP": binding.address.ip().to_string(),
                            "PrivatePort": binding.target,
                            "PublicPort": binding.address.port(),
                            "Type": protocol(binding),
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            summaries.push(json!({
                "Id": container.id,
                "Names": [format!("/{}", container.name)],
                "Image": container.image,
                "ImageID": container.image_id,
                "Command": process_args(&config).join(" "),
                "Created": unix_created(&container),
                "Ports": ports,
                "Labels": container.labels,
                "State": docker_state(status),
                "Status": status_text,
                "HostConfig": { "NetworkMode": network_mode(&container) },
                "NetworkSettings": { "Networks": networks(&container) },
                "Mounts": container.mounts,
            }));
        }
        Ok(summaries)
    }

    /// Bytes a container added or changed relative to its image, and the
    /// size of its image, or `None` when the image is gone. The caller holds
    /// the store lock.
    pub(crate) fn container_sizes(&self, id: &str) -> Result<(u64, Option<u64>)> {
        let container = self.resolve_container(id)?;
        let index = self.index()?;
        match index.images.get(&container.image_id) {
            Some(image) => {
                let mut size = 0_u64;
                for layer in &image.layers {
                    size = size.saturating_add(crate::image::layer_size(&self.layer(layer))?);
                }
                Ok((
                    crate::container_files::writable_size(self, &container, image)?,
                    Some(size),
                ))
            }
            // Without its image, all of the container's files are its own.
            None => Ok((
                crate::engine_api::tree_size(&self.bundle(&container.key)?.join("rootfs")),
                None,
            )),
        }
    }

    /// The `GET /containers/{id}/json` document, or `None` if there is no
    /// such container.
    pub(crate) fn engine_container(&self, reference: &str) -> Result<Option<Value>> {
        let Ok(container) = self.resolve_container(reference) else {
            return Ok(None);
        };
        let bundle = self.bundle(&container.key)?;
        let state = self.state(&container.key)?;
        let status = state["status"].as_str().context("missing runtime status")?;
        let (_, times) = status_text(&bundle, status, SystemTime::now())?;
        let config: Value = read_json(&bundle.join("config.json"))?;
        let process = &config["process"];
        let args = process_args(&config);
        let (entrypoint, cmd) = split_command(entrypoint(self, &container)?, &args);
        let running = matches!(status, "running" | "paused");
        let bindings = ports::bindings(&bundle)?;
        let health = supervision::health(&bundle)?;
        let mut docker_state = json!({
            "Status": docker_state(status),
            "Running": running,
            "Paused": status == "paused",
            "Restarting": false,
            "OOMKilled": false,
            "Dead": false,
            "Pid": if running { state["pid"].as_i64().unwrap_or(0) } else { 0 },
            "ExitCode": times.exited.map_or(0, |(code, _)| code),
            "Error": "",
            "StartedAt": times.started.map_or_else(|| ZERO_TIME.to_owned(), rfc3339),
            "FinishedAt": times
                .exited
                .map_or_else(|| ZERO_TIME.to_owned(), |(_, at)| rfc3339(at)),
        });
        if !health.is_null() {
            docker_state["Health"] = json!({
                "Status": health["status"],
                "FailingStreak": health["failing_streak"],
                "Log": health["log"],
            });
        }
        let user = format!(
            "{}:{}",
            process["user"]["uid"].as_u64().unwrap_or(0),
            process["user"]["gid"].as_u64().unwrap_or(0)
        );
        Ok(Some(json!({
            "Id": container.id,
            "Created": container.created.clone().unwrap_or_else(|| ZERO_TIME.to_owned()),
            "Path": args.first().cloned().unwrap_or_default(),
            "Args": args.get(1..).unwrap_or_default(),
            "State": docker_state,
            "Image": container.image_id,
            "ResolvConfPath": "",
            "HostnamePath": "",
            "HostsPath": "",
            "LogPath": "",
            "Name": format!("/{}", container.name),
            "RestartCount": supervision::restart_count(&bundle)?,
            "Driver": "bocker",
            "Platform": "linux",
            "MountLabel": "",
            "ProcessLabel": "",
            "AppArmorProfile": "",
            "ExecIDs": null,
            "HostConfig": {
                "NetworkMode": network_mode(&container),
                "RestartPolicy": restart_policy(container.restart_policy.as_deref()),
                "PortBindings": port_map(&bindings),
                "Runtime": "youki",
            },
            "GraphDriver": { "Name": "bocker", "Data": null },
            "Mounts": container.mounts,
            "Config": {
                "Hostname": config["hostname"],
                "Domainname": "",
                "User": user,
                "AttachStdin": false,
                "AttachStdout": false,
                "AttachStderr": false,
                "Tty": process["terminal"].as_bool().unwrap_or(false),
                "OpenStdin": container.interactive,
                "StdinOnce": false,
                "Env": process["env"],
                "Cmd": cmd,
                "Image": container.image,
                "Volumes": null,
                "WorkingDir": process["cwd"],
                "Entrypoint": entrypoint,
                "Labels": container.labels,
                "StopSignal": container.stop_signal,
                "StopTimeout": container.stop_timeout,
            },
            "NetworkSettings": {
                "Networks": networks(&container),
                "Ports": if running { port_map(&bindings) } else { json!({}) },
            },
        })))
    }
}

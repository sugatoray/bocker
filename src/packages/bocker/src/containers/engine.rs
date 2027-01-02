//! Containers in the shapes the Docker Engine API returns: the summaries of
//! `GET /containers/json` and the document of `GET /containers/{id}/json`.

use std::{path::Path, time::SystemTime};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use super::{Container, Store, execution, listing, read_json, supervision};
use crate::containers::ports;
use crate::engine_api::ApiError;
use crate::store::Index;

/// Docker list filters: each key's values are alternatives, and every key
/// must match.
pub(crate) type Filters = std::collections::BTreeMap<String, Vec<String>>;

/// The filter keys `GET /containers/json` takes.
pub(crate) const FILTER_KEYS: [&str; 15] = [
    "id",
    "name",
    "label",
    "status",
    "ancestor",
    "before",
    "since",
    "exited",
    "health",
    "network",
    "volume",
    "publish",
    "expose",
    "is-task",
    "isolation",
];

/// What the filters look at for one container.
struct Facts<'a> {
    container: &'a Container,
    state: &'static str,
    exit_code: Option<i32>,
    health: String,
    bindings: &'a [ports::Binding],
    exposed: Vec<String>,
    layers: Option<&'a [String]>,
}

/// A container that passed the filters, with the state it was in.
pub(crate) struct Listed {
    pub container: Container,
    pub state: &'static str,
    pub status: String,
    pub command: String,
    /// The exit status of its last run, if that has ended.
    pub exit_code: Option<i32>,
    /// Empty without a health check.
    pub health: String,
    /// Published ports, while it runs.
    pub bindings: Vec<ports::Binding>,
}

/// `80`, `80/udp` or `8000-8080/tcp`.
struct PortRange {
    first: u16,
    last: u16,
    protocol: String,
}

impl PortRange {
    fn parse(key: &str, text: &str) -> Result<Self> {
        let invalid = || ApiError::new(400, format!("invalid filter '{key}={text}'"));
        let (ports, protocol) = text.split_once('/').unwrap_or((text, "tcp"));
        let (first, last) = ports.split_once('-').unwrap_or((ports, ports));
        let first: u16 = first.parse().map_err(|_| invalid())?;
        let last: u16 = last.parse().map_err(|_| invalid())?;
        if first > last || !matches!(protocol, "tcp" | "udp" | "sctp") {
            return Err(invalid().into());
        }
        Ok(Self {
            first,
            last,
            protocol: protocol.to_owned(),
        })
    }

    fn contains(&self, port: u16, protocol: &str) -> bool {
        (self.first..=self.last).contains(&port) && self.protocol == protocol
    }
}

/// Filters from `KEY=VALUE` arguments. Docker trims both parts, ignores the
/// key's case and skips empty arguments.
pub(super) fn parse_filters(arguments: &[String]) -> Result<Filters> {
    let mut filters = Filters::new();
    for argument in arguments.iter().filter(|text| !text.is_empty()) {
        let (key, value) = argument
            .split_once('=')
            .with_context(|| format!("invalid filter '{argument}': expected KEY=VALUE"))?;
        let key = key.trim().to_lowercase();
        ensure!(
            FILTER_KEYS.contains(&key.as_str()),
            "invalid filter '{key}'"
        );
        filters
            .entry(key)
            .or_default()
            .push(value.trim().to_owned());
    }
    Ok(filters)
}

struct ContainerFilter<'a> {
    filters: &'a Filters,
    names: Vec<regex::Regex>,
    ancestors: Vec<Vec<String>>,
    ancestor_ids: Vec<String>,
    before: Option<i64>,
    since: Option<i64>,
    exited: Vec<i32>,
    publish: Vec<PortRange>,
    expose: Vec<PortRange>,
}

fn values<'a>(filters: &'a Filters, key: &str) -> &'a [String] {
    filters.get(key).map_or(&[], Vec::as_slice)
}

impl<'a> ContainerFilter<'a> {
    fn parse(store: &Store, filters: &'a Filters, records: &[Container]) -> Result<Self> {
        let invalid =
            |key: &str, value: &str| ApiError::new(400, format!("invalid filter '{key}={value}'"));
        let mut names = Vec::new();
        for value in values(filters, "name") {
            names.push(regex::Regex::new(value).map_err(|_| invalid("name", value))?);
        }
        let index = store.index()?;
        let (mut ancestors, mut ancestor_ids) = (Vec::new(), Vec::new());
        for value in values(filters, "ancestor") {
            // Docker ignores ancestors it can't find.
            if let Ok(Some(resolved)) = index.lookup(value) {
                for image in index.platforms(&resolved) {
                    ancestor_ids.push(image.id.clone());
                    ancestors.push(image.layers.clone());
                }
            }
        }
        let created = |key: &str| -> Result<Option<i64>> {
            let mut cutoff = None;
            for value in values(filters, key) {
                let reference = value.strip_prefix('/').unwrap_or(value);
                let record = records
                    .iter()
                    .find(|r| r.id == reference || r.name == reference)
                    .or_else(|| {
                        let mut found = records.iter().filter(|r| r.id.starts_with(reference));
                        found.next().filter(|_| found.next().is_none())
                    })
                    .ok_or_else(|| ApiError::new(404, format!("No such container: {value}")))?;
                cutoff = Some(unix_created_nanos(record));
            }
            Ok(cutoff)
        };
        let mut exited = Vec::new();
        for value in values(filters, "exited") {
            exited.push(value.parse().map_err(|_| invalid("exited", value))?);
        }
        for value in values(filters, "status") {
            if !matches!(
                value.as_str(),
                "created" | "restarting" | "running" | "removing" | "paused" | "exited" | "dead"
            ) {
                return Err(invalid("status", value).into());
            }
        }
        for value in values(filters, "health") {
            if !matches!(
                value.as_str(),
                "starting" | "healthy" | "unhealthy" | "none"
            ) {
                return Err(invalid("health", value).into());
            }
        }
        let ranges = |key: &str| -> Result<Vec<PortRange>> {
            values(filters, key)
                .iter()
                .map(|value| PortRange::parse(key, value))
                .collect()
        };
        Ok(Self {
            filters,
            names,
            ancestors,
            ancestor_ids,
            before: created("before")?,
            since: created("since")?,
            exited,
            publish: ranges("publish")?,
            expose: ranges("expose")?,
        })
    }

    fn any(&self, key: &str, accepts: impl Fn(&str) -> bool) -> bool {
        self.filters
            .get(key)
            .is_none_or(|values| values.iter().any(|value| accepts(value)))
    }

    fn matches(&self, facts: &Facts<'_>) -> bool {
        let container = facts.container;
        let created = unix_created_nanos(container);
        let name = format!("/{}", container.name);
        self.any("id", |value| container.id.starts_with(value))
            && self.any("status", |value| value == facts.state)
            && self.filters.get("label").is_none_or(|labels| {
                // A container needs all of them, and only one of other keys.
                labels.iter().all(|label| match label.split_once('=') {
                    Some((key, value)) => container.labels.get(key).is_some_and(|v| v == value),
                    None => container.labels.contains_key(label),
                })
            })
            && (self.names.is_empty()
                || self
                    .names
                    .iter()
                    .any(|pattern| pattern.is_match(&container.name) || pattern.is_match(&name)))
            && (!self.filters.contains_key("ancestor")
                || self.ancestor_ids.contains(&container.image_id)
                || self.ancestors.iter().any(|ancestor| {
                    // An image built on the ancestor extends its layers.
                    !ancestor.is_empty()
                        && facts.layers.is_some_and(|layers| {
                            layers.len() > ancestor.len() && layers.starts_with(ancestor)
                        })
                }))
            && self.before.is_none_or(|cutoff| created < cutoff)
            && self.since.is_none_or(|cutoff| created > cutoff)
            && (self.exited.is_empty()
                || facts.state == "exited"
                    && facts
                        .exit_code
                        .is_some_and(|code| self.exited.contains(&code)))
            && self.any("health", |value| value == facts.health)
            && self.any("network", |value| {
                container
                    .networks
                    .iter()
                    .any(|(name, endpoint)| name == value || endpoint.network_id.starts_with(value))
                    || container.network_mode.as_deref() == Some(value)
            })
            && self.any("volume", |value| {
                container.mounts.iter().any(|mount| {
                    mount.name.as_deref() == Some(value)
                        || mount.destination == value
                        || mount.source == value
                })
            })
            && (self.publish.is_empty()
                || self.publish.iter().any(|range| {
                    facts
                        .bindings
                        .iter()
                        .any(|binding| range.contains(binding.target, protocol(binding)))
                }))
            && (self.expose.is_empty()
                || self.expose.iter().any(|range| {
                    facts.exposed.iter().any(|key| {
                        key.split_once('/').is_some_and(|(port, protocol)| {
                            port.parse()
                                .is_ok_and(|port| range.contains(port, protocol))
                        })
                    })
                }))
            && self.any("is-task", |value| matches!(value, "false" | "0"))
            && self.any("isolation", |value| value == "default")
    }
}

/// The container's exposed ports, from its record or, for older records,
/// its image.
fn exposed_ports(index: &Index, container: &Container) -> Vec<String> {
    container.exposed_ports.clone().unwrap_or_else(|| {
        index
            .images
            .get(&container.image_id)
            .and_then(|image| image.config["config"]["ExposedPorts"].as_object())
            .map(|ports| ports.keys().cloned().collect())
            .unwrap_or_default()
    })
}

fn unix_created_nanos(container: &Container) -> i64 {
    container
        .created
        .as_deref()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .and_then(|at| at.timestamp_nanos_opt())
        .unwrap_or(0)
}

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

pub(super) fn network_mode(container: &Container) -> String {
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
                "GwPriority": endpoint.gw_priority,
                "MacAddress": endpoint.mac(),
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

fn process_args(container: &Container, config: &Value) -> Vec<String> {
    config["process"]["args"]
        .as_array()
        .map(|args| {
            super::init::command(container, args)
                .iter()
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
    /// Containers that pass every filter, newest first and at most `limit`:
    /// running and paused ones, or those in any state with `all`, a limit or
    /// a status filter.
    pub(super) fn select_containers(
        &self,
        filters: &Filters,
        all: bool,
        limit: Option<usize>,
    ) -> Result<Vec<Listed>> {
        let now = SystemTime::now();
        let all = all || limit.is_some() || filters.contains_key("status");
        let mut records = self.container_records()?;
        records.sort_by_key(|record| std::cmp::Reverse(unix_created_nanos(record)));
        self.list_records(records, filters, all, limit, now)
    }

    /// What `ps` shows of these containers, in their order.
    pub(crate) fn list_containers(&self, records: Vec<Container>) -> Result<Vec<Listed>> {
        self.list_records(records, &Filters::new(), true, None, SystemTime::now())
    }

    fn list_records(
        &self,
        records: Vec<Container>,
        filters: &Filters,
        all: bool,
        limit: Option<usize>,
        now: SystemTime,
    ) -> Result<Vec<Listed>> {
        let filter = ContainerFilter::parse(self, filters, &records)?;
        let index = self.index()?;
        let mut selected = Vec::new();
        for container in records {
            if limit == Some(selected.len()) {
                break;
            }
            let bundle = self.bundle(&container.key)?;
            match self.listed(container, &filter, &index, all, now) {
                Ok(listed) => selected.extend(listed),
                // It was removed in the meantime, as with `--rm`.
                Err(_) if !bundle.is_dir() => {}
                Err(error) => return Err(error),
            }
        }
        Ok(selected)
    }

    /// What `ps` shows of a container, if it is one to show.
    fn listed(
        &self,
        container: Container,
        filter: &ContainerFilter,
        index: &Index,
        all: bool,
        now: SystemTime,
    ) -> Result<Option<Listed>> {
        let bundle = self.bundle(&container.key)?;
        let state = self.state(&container.key)?;
        let status = state["status"].as_str().context("missing runtime status")?;
        let running = matches!(status, "running" | "paused");
        if !all && !running {
            return Ok(None);
        }
        let (status_text, times) = status_text(&bundle, status, now)?;
        let bindings = if running {
            ports::bindings(&bundle)?
        } else {
            Vec::new()
        };
        let facts = Facts {
            container: &container,
            state: docker_state(status),
            exit_code: times.exited.map(|(code, _)| code),
            health: supervision::health(&bundle)?["status"]
                .as_str()
                .unwrap_or("none")
                .to_owned(),
            bindings: &bindings,
            exposed: exposed_ports(index, &container),
            layers: index
                .images
                .get(&container.image_id)
                .map(|image| image.layers.as_slice()),
        };
        if !filter.matches(&facts) {
            return Ok(None);
        }
        let Facts {
            exit_code, health, ..
        } = facts;
        let config: Value = read_json(&bundle.join("config.json"))?;
        Ok(Some(Listed {
            state: docker_state(status),
            exit_code,
            health: if health == "none" {
                String::new()
            } else {
                health
            },
            status: status_text,
            command: listing::command_line(&process_args(&container, &config)),
            bindings,
            container,
        }))
    }

    /// The `GET /containers/json` summaries of the selected containers.
    pub(crate) fn engine_containers(
        &self,
        filters: &Filters,
        all: bool,
        limit: Option<usize>,
    ) -> Result<Vec<Value>> {
        let summary = |listed: Listed| {
            let container = &listed.container;
            let ports: Vec<Value> = listed
                .bindings
                .iter()
                .map(|binding| {
                    json!({
                        "IP": binding.address.ip().to_string(),
                        "PrivatePort": binding.target,
                        "PublicPort": binding.address.port(),
                        "Type": protocol(binding),
                    })
                })
                .collect();
            json!({
                "Id": container.id,
                "Names": [format!("/{}", container.name)],
                "Image": container.image,
                "ImageID": container.image_id,
                "Command": listed.command,
                "Created": unix_created(container),
                "Ports": ports,
                "Labels": container.labels,
                "State": listed.state,
                "Status": listed.status,
                "HostConfig": { "NetworkMode": network_mode(container) },
                "NetworkSettings": { "Networks": networks(container) },
                "Mounts": container.mounts,
            })
        };
        let selected = self.select_containers(filters, all, limit)?;
        Ok(selected.into_iter().map(summary).collect())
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
                    crate::containers::files::writable_size(self, &container, image)?,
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
        let resources = &config["linux"]["resources"];
        let args = process_args(&container, &config);
        let (entrypoint, cmd) = split_command(entrypoint(self, &container)?, &args);
        let running = matches!(status, "running" | "paused");
        let bindings = ports::bindings(&bundle)?;
        let health = supervision::health(&bundle)?;
        let exposed: Map<String, Value> = exposed_ports(&self.index()?, &container)
            .into_iter()
            .map(|key| (key, json!({})))
            .collect();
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
            let log = health["log"].as_array();
            let log: Vec<Value> = log
                .into_iter()
                .flatten()
                .map(|probe| {
                    json!({
                        "Start": probe["start"],
                        "End": probe["end"],
                        "ExitCode": probe["exit_code"],
                        "Output": probe["output"],
                    })
                })
                .collect();
            docker_state["Health"] = json!({
                "Status": health["status"],
                "FailingStreak": health["failing_streak"],
                "Log": log,
            });
        }
        let requested = container.requested.clone().unwrap_or_default();
        let user = requested.user().map(str::to_owned).unwrap_or_else(|| {
            format!(
                "{}:{}",
                process["user"]["uid"].as_u64().unwrap_or(0),
                process["user"]["gid"].as_u64().unwrap_or(0)
            )
        });
        let dns = &container.dns;
        let mut document = json!({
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
                "AutoRemove": self.removes_on_exit(&container.key)?,
                "PortBindings": ports::requested(&bundle)?,
                "Dns": dns.dns,
                "DnsSearch": dns.dns_search,
                "DnsOptions": dns.dns_options,
                "ExtraHosts": dns.extra_hosts,
                "LogConfig": container.log_config(),
                "Runtime": "youki",
                "Init": container.init.then_some(true),
                "Memory": resources["memory"]["limit"].as_i64().unwrap_or(0),
                "MemoryReservation": resources["memory"]["reservation"].as_i64().unwrap_or(0),
                "MemorySwap": resources["memory"]["swap"].as_i64().unwrap_or(0),
                "CpuShares": resources["cpu"]["shares"].as_i64().unwrap_or(0),
                "CpuPeriod": resources["cpu"]["period"].as_i64().unwrap_or(0),
                "CpuQuota": resources["cpu"]["quota"].as_i64().unwrap_or(0),
                "CpusetCpus": resources["cpu"]["cpus"].as_str().unwrap_or_default(),
                "CpusetMems": resources["cpu"]["mems"].as_str().unwrap_or_default(),
                "PidsLimit": resources["pids"]["limit"].as_i64().filter(|n| *n > 0),
                "ReadonlyRootfs": config["root"]["readonly"].as_bool().unwrap_or(false),
            },
            "GraphDriver": { "Name": "bocker", "Data": null },
            "Mounts": container.mounts,
            "Config": {
                "Hostname": requested.hostname(&config),
                "Domainname": config["domainname"].as_str().unwrap_or_default(),
                "User": user,
                "AttachStdin": requested.is_attached("stdin"),
                "AttachStdout": requested.is_attached("stdout"),
                "AttachStderr": requested.is_attached("stderr"),
                "Tty": process["terminal"].as_bool().unwrap_or(false),
                "OpenStdin": container.interactive,
                "StdinOnce": self.stdin_once(&container.key)?
                    || container.interactive && requested.is_attached("stdin"),
                "Env": requested.env(process),
                "Cmd": cmd,
                "Image": container.image,
                "ExposedPorts": if exposed.is_empty() { Value::Null } else { Value::Object(exposed) },
                "Volumes": requested.volumes(),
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
        });
        requested.host_config(&mut document["HostConfig"], &config);
        if let Some(check) = &container.healthcheck {
            document["Config"]["Healthcheck"] = check.clone();
        }
        Ok(Some(document))
    }
}

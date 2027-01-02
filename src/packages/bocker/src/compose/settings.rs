//! The settings of a service that are also options of `run`: their types, and
//! how they become those options.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};

use super::{
    interpolate::key_text,
    model::{OneOrMany, Service, scalar},
    variables::Variables,
};
use crate::{
    containers::{
        Create, LogOptions, Namespaces, Resources, RuntimeOptions, devices, mounts, namespaces,
        parse_hostname, runtime_options,
    },
    image::config::duration_nanos,
    registry::PullPolicy,
};

const OF_SERVICE: &str = "service:";
const OF_CONTAINER: &str = "container:";

/// Names with values, as a mapping or a list of `NAME=VALUE`.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(try_from = "Value", into = "BTreeMap<String, String>")]
pub struct Pairs(BTreeMap<String, String>);

impl TryFrom<Value> for Pairs {
    type Error = anyhow::Error;

    fn try_from(value: Value) -> Result<Self> {
        let text = |value: &Value| match value {
            Value::Null => Ok(String::new()),
            Value::String(_) | Value::Number(_) | Value::Bool(_) => Ok(key_text(value)),
            _ => Err(anyhow!("a name needs a single value")),
        };
        let pairs: Result<_> = match value {
            Value::Null => Ok(BTreeMap::new()),
            Value::Mapping(entries) => entries
                .iter()
                .map(|(key, value)| Ok((key_text(key), text(value)?)))
                .collect(),
            Value::Sequence(entries) => entries
                .iter()
                .map(|entry| {
                    let entry = text(entry)?;
                    let (key, value) = entry.split_once('=').unwrap_or((&entry, ""));
                    Ok((key.to_owned(), value.to_owned()))
                })
                .collect(),
            _ => bail!("expected a mapping or a list of NAME=VALUE"),
        };
        pairs.map(Self)
    }
}

impl From<Pairs> for BTreeMap<String, String> {
    fn from(pairs: Pairs) -> Self {
        pairs.0
    }
}

impl Pairs {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn assignments(&self) -> Vec<String> {
        let pairs = self.0.iter();
        pairs.map(|(key, value)| format!("{key}={value}")).collect()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Device {
    Short(String),
    Long(DeviceOptions),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceOptions {
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<String>,
}

impl Device {
    /// As `run --device` takes it.
    fn option(&self) -> String {
        match self {
            Self::Short(text) => text.clone(),
            Self::Long(device) => format!(
                "{}:{}:{}",
                device.source,
                device.target.as_ref().unwrap_or(&device.source),
                device.permissions.as_deref().unwrap_or("rwm")
            ),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Ulimit {
    Both(i64),
    Each(SoftAndHard),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SoftAndHard {
    soft: i64,
    hard: i64,
}

/// As `--ulimit` takes them.
pub fn ulimits(limits: &BTreeMap<String, Ulimit>) -> Vec<String> {
    limits
        .iter()
        .map(|(name, limit)| match limit {
            Ulimit::Both(value) => format!("{name}={value}"),
            Ulimit::Each(limit) => format!("{name}={}:{}", limit.soft, limit.hard),
        })
        .collect()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    options: Pairs,
}

/// `deploy`, of which only the number of containers, the limits and the
/// restart policy matter without Swarm.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Deploy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resources: Option<DeployResources>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart_policy: Option<DeployRestart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    endpoint_mode: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    labels: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rollback_config: Option<Value>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DeployResources {
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<DeployLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reservations: Option<DeployReservations>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DeployLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpus: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pids: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DeployReservations {
    /// Docker ignores it, too.
    #[serde(skip_serializing_if = "Option::is_none")]
    cpus: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<Value>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct DeployRestart {
    #[serde(skip_serializing_if = "Option::is_none")]
    condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_attempts: Option<u32>,
    /// Docker ignores these two without Swarm.
    #[serde(skip_serializing_if = "Option::is_none")]
    delay: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<Value>,
}

impl Deploy {
    /// Warns about the settings that have no effect.
    fn check(&self, service: &str) {
        for (key, value) in [
            ("endpoint_mode", &self.endpoint_mode),
            ("labels", &self.labels),
            ("mode", &self.mode),
            ("placement", &self.placement),
            ("rollback_config", &self.rollback_config),
            ("update_config", &self.update_config),
        ] {
            if value.is_some() {
                eprintln!(
                    "bocker: warning: service {service:?}: deploy.{key} only applies to Swarm"
                );
            }
        }
    }

    /// The restart policy, as `restart` has it.
    fn restart(&self) -> Option<String> {
        let policy = self.restart_policy.as_ref()?;
        let name = match policy.condition.as_deref()? {
            "any" => "always",
            "none" => "no",
            other => other,
        };
        Some(match policy.max_attempts {
            Some(count) => format!("{name}:{count}"),
            None => name.to_owned(),
        })
    }
}

/// The value of a setting that `deploy.resources` has as well.
fn one_of(
    own: Option<String>,
    deployed: Option<String>,
    [own_key, deployed_key]: [&str; 2],
    amount: fn(&str) -> Option<f64>,
) -> Result<Option<String>> {
    if let (Some(own), Some(deployed)) = (&own, &deployed) {
        ensure!(
            amount(own) == amount(deployed),
            "can't set distinct values on '{own_key}' and 'deploy.resources.{deployed_key}'"
        );
    }
    Ok(own.or(deployed))
}

fn number(text: &str) -> Option<f64> {
    text.parse().ok()
}

fn bytes(text: &str) -> Option<f64> {
    runtime_options::size(text).ok().map(|size| size as f64)
}

/// A mode of the file, which like a Go number is octal only with a zero in
/// front. `name` is what messages call it.
pub fn mode(value: &Value, name: &str) -> Result<u32> {
    let text = key_text(value);
    let octal = text
        .strip_prefix("0o")
        .or_else(|| text.strip_prefix('0').filter(|rest| !rest.is_empty()));
    match octal {
        Some(digits) => u32::from_str_radix(digits, 8),
        None => text.parse(),
    }
    .ok()
    .with_context(|| format!("invalid {name} {text:?}"))
}

/// Seconds, without the fraction, as in Docker.
fn seconds(text: &str) -> Result<i64> {
    let nanos = duration_nanos(text)
        .ok()
        .with_context(|| format!("invalid stop_grace_period {text:?}: use 90s or 1m30s"))?;
    Ok((nanos / 1_000_000_000) as i64)
}

/// The service in `service:NAME`.
fn service_of(mode: &Option<String>) -> Option<&str> {
    mode.as_deref()?.strip_prefix(OF_SERVICE)
}

impl Service {
    /// Puts what the service says in other places where the rest of Compose
    /// looks for it.
    pub fn settle(&mut self, name: &str, variables: &Variables, directory: &Path) -> Result<()> {
        let mut labels = BTreeMap::new();
        for file in OneOrMany::values(&self.label_file) {
            labels.extend(variables.read(&directory.join(file), &|_| None)?);
        }
        labels.append(&mut self.labels.0);
        self.labels.0 = labels;
        for port in &mut self.expose {
            *port = Value::String(key_text(port));
        }
        if let Some(deploy) = &self.deploy {
            deploy.check(name);
            if let Some(policy) = deploy.restart() {
                if let Some(own) = self.restart.as_ref().filter(|own| **own != policy) {
                    eprintln!(
                        "bocker: warning: service {name:?}: deploy.restart_policy ({policy}) \
                         takes precedence over restart ({own})"
                    );
                }
                self.restart = Some(policy);
            }
        }
        // It uses what these have, so they start first.
        for need in self.shares_with() {
            self.depends_on.add(&need);
        }
        Ok(())
    }

    /// The services whose volumes or namespaces it uses.
    pub fn shares_with(&self) -> Vec<String> {
        let volumes_from = self.volumes_from.iter();
        volumes_from
            .filter(|from| !from.starts_with(OF_CONTAINER))
            .map(|from| from.split(':').next().unwrap_or(from))
            .chain([&self.pid, &self.ipc].into_iter().filter_map(service_of))
            .map(str::to_owned)
            .collect()
    }

    pub fn runtime_options(&self) -> Result<RuntimeOptions> {
        let resources = self.deploy.as_ref().and_then(|d| d.resources.as_ref());
        let limits = resources.and_then(|resources| resources.limits.as_ref());
        let reserved = resources.and_then(|resources| resources.reservations.as_ref());
        let pids = one_of(
            self.pids_limit.map(|count| count.to_string()),
            limits.and_then(|limits| Some(limits.pids?.to_string())),
            ["pids_limit", "limits.pids"],
            number,
        )?;
        let sysctls = self.sysctls.assignments();
        Ok(RuntimeOptions {
            resources: Resources {
                memory: one_of(
                    scalar(&self.mem_limit, "mem_limit")?,
                    limits.map_or(Ok(None), |l| scalar(&l.memory, "deploy"))?,
                    ["mem_limit", "limits.memory"],
                    bytes,
                )?,
                memory_reservation: one_of(
                    scalar(&self.mem_reservation, "mem_reservation")?,
                    reserved.map_or(Ok(None), |r| scalar(&r.memory, "deploy"))?,
                    ["mem_reservation", "reservations.memory"],
                    bytes,
                )?,
                memory_swap: scalar(&self.memswap_limit, "memswap_limit")?,
                cpus: one_of(
                    scalar(&self.cpus, "cpus")?,
                    limits.map_or(Ok(None), |l| scalar(&l.cpus, "deploy"))?,
                    ["cpus", "limits.cpus"],
                    number,
                )?,
                cpu_shares: self.cpu_shares,
                cpu_period: self.cpu_period,
                cpu_quota: self.cpu_quota,
                cpuset_cpus: self.cpuset.clone(),
                cpuset_mems: None,
                pids_limit: pids.map(|count| count.parse()).transpose()?,
            },
            ulimits: ulimits(&self.ulimits),
            shm_size: scalar(&self.shm_size, "shm_size")?,
            cap_add: self.cap_add.clone(),
            cap_drop: self.cap_drop.clone(),
            privileged: self.privileged,
            security_opt: self.security_opt.clone(),
            sysctls: sysctls
                .iter()
                .map(|text| runtime_options::sysctl(text))
                .collect::<Result<_>>()?,
            umask: self
                .umask
                .as_ref()
                .map(|value| mode(value, "umask"))
                .transpose()?,
            oom_score_adj: self.oom_score_adj,
            read_only: self.read_only,
            build_step: false,
        })
    }

    /// A mode that can name another service, as `run` takes it.
    fn shared_mode(
        &self,
        mode: &Option<String>,
        container: &dyn Fn(&str) -> Result<String>,
        parse: fn(&str) -> Result<String>,
    ) -> Result<Option<String>> {
        let Some(mode) = mode else { return Ok(None) };
        let mode = match mode.strip_prefix(OF_SERVICE) {
            Some(service) => format!("{OF_CONTAINER}{}", container(service)?),
            None => mode.clone(),
        };
        parse(&mode).map(Some)
    }

    /// The options that don't depend on the store or the folder of the
    /// project. `container` names the container of a service that this one
    /// shares something with.
    pub fn options(&self, container: &dyn Fn(&str) -> Result<String>) -> Result<Create> {
        let hostname = |name: &Option<String>| name.as_deref().map(parse_hostname).transpose();
        let volumes_from = |from: &String| {
            let from = match from.strip_prefix(OF_CONTAINER) {
                Some(container) => container.to_owned(),
                None => {
                    let (service, mode) = from.split_once(':').unwrap_or((from, ""));
                    format!("{}:{mode}", container(service)?)
                }
            };
            mounts::parse_volumes_from(from.trim_end_matches(':'))
        };
        let mode = |mode: &Option<String>, parse: fn(&str) -> Result<String>| {
            mode.as_deref().map(parse).transpose()
        };
        Ok(Create {
            hostname: hostname(&self.hostname)?,
            domainname: hostname(&self.domainname)?,
            annotations: self.annotations.assignments(),
            tty: self.tty,
            interactive: self.stdin_open,
            stop_signal: self.stop_signal.clone(),
            stop_timeout: self.stop_grace_period.as_deref().map(seconds).transpose()?,
            labels: self.labels.assignments(),
            network: match self.network_mode.as_deref() {
                Some("host") => "host".into(),
                _ => "none".into(),
            },
            expose: self.expose.iter().map(key_text).collect(),
            tmpfs: OneOrMany::values(&self.tmpfs),
            volumes_from: self
                .volumes_from
                .iter()
                .map(volumes_from)
                .collect::<Result<_>>()?,
            devices: self
                .devices
                .iter()
                .map(|device| devices::parse(&device.option()))
                .collect::<Result<_>>()?,
            mac_address: self.mac_address.as_deref().map(str::parse).transpose()?,
            platform: self.platform.clone(),
            restart: self.restart.clone(),
            health: self.health_options(),
            runtime: self.runtime_options()?,
            namespaces: Namespaces {
                ipc: self.shared_mode(&self.ipc, container, namespaces::ipc)?,
                pid: self.shared_mode(&self.pid, container, namespaces::pid)?,
                uts: mode(&self.uts, namespaces::uts)?,
                cgroupns: mode(&self.cgroup, namespaces::cgroupns)?,
                userns: mode(&self.userns_mode, namespaces::userns)?,
                cgroup_parent: self.cgroup_parent.clone(),
            },
            logging: self
                .logging
                .as_ref()
                .map(|logging| LogOptions {
                    log_driver: logging.driver.clone(),
                    log_opts: logging.options.assignments(),
                })
                .unwrap_or_default(),
            user: self.user.clone(),
            init: self.init == Some(true),
            ..Default::default()
        })
    }

    /// Whether `up` builds the image each time.
    pub fn always_builds(&self) -> bool {
        self.build.is_some() && self.pull_policy.as_deref() == Some("build")
    }

    pub fn pull_policy(&self) -> Result<PullPolicy> {
        Ok(match self.pull_policy.as_deref() {
            None | Some("missing" | "if_not_present" | "build") => PullPolicy::Missing,
            Some("always") => PullPolicy::Always,
            Some("never") => PullPolicy::Never,
            Some(policy) => bail!(
                "pull_policy {policy:?} is not supported: use always, missing, never or build"
            ),
        })
    }
}

/// Keeps the options of a log driver from going to another one: what
/// `logging` of a later file changes in an earlier one.
pub fn merge_logging(base: &mut Mapping, over: &Mapping) {
    if let (Some(old), Some(new)) = (base.get("driver"), over.get("driver"))
        && old != new
    {
        base.shift_remove("options");
    }
}

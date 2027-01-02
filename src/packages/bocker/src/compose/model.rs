//! The file model: what a Compose file can say, and the types of its values.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::{
    build::BuildSpec,
    dependencies::Dependencies,
    develop::Develop,
    interpolate::key_text,
    resources::{Content, Grant, Mount, ProjectNetwork, ProjectVolume},
    settings::{Deploy, Device, Logging, Pairs, Ulimit},
    variables::Variables,
};
use crate::containers::{HealthOptions, ports::PortSpec};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: Option<String>,
    pub version: Option<String>,
    pub services: BTreeMap<String, Service>,
    /// Services whose profiles are off.
    #[serde(skip)]
    pub inactive: BTreeMap<String, Service>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub volumes: BTreeMap<String, Option<ProjectVolume>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub networks: BTreeMap<String, Option<ProjectNetwork>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, Content>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub configs: BTreeMap<String, Content>,
}

impl Project {
    /// The name of the first container of a service.
    pub fn container(&self, service: &str) -> Result<String> {
        let found = self.services.get(service);
        let config = found
            .or_else(|| self.inactive.get(service))
            .with_context(|| format!("no such service: {service}"))?;
        Ok(config.name(self.name.as_deref().unwrap_or_default(), service, 1))
    }
}

/// A service's networks, in list or map form.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum ServiceNetworks {
    List(Vec<String>),
    Map(BTreeMap<String, Option<ServiceNetwork>>),
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceNetwork {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv4_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac_address: Option<String>,
    /// Networks with a higher one come first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gw_priority: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Service {
    pub image: Option<String>,
    pub build: Option<BuildSpec>,
    pub command: Option<Arguments>,
    pub entrypoint: Option<Arguments>,
    pub working_dir: Option<String>,
    pub environment: Environment,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_file: Option<EnvFiles>,
    pub ports: Vec<Port>,
    pub volumes: Vec<Mount>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<Grant>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub configs: Vec<Grant>,
    pub depends_on: Dependencies,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    pub container_name: Option<String>,
    pub network_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub networks: Option<ServiceNetworks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub healthcheck: Option<Healthcheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_limit: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cap_add: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cap_drop: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub privileged: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub security_opt: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_add: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dns: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dns_search: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dns_opt: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_hosts: Option<ExtraHosts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domainname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_signal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_grace_period: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    pub labels: Pairs,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_file: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    pub annotations: Pairs,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tty: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stdin_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expose: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmpfs: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub volumes_from: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Device>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_reservation: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memswap_limit: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shm_size: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_shares: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_period: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_quota: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpuset: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ulimits: BTreeMap<String, Ulimit>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    pub sysctls: Pairs,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub umask: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oom_score_adj: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cgroup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cgroup_parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userns_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logging: Option<Logging>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy: Option<Deploy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub develop: Option<Develop>,
}

/// A Compose value written as one string or a list of them.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn values(value: &Option<Self>) -> Vec<String> {
        match value {
            None => Vec::new(),
            Some(Self::One(text)) => vec![text.clone()],
            Some(Self::Many(list)) => list.clone(),
        }
    }
}

/// `extra_hosts` as `HOST:IP` entries or a `HOST: IP` mapping.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum ExtraHosts {
    List(Vec<String>),
    Map(serde_yaml_ng::Mapping),
}

impl ExtraHosts {
    pub fn entries(value: &Option<Self>) -> Result<Vec<String>> {
        match value {
            None => Ok(Vec::new()),
            Some(Self::List(list)) => Ok(list.clone()),
            Some(Self::Map(map)) => map
                .iter()
                .map(|(host, ip)| {
                    let host = scalar(&Some(host.clone()), "extra_hosts")?.unwrap_or_default();
                    let ip = scalar(&Some(ip.clone()), "extra_hosts")?.unwrap_or_default();
                    Ok(format!("{host}={ip}"))
                })
                .collect(),
        }
    }
}

pub fn scalar(value: &Option<Value>, key: &str) -> Result<Option<String>> {
    value
        .as_ref()
        .map(|value| match value {
            Value::String(text) => Ok(text.clone()),
            Value::Number(number) => Ok(number.to_string()),
            _ => bail!("invalid Compose {key} value"),
        })
        .transpose()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Healthcheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<Arguments>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_period: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_interval: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disable: bool,
}

impl Healthcheck {
    pub fn options(&self) -> HealthOptions {
        let test = match &self.test {
            Some(Arguments::String(script)) => Some(vec!["CMD-SHELL".into(), script.clone()]),
            Some(Arguments::Words(words)) => Some(words.clone()),
            None => None,
        };
        if self.disable || test.as_deref() == Some(&["NONE".to_owned()][..]) {
            return HealthOptions {
                no_healthcheck: true,
                ..Default::default()
            };
        }
        HealthOptions {
            test,
            health_interval: self.interval.clone(),
            health_timeout: self.timeout.clone(),
            health_retries: self.retries,
            health_start_period: self.start_period.clone(),
            health_start_interval: self.start_interval.clone(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Arguments {
    Words(Vec<String>),
    String(String),
}

impl Arguments {
    pub fn argv(&self) -> Result<Vec<String>> {
        match self {
            Self::Words(args) => Ok(args.clone()),
            Self::String(text) => Ok(shell_words::split(text)?),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Environment {
    Mapping(BTreeMap<String, Value>),
    List(Vec<String>),
}

impl Default for Environment {
    fn default() -> Self {
        Self::Mapping(BTreeMap::new())
    }
}

impl Environment {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Mapping(entries) => entries.is_empty(),
            Self::List(entries) => entries.is_empty(),
        }
    }

    /// The variables by name. One without a value takes it from the project's
    /// variables, and stays none if it is unset there too.
    pub fn entries(&self, variables: &Variables) -> Result<BTreeMap<String, Option<String>>> {
        match self {
            Self::List(entries) => Ok(entries
                .iter()
                .map(|entry| match entry.split_once('=') {
                    Some((key, value)) => (key.to_owned(), Some(value.to_owned())),
                    None => (entry.clone(), variables.get(entry)),
                })
                .collect()),
            Self::Mapping(entries) => entries
                .iter()
                .map(|(key, value)| {
                    let value = match value {
                        Value::Null => variables.get(key),
                        Value::String(value) => Some(value.clone()),
                        Value::Bool(value) => Some(value.to_string()),
                        Value::Number(value) => Some(value.to_string()),
                        _ => bail!("invalid Compose environment value for {key}"),
                    };
                    Ok((key.clone(), value))
                })
                .collect(),
        }
    }

    /// `-e` options. A variable that stayed unset is a name alone, which
    /// removes the image's value.
    pub fn vars(&self) -> Result<Vec<String>> {
        Ok(self
            .entries(&Variables::default())?
            .into_iter()
            .map(|(key, value)| match value {
                Some(value) => format!("{key}={value}"),
                None => key,
            })
            .collect())
    }
}

/// `env_file`: one path, or a list of paths and `{path, required}` entries.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum EnvFiles {
    One(PathBuf),
    Many(Vec<EnvFile>),
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum EnvFile {
    Path(PathBuf),
    Options(EnvFileOptions),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnvFileOptions {
    pub path: PathBuf,
    #[serde(default = "yes")]
    pub required: bool,
}

pub fn yes() -> bool {
    true
}

impl EnvFiles {
    /// The files and whether each must exist.
    pub fn paths(&self) -> Vec<(&Path, bool)> {
        match self {
            Self::One(path) => vec![(path, true)],
            Self::Many(files) => files
                .iter()
                .map(|file| match file {
                    EnvFile::Path(path) => (path.as_path(), true),
                    EnvFile::Options(options) => (options.path.as_path(), options.required),
                })
                .collect(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Port {
    Short(String),
    Number(u16),
    Long(Box<LongPort>),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LongPort {
    target: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    published: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    /// What these say has no effect without Swarm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_protocol: Option<String>,
}

impl LongPort {
    /// As `run -p` takes it.
    fn option(&self) -> String {
        let published = self.published.as_ref().map(key_text).unwrap_or_default();
        let host = match self.host_ip.as_deref().unwrap_or_default() {
            "" if published.is_empty() => String::new(),
            "" => format!("{published}:"),
            ip if ip.contains(':') => format!("[{ip}]:{published}:"),
            ip => format!("{ip}:{published}:"),
        };
        let protocol = self.protocol.as_deref().filter(|name| !name.is_empty());
        let protocol = protocol.unwrap_or("tcp");
        format!("{host}{}/{protocol}", key_text(&self.target))
    }
}

impl Port {
    pub fn publish(&self) -> Result<PortSpec> {
        let text = match self {
            Self::Short(text) => text.clone(),
            Self::Number(port) => port.to_string(),
            Self::Long(port) => port.option(),
        };
        text.parse()
    }
}

fn visit<'a>(
    project: &'a Project,
    name: &'a str,
    visiting: &mut BTreeSet<&'a str>,
    visited: &mut BTreeSet<&'a str>,
    order: &mut Vec<&'a str>,
) -> Result<()> {
    if visited.contains(name) {
        return Ok(());
    }
    ensure!(visiting.insert(name), "Compose dependency cycle at {name}");
    let service = project
        .services
        .get(name)
        .with_context(|| format!("unknown service {name}"))?;
    for need in service.depends_on.needs() {
        if !project.services.contains_key(need.service) {
            ensure!(
                !need.required && project.inactive.contains_key(need.service),
                "service {name:?} depends on undefined service {:?}: invalid compose project",
                need.service
            );
            continue;
        }
        visit(project, need.service, visiting, visited, order)?;
    }
    visiting.remove(name);
    visited.insert(name);
    order.push(name);
    Ok(())
}

pub fn order<'a>(project: &'a Project, selected: &'a [String]) -> Result<Vec<&'a str>> {
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    let roots: Vec<_> = if selected.is_empty() {
        project.services.keys().collect()
    } else {
        selected.iter().collect()
    };
    for name in roots {
        visit(project, name, &mut visiting, &mut visited, &mut order)?;
    }
    Ok(order)
}

/// The project's services in dependency order. One that could never start
/// must not keep the others from being stopped.
pub fn all_services(project: &Project) -> Vec<&str> {
    order(project, &[]).unwrap_or_else(|_| project.services.keys().map(String::as_str).collect())
}

pub fn volume_mapping(mount: &str) -> Result<(&str, &str)> {
    mount
        .split_once(':')
        .context("Compose volume must specify a source and a destination")
}

pub fn bind_source(source: &str) -> bool {
    source.starts_with(['.', '/']) || source == "~" || source.starts_with("~/")
}

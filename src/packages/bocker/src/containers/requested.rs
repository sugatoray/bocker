//! The options a container was created with, in the words the caller used.
//! The runtime spec holds only what they came to, so `inspect` needs these
//! for Docker's `HostConfig` and `Config`.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Create, Namespaces, Resources, Workspace, devices::Device, log_driver::LogConfig};

const NANOS_PER_CPU: f64 = 1e9;

/// Stored in `container.json`. Records from before it existed lack it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Requested {
    /// `--user`, or else the image's `USER`; none if it wasn't recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    group_add: Vec<String>,
    cap_add: Vec<String>,
    cap_drop: Vec<String>,
    security_opt: Vec<String>,
    privileged: bool,
    publish_all: bool,
    /// `SOURCE:TARGET[:MODE]` for each `-v` with a source.
    binds: Vec<String>,
    /// `--tmpfs` options by path.
    tmpfs: BTreeMap<String, String>,
    /// The image's volumes and those of `-v TARGET`.
    volumes: Vec<String>,
    /// `--cpus`, which the spec stores as a quota.
    #[serde(skip_serializing_if = "Option::is_none")]
    nano_cpus: Option<i64>,
    /// Variables in the spec that are not the caller's or the image's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) added_env: Vec<String>,
    /// The host name that the spec has no place for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hostname: Option<String>,
    pub(super) namespaces: Namespaces,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    sysctls: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    volumes_from: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume_driver: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    devices: Vec<Device>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<LogConfig>,
    /// The streams that the first client is connected to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attached: Vec<String>,
}

fn capability(name: &str) -> String {
    let name = name.to_ascii_uppercase();
    if name == "ALL" || name.starts_with("CAP_") {
        name
    } else {
        format!("CAP_{name}")
    }
}

fn nano_cpus(resources: &Resources) -> Option<i64> {
    let cpus: f64 = resources.cpus.as_deref()?.parse().ok()?;
    Some((cpus * NANOS_PER_CPU).round() as i64)
}

/// A `-v` value with a relative host path made absolute, as the Docker CLI
/// sends it, or none for an anonymous volume.
fn bind(text: &str) -> Result<Option<String>> {
    let Some((source, rest)) = text.split_once(':') else {
        return Ok(None);
    };
    // `/path:ro` is an anonymous volume with a mode.
    if !rest.starts_with('/') {
        return Ok(None);
    }
    Ok(Some(if source.starts_with('.') || source.contains('/') {
        format!("{}:{rest}", std::path::absolute(source)?.display())
    } else {
        text.to_owned()
    }))
}

fn list(values: &[String]) -> Value {
    if values.is_empty() {
        Value::Null
    } else {
        json!(values)
    }
}

impl super::Container {
    pub(crate) fn log_config(&self) -> LogConfig {
        let requested = self.requested.as_ref();
        requested
            .and_then(|requested| requested.log.clone())
            .unwrap_or_default()
    }
}

impl Requested {
    pub(super) fn new(
        options: &Create,
        image: &Value,
        workspace: Option<&Workspace>,
    ) -> Result<Self> {
        let runtime = &options.runtime;
        let mut binds = Vec::new();
        let mut volumes: Vec<String> = image["Volumes"]
            .as_object()
            .map(|volumes| volumes.keys().cloned().collect())
            .unwrap_or_default();
        for text in &options.mounts {
            match bind(text)? {
                Some(bind) => binds.push(bind),
                None => volumes.push(text.split(':').next().unwrap_or(text).to_owned()),
            }
        }
        if let Some(workspace) = workspace {
            binds.push(format!(
                "{}:{}:{}",
                std::env::current_dir()?.display(),
                options.workdir.as_deref().unwrap_or("/workspace"),
                if workspace.read_only { "ro" } else { "rw" }
            ));
        }
        Ok(Self {
            user: Some(
                options
                    .user
                    .clone()
                    .unwrap_or_else(|| image["User"].as_str().unwrap_or_default().to_owned()),
            ),
            group_add: options.group_add.clone(),
            cap_add: runtime.cap_add.iter().map(|c| capability(c)).collect(),
            cap_drop: runtime.cap_drop.iter().map(|c| capability(c)).collect(),
            security_opt: runtime.security_opt.clone(),
            privileged: runtime.privileged,
            publish_all: options.publish_all,
            binds,
            tmpfs: options
                .tmpfs
                .iter()
                .map(|text| {
                    let (path, options) = text.split_once(':').unwrap_or((text, ""));
                    (path.to_owned(), options.to_owned())
                })
                .collect(),
            volumes,
            nano_cpus: nano_cpus(&runtime.resources),
            added_env: Vec::new(),
            hostname: None,
            namespaces: Namespaces::default(),
            sysctls: runtime.sysctls.iter().cloned().collect(),
            volumes_from: options.volumes_from.clone(),
            volume_driver: options.volume_driver.clone(),
            devices: options.devices.clone(),
            log: Some(options.logging.config()?),
            attached: options.attach.clone(),
        })
    }

    /// Applies what `update` changes here. True if anything did.
    pub(super) fn update(&mut self, resources: &Resources) -> bool {
        let before = self.nano_cpus;
        if resources.cpus.is_some() {
            self.nano_cpus = nano_cpus(resources);
        } else if resources.cpu_quota.is_some() || resources.cpu_period.is_some() {
            self.nano_cpus = None;
        }
        before != self.nano_cpus
    }

    /// Adds Docker's `HostConfig` fields for these options and for what the
    /// spec keeps as given.
    pub(super) fn host_config(&self, host: &mut Value, spec: &Value) {
        host["GroupAdd"] = list(&self.group_add);
        host["CapAdd"] = list(&self.cap_add);
        host["CapDrop"] = list(&self.cap_drop);
        host["SecurityOpt"] = list(&self.security_opt);
        host["Privileged"] = json!(self.privileged);
        host["PublishAllPorts"] = json!(self.publish_all);
        host["Binds"] = list(&self.binds);
        if !self.tmpfs.is_empty() {
            host["Tmpfs"] = json!(self.tmpfs);
        }
        host["NanoCpus"] = json!(self.nano_cpus.unwrap_or(0));
        if self.nano_cpus.is_some() {
            host["CpuQuota"] = json!(0);
            host["CpuPeriod"] = json!(0);
        }
        if !spec["annotations"].is_null() {
            host["Annotations"] = spec["annotations"].clone();
        }
        self.namespaces.host_config(host);
        if !self.sysctls.is_empty() {
            host["Sysctls"] = json!(self.sysctls);
        }
        host["VolumesFrom"] = list(&self.volumes_from);
        host["VolumeDriver"] = json!(self.volume_driver.as_deref().unwrap_or_default());
        host["Devices"] = json!(self.devices);
        host["OomScoreAdj"] = json!(spec["process"]["oomScoreAdj"].as_i64().unwrap_or(0));
        let umask = &spec["process"]["user"]["umask"];
        if !umask.is_null() {
            host["Umask"] = umask.clone();
        }
        host["ShmSize"] = json!(shm_size(spec));
        host["Ulimits"] = ulimits(spec);
    }

    /// The variables of the spec's process without those that were added.
    pub(super) fn env(&self, process: &Value) -> Value {
        let mut env = process["env"].clone();
        if let Some(env) = env.as_array_mut() {
            env.retain(|variable| !self.added_env.iter().any(|added| variable == added));
        }
        env
    }

    /// The container's host name, also if it uses that of the host.
    pub(crate) fn hostname(&self, spec: &Value) -> String {
        self.hostname
            .as_deref()
            .or(spec["hostname"].as_str())
            .unwrap_or_default()
            .to_owned()
    }

    pub(super) fn is_attached(&self, stream: &str) -> bool {
        self.attached.iter().any(|attached| attached == stream)
    }

    pub(super) fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// Docker's `Config.Volumes`.
    pub(super) fn volumes(&self) -> Value {
        if self.volumes.is_empty() {
            return Value::Null;
        }
        let volumes: Map<String, Value> = self
            .volumes
            .iter()
            .map(|path| (path.clone(), json!({})))
            .collect();
        Value::Object(volumes)
    }
}

fn shm_size(spec: &Value) -> i64 {
    let mounts = spec["mounts"].as_array().map_or(&[][..], Vec::as_slice);
    mounts
        .iter()
        .find(|mount| mount["destination"] == "/dev/shm")
        .and_then(|mount| mount["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|option| option.as_str()?.strip_prefix("size="))
        .find_map(|size| super::runtime_options::size(size).ok())
        .unwrap_or(0)
}

fn ulimits(spec: &Value) -> Value {
    let limits = spec["process"]["rlimits"].as_array();
    let limits: Vec<Value> = limits
        .into_iter()
        .flatten()
        .map(|limit| {
            let name = limit["type"].as_str().unwrap_or_default();
            json!({
                "Name": name.trim_start_matches("RLIMIT_").to_ascii_lowercase(),
                "Hard": limit["hard"],
                "Soft": limit["soft"],
            })
        })
        .collect();
    if limits.is_empty() {
        Value::Null
    } else {
        json!(limits)
    }
}

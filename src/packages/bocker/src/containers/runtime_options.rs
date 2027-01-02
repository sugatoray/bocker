//! Resource limits and security options, applied to the OCI runtime spec.

use std::{collections::BTreeSet, fs, path::Path};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

const MIN_MEMORY: i64 = 6 * 1024 * 1024;
const CPU_PERIOD: i64 = 100_000;

const CAPABILITIES: [&str; 41] = [
    "CHOWN",
    "DAC_OVERRIDE",
    "DAC_READ_SEARCH",
    "FOWNER",
    "FSETID",
    "KILL",
    "SETGID",
    "SETUID",
    "SETPCAP",
    "LINUX_IMMUTABLE",
    "NET_BIND_SERVICE",
    "NET_BROADCAST",
    "NET_ADMIN",
    "NET_RAW",
    "IPC_LOCK",
    "IPC_OWNER",
    "SYS_MODULE",
    "SYS_RAWIO",
    "SYS_CHROOT",
    "SYS_PTRACE",
    "SYS_PACCT",
    "SYS_ADMIN",
    "SYS_BOOT",
    "SYS_NICE",
    "SYS_RESOURCE",
    "SYS_TIME",
    "SYS_TTY_CONFIG",
    "MKNOD",
    "LEASE",
    "AUDIT_WRITE",
    "AUDIT_CONTROL",
    "SETFCAP",
    "MAC_OVERRIDE",
    "MAC_ADMIN",
    "SYSLOG",
    "WAKE_ALARM",
    "BLOCK_SUSPEND",
    "AUDIT_READ",
    "PERFMON",
    "BPF",
    "CHECKPOINT_RESTORE",
];

/// What a container gets without `--cap-add`: enough for servers that listen
/// on ports below 1024 and for images that start as root, take over their
/// folders and switch to another user. Docker's other defaults stay out.
const DEFAULT_CAPABILITIES: [&str; 7] = [
    "CHOWN",
    "DAC_OVERRIDE",
    "FOWNER",
    "KILL",
    "NET_BIND_SERVICE",
    "SETGID",
    "SETUID",
];

/// A `RUN` step gets no other users, so it needs none of the capabilities
/// for them.
const BUILD_CAPABILITIES: [&str; 1] = ["NET_BIND_SERVICE"];

/// The first port that needs no capability, a setting of each network
/// namespace. Kernels before 4.11 have no such setting.
const LOW_PORT_SETTING: &str = "net.ipv4.ip_unprivileged_port_start";

const ULIMITS: [&str; 15] = [
    "core",
    "cpu",
    "data",
    "fsize",
    "locks",
    "memlock",
    "msgqueue",
    "nice",
    "nofile",
    "nproc",
    "rss",
    "rtprio",
    "rttime",
    "sigpending",
    "stack",
];

/// Cgroup limits that `create`, `run` and `update` share.
#[derive(clap::Args, Clone, Default)]
pub struct Resources {
    /// Memory limit (for example 512m or 2g)
    #[arg(short = 'm', long, value_name = "BYTES")]
    pub memory: Option<String>,
    /// Soft memory limit
    #[arg(long, value_name = "BYTES")]
    pub memory_reservation: Option<String>,
    /// Memory plus swap limit, or -1 for unlimited swap
    #[arg(long, value_name = "BYTES", allow_hyphen_values = true)]
    pub memory_swap: Option<String>,
    /// Number of CPUs (for example 1.5)
    #[arg(long, value_name = "NUMBER")]
    pub cpus: Option<String>,
    /// Relative CPU weight
    #[arg(short = 'c', long, value_name = "SHARES")]
    pub cpu_shares: Option<u64>,
    /// CPU CFS period in microseconds
    #[arg(long, value_name = "MICROSECONDS")]
    pub cpu_period: Option<u64>,
    /// CPU CFS quota in microseconds
    #[arg(long, value_name = "MICROSECONDS", allow_negative_numbers = true)]
    pub cpu_quota: Option<i64>,
    /// CPUs the container may use (for example 0-2 or 0,3)
    #[arg(long, value_name = "LIST")]
    pub cpuset_cpus: Option<String>,
    /// Memory nodes the container may use
    #[arg(long, value_name = "LIST")]
    pub cpuset_mems: Option<String>,
    /// Process limit, or -1 for unlimited
    #[arg(long, value_name = "COUNT", allow_negative_numbers = true)]
    pub pids_limit: Option<i64>,
}

impl Resources {
    pub fn is_empty(&self) -> bool {
        self.memory.is_none()
            && self.memory_reservation.is_none()
            && self.memory_swap.is_none()
            && self.cpus.is_none()
            && self.cpu_shares.is_none()
            && self.cpu_period.is_none()
            && self.cpu_quota.is_none()
            && self.cpuset_cpus.is_none()
            && self.cpuset_mems.is_none()
            && self.pids_limit.is_none()
    }

    /// Merges these options into an OCI `linux.resources` object.
    pub fn apply(&self, resources: &mut Value) -> Result<()> {
        if !resources.is_object() {
            *resources = json!({});
        }
        if let Some(memory) = &self.memory {
            let limit = size(memory)?;
            ensure!(limit >= MIN_MEMORY, "minimum memory limit allowed is 6MB");
            resources["memory"]["limit"] = json!(limit);
        }
        if let Some(reservation) = &self.memory_reservation {
            resources["memory"]["reservation"] = json!(size(reservation)?);
        }
        if let Some(swap) = &self.memory_swap {
            let swap = if swap == "-1" { -1 } else { size(swap)? };
            resources["memory"]["swap"] = json!(swap);
        }
        ensure!(
            self.cpus.is_none() || (self.cpu_period.is_none() && self.cpu_quota.is_none()),
            "conflicting options: nano CPUs and CPU period/quota cannot both be set"
        );
        if let Some(cpus) = &self.cpus {
            let available = std::thread::available_parallelism().map_or(1, |n| n.get());
            let value: f64 = cpus
                .parse()
                .ok()
                .filter(|value: &f64| value.is_finite())
                .with_context(|| format!("invalid number of CPUs {cpus:?}"))?;
            ensure!(
                (0.01..=available as f64).contains(&value),
                "range of CPUs is from 0.01 to {available}.00, as there are only {available} CPUs available"
            );
            resources["cpu"]["quota"] = json!((value * CPU_PERIOD as f64).round() as i64);
            resources["cpu"]["period"] = json!(CPU_PERIOD);
        }
        if let Some(period) = self.cpu_period {
            ensure!(
                (1000..=1_000_000).contains(&period),
                "CPU cfs period can not be less than 1ms (i.e. 1000) or larger than 1 second (i.e. 1000000)"
            );
            resources["cpu"]["period"] = json!(period);
        }
        if let Some(quota) = self.cpu_quota {
            ensure!(
                quota == -1 || quota >= 1000,
                "CPU cfs quota can not be less than 1ms (i.e. 1000)"
            );
            resources["cpu"]["quota"] = json!(quota);
        }
        if let Some(shares) = self.cpu_shares {
            resources["cpu"]["shares"] = json!(shares);
        }
        for (key, value, name) in [
            ("cpus", &self.cpuset_cpus, "cpus"),
            ("mems", &self.cpuset_mems, "mems"),
        ] {
            if let Some(list) = value {
                ensure!(cpuset(list), "invalid value {list} for cpuset {name}");
                resources["cpu"][key] = json!(list);
            }
        }
        match self.pids_limit {
            Some(limit) if limit > 0 => resources["pids"] = json!({"limit": limit}),
            Some(_) => {
                resources.as_object_mut().unwrap().remove("pids");
            }
            None => {}
        }
        validate(resources)?;
        if resources.as_object().is_some_and(serde_json::Map::is_empty) {
            *resources = Value::Null;
        }
        Ok(())
    }
}

fn validate(resources: &Value) -> Result<()> {
    let memory = &resources["memory"];
    let limit = memory["limit"].as_i64();
    if let Some(swap) = memory["swap"].as_i64().filter(|swap| *swap != -1) {
        let limit = limit.context(
            "you should always set the memory limit when using memoryswap limit, see usage",
        )?;
        ensure!(
            swap >= limit,
            "minimum memoryswap limit should be larger than memory limit, see usage"
        );
    }
    if let (Some(limit), Some(reservation)) = (limit, memory["reservation"].as_i64()) {
        ensure!(
            limit >= reservation,
            "minimum memory limit can not be less than memory reservation limit, see usage"
        );
    }
    Ok(())
}

/// Parses Docker's byte sizes: a number with an optional binary unit.
pub(crate) fn size(text: &str) -> Result<i64> {
    let invalid = || format!("invalid size: {text:?}");
    let lower = text.trim().to_ascii_lowercase();
    let end = lower
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(lower.len());
    let (number, unit) = lower.split_at(end);
    let unit = unit.trim_start();
    let unit = unit.strip_suffix('b').unwrap_or(unit);
    let unit = unit.strip_suffix('i').unwrap_or(unit);
    let multiplier: f64 = match unit {
        "" => 1.0,
        "k" => 1024.0,
        "m" => 1024.0_f64.powi(2),
        "g" => 1024.0_f64.powi(3),
        "t" => 1024.0_f64.powi(4),
        "p" => 1024.0_f64.powi(5),
        _ => bail!(invalid()),
    };
    let number: f64 = number.parse().with_context(invalid)?;
    let bytes = number * multiplier;
    ensure!(bytes.is_finite() && bytes < i64::MAX as f64, invalid());
    Ok(bytes as i64)
}

fn cpuset(list: &str) -> bool {
    list.split(',').all(|part| match part.split_once('-') {
        Some((low, high)) => {
            matches!((low.parse::<u32>(), high.parse::<u32>()), (Ok(low), Ok(high)) if low <= high)
        }
        None => part.parse::<u32>().is_ok(),
    })
}

fn capability(name: &str) -> Result<String> {
    let upper = name.to_ascii_uppercase();
    let short = upper.strip_prefix("CAP_").unwrap_or(&upper);
    ensure!(
        short == "ALL" || CAPABILITIES.contains(&short),
        "unknown capability: {:?}",
        format!("CAP_{short}")
    );
    Ok(short.to_owned())
}

fn ulimit(text: &str) -> Result<Value> {
    let (name, values) = text
        .split_once('=')
        .with_context(|| format!("invalid ulimit argument: {text}"))?;
    ensure!(ULIMITS.contains(&name), "invalid ulimit type: {name}");
    let parse = |value: &str| {
        value
            .parse::<u64>()
            .with_context(|| format!("invalid ulimit argument: {text}"))
    };
    let (soft, hard) = match values.split_once(':') {
        Some((soft, hard)) => (parse(soft)?, parse(hard)?),
        None => (parse(values)?, parse(values)?),
    };
    ensure!(
        soft <= hard,
        "ulimit soft limit must be less than or equal to hard limit: {soft} > {hard}"
    );
    Ok(json!({"type": format!("RLIMIT_{}", name.to_ascii_uppercase()), "soft": soft, "hard": hard}))
}

/// A kernel setting that each network or IPC namespace has of its own.
pub(crate) fn sysctl(text: &str) -> Result<(String, String)> {
    const SETTINGS: [&str; 8] = [
        "kernel.msgmax",
        "kernel.msgmnb",
        "kernel.msgmni",
        "kernel.sem",
        "kernel.shmall",
        "kernel.shmmax",
        "kernel.shmmni",
        "kernel.shm_rmid_forced",
    ];
    text.split_once('=')
        .filter(|(key, _)| {
            SETTINGS.contains(key) || key.starts_with("net.") || key.starts_with("fs.mqueue.")
        })
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .with_context(|| {
            format!(
                "sysctl {text:?} is not allowed: use net.*, fs.mqueue.* or those of shared memory"
            )
        })
}

fn umask(text: &str) -> Result<u32> {
    ensure!(
        !text.is_empty() && text.bytes().all(|digit| matches!(digit, b'0'..=b'7')),
        "the umask must be an octal number, such as 022"
    );
    Ok(u32::from_str_radix(text, 8)?)
}

/// Whether this process may give a container such a value. Only root can go
/// below the value that the session started with.
pub(super) fn check_oom_score(adjustment: i64) -> Result<()> {
    const FILE: &str = "/proc/self/oom_score_adj";
    let own = fs::read_to_string(FILE)?;
    let own = own.trim();
    if own.parse::<i64>()? <= adjustment {
        return Ok(());
    }
    let allowed = fs::write(FILE, adjustment.to_string());
    let _ = fs::write(FILE, own);
    allowed.with_context(|| {
        format!("--oom-score-adj {adjustment} is below {own}, the value of this session, and only root can lower it")
    })
}

/// Container-only runtime options for `create` and `run`.
#[derive(clap::Args, Clone, Default)]
pub struct RuntimeOptions {
    #[command(flatten)]
    pub resources: Resources,
    /// Set a resource limit as TYPE=SOFT[:HARD]
    #[arg(long = "ulimit", value_name = "TYPE=SOFT[:HARD]")]
    pub ulimits: Vec<String>,
    /// Size of /dev/shm
    #[arg(long, value_name = "BYTES")]
    pub shm_size: Option<String>,
    /// Add a Linux capability, or ALL
    #[arg(long = "cap-add", value_name = "CAPABILITY")]
    pub cap_add: Vec<String>,
    /// Drop a Linux capability, or ALL
    #[arg(long = "cap-drop", value_name = "CAPABILITY")]
    pub cap_drop: Vec<String>,
    /// Grant every capability and lift the seccomp filter and path masks,
    /// within the rootless user namespace
    #[arg(long)]
    pub privileged: bool,
    /// no-new-privileges[=true|false] or seccomp=unconfined
    #[arg(long = "security-opt", value_name = "OPTION")]
    pub security_opt: Vec<String>,
    /// Set a kernel setting of the container's network or shared memory
    #[arg(long = "sysctl", value_name = "KEY=VALUE", value_parser = sysctl)]
    pub sysctls: Vec<(String, String)>,
    /// Set the umask, in octal
    #[arg(long, value_name = "MODE", value_parser = umask)]
    pub umask: Option<u32>,
    /// Change how soon the kernel ends it when memory is out (-1000 to 1000)
    #[arg(long, value_name = "NUMBER", allow_negative_numbers = true)]
    pub oom_score_adj: Option<i64>,
    /// Mount the container's root filesystem read-only. `create` and `run`
    /// set it; `workspace --read-only` refers to the workspace mount instead.
    #[arg(skip)]
    pub read_only: bool,
    /// A `RUN` step of a build. Its files go into a layer, so it gets no
    /// other users, whose files Bocker could not read back.
    #[arg(skip)]
    pub build_step: bool,
}

impl RuntimeOptions {
    /// Refuses settings that would be those of the host.
    pub(super) fn check_sysctls(&self, own_network: bool, own_ipc: bool) -> Result<()> {
        for (key, _) in &self.sysctls {
            let (own, what) = if key.starts_with("net.") {
                (own_network, "network")
            } else {
                (own_ipc, "IPC")
            };
            ensure!(
                own,
                "sysctl {key} is not allowed in the {what} namespace of the host"
            );
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let mut spec = json!({
            "root": {}, "process": {"capabilities": {}}, "linux": {"seccomp": {}},
            "mounts": [{"destination": "/dev/shm", "options": []}],
        });
        self.apply(&mut spec)
    }

    pub fn apply(&self, spec: &mut Value) -> Result<()> {
        if !self.resources.is_empty() {
            self.resources.apply(&mut spec["linux"]["resources"])?;
            if spec["linux"]["resources"].is_null() {
                spec["linux"].as_object_mut().unwrap().remove("resources");
            }
        }
        if !self.ulimits.is_empty() {
            spec["process"]["rlimits"] = self
                .ulimits
                .iter()
                .map(|text| ulimit(text))
                .collect::<Result<Vec<_>>>()?
                .into();
        }
        if let Some(text) = &self.shm_size {
            let bytes = size(text).ok().filter(|bytes| *bytes > 0);
            let bytes = bytes.with_context(|| format!("invalid shm size {text:?}"))?;
            if let Some(mount) = spec["mounts"]
                .as_array_mut()
                .and_then(|mounts| mounts.iter_mut().find(|m| m["destination"] == "/dev/shm"))
            {
                let options = mount["options"].as_array_mut().context("invalid mount")?;
                options.retain(|option| !option.as_str().is_some_and(|o| o.starts_with("size=")));
                options.push(json!(format!("size={bytes}")));
            }
        }
        if self.read_only {
            spec["root"]["readonly"] = json!(true);
        }
        let mut no_new_privileges = !self.privileged;
        let mut seccomp = !self.privileged;
        for option in &self.security_opt {
            let (name, value) = option
                .split_once(['=', ':'])
                .map_or((option.as_str(), None), |(name, value)| (name, Some(value)));
            match (name, value) {
                ("no-new-privileges", None | Some("true")) => no_new_privileges = true,
                ("no-new-privileges", Some("false")) => no_new_privileges = false,
                ("seccomp", Some("unconfined")) => seccomp = false,
                _ => bail!("unsupported --security-opt: {option}"),
            }
        }
        spec["process"]["noNewPrivileges"] = json!(no_new_privileges);
        if !seccomp {
            spec["linux"].as_object_mut().unwrap().remove("seccomp");
        }
        if self.privileged {
            spec["linux"]["maskedPaths"] = json!([]);
            spec["linux"]["readonlyPaths"] = json!([]);
        }
        let adds = self
            .cap_add
            .iter()
            .map(|name| capability(name))
            .collect::<Result<BTreeSet<_>>>()?;
        let drops = self
            .cap_drop
            .iter()
            .map(|name| capability(name))
            .collect::<Result<BTreeSet<_>>>()?;
        let all = || CAPABILITIES.iter().map(|cap| cap.to_string()).collect();
        let mut set: BTreeSet<String> = if self.privileged || adds.contains("ALL") {
            all()
        } else if self.build_step {
            BUILD_CAPABILITIES.map(str::to_owned).into()
        } else {
            DEFAULT_CAPABILITIES.map(str::to_owned).into()
        };
        if !self.privileged {
            if drops.contains("ALL") {
                set.clear();
            } else {
                set.retain(|cap| !drops.contains(cap));
            }
            set.extend(adds.into_iter().filter(|cap| cap != "ALL"));
        }
        // The kernel gives a non-root user no capabilities at exec, so such a
        // server needs the setting. It can't change the host's own network.
        if super::own_network(spec)
            && set.contains("NET_BIND_SERVICE")
            && Path::new("/proc/sys/net/ipv4/ip_unprivileged_port_start").exists()
        {
            spec["linux"]["sysctl"] = json!({LOW_PORT_SETTING: "0"});
        }
        for (key, value) in &self.sysctls {
            spec["linux"]["sysctl"][key] = json!(value);
        }
        if let Some(umask) = self.umask {
            spec["process"]["user"]["umask"] = json!(umask);
        }
        // Docker leaves a 0 out too.
        if let Some(adjustment) = self.oom_score_adj.filter(|adjustment| *adjustment != 0) {
            ensure!(
                (-1000..=1000).contains(&adjustment),
                "invalid value {adjustment}: the range for --oom-score-adj is -1000 to 1000"
            );
            spec["process"]["oomScoreAdj"] = json!(adjustment);
        }
        let caps: Vec<String> = set.iter().map(|cap| format!("CAP_{cap}")).collect();
        spec["process"]["capabilities"] = json!({
            "bounding": caps, "permitted": caps, "effective": caps,
            "inheritable": [], "ambient": [],
        });
        Ok(())
    }
}

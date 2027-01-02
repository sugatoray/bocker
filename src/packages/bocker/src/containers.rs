use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Args;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    containers::{ports::PortSpec, user_namespace::where_permitted},
    image::layers,
    image::platform::ImagePlatform,
    store::{Store, read_json},
};

mod attached;
pub(crate) mod cgroups;
pub(crate) mod files;
pub(crate) mod ports;

pub mod cleanup;
pub(crate) mod engine;
mod exec;
pub(crate) use exec::{
    ExecEvent, ExecFiles, ExecSpec, Session as ExecSession, has_terminal_input,
    variables as exec_variables,
};
mod execution;
mod failure;
pub(crate) use failure::{Failure, exit_status};
pub(crate) mod listing;
pub(crate) mod log_driver;
pub use log_driver::LogOptions;
pub(crate) mod logs;
pub use execution::{Attach, AttachOptions, Client, DEFAULT_DETACH_KEYS, Launched, Shown};
pub(crate) use execution::{Follower, STDERR, detach_keys, forward_from};
pub(crate) mod identity;
pub(crate) mod init;
mod processes;
pub(crate) mod ps;
mod requested;
pub use ps::Options as PsOptions;
pub(crate) mod stats;
pub use processes::Top;
pub use stats::Stats;
mod prune;
pub use prune::Prune;
mod supervision;
pub(crate) use supervision::restarting_by_user;
pub use supervision::{HealthOptions, Progress, RestartPolicy};
pub(crate) mod runtime_options;
pub use runtime_options::{Resources, RuntimeOptions};
pub(crate) mod devices;
pub(crate) mod mounts;
mod names;
pub(crate) mod namespaces;
mod network_option;
mod sysfs;
pub(crate) mod user_namespace;
pub(crate) mod users;
pub use mounts::MountRecord;
pub(crate) use mounts::copy_tree;
pub use namespaces::Namespaces;

#[derive(Args, Default)]
#[command(disable_help_flag = true)]
pub struct Create {
    // `-h` is the host name, as in Docker.
    /// Print help
    #[arg(long, action = clap::ArgAction::Help)]
    pub help: Option<bool>,
    /// Name the container
    #[arg(long)]
    pub name: Option<String>,
    /// Host name inside the container (its name, if not set)
    #[arg(short = 'h', long, value_name = "NAME", value_parser = parse_hostname,
        allow_hyphen_values = true)]
    pub hostname: Option<String>,
    /// Domain name inside the container
    #[arg(long, value_name = "NAME", value_parser = parse_hostname)]
    pub domainname: Option<String>,
    /// Add an annotation, which the runtime gets
    #[arg(long = "annotation", value_name = "KEY[=VALUE]")]
    pub annotations: Vec<String>,
    /// Connect only to these streams: stdin, stdout, stderr
    #[arg(short = 'a', long = "attach", value_name = "STREAM", value_parser = parse_stream)]
    pub attach: Vec<String>,
    /// Give the container a terminal
    #[arg(short, long)]
    pub tty: bool,
    /// Keep stdin open for later attach clients
    #[arg(short, long)]
    pub interactive: bool,
    /// Set an environment variable, or pass on the caller's with only KEY
    #[arg(short, long = "env", value_name = "KEY[=VALUE]")]
    pub env: Vec<String>,
    /// Read environment variables from a file, before explicit -e overrides
    #[arg(long = "env-file", value_name = "FILE")]
    pub env_files: Vec<PathBuf>,
    /// Override the image stop signal
    #[arg(long)]
    pub stop_signal: Option<String>,
    /// Seconds before SIGKILL, or -1 to wait indefinitely
    #[arg(long, allow_negative_numbers = true)]
    pub stop_timeout: Option<i64>,
    /// Set a container label
    #[arg(short = 'l', long = "label", value_name = "KEY[=VALUE]")]
    pub labels: Vec<String>,
    /// Read label assignments before explicit label overrides
    #[arg(long = "label-file", value_name = "FILE")]
    pub label_files: Vec<PathBuf>,
    /// Working directory inside the container
    #[arg(short = 'w', long)]
    pub workdir: Option<String>,
    /// Replace the image's entrypoint
    #[arg(long)]
    pub entrypoint: Option<String>,
    /// Network mode: none, host, or a user-defined network, also as
    /// name=NETWORK,alias=NAME,ip=IP,mac-address=MAC,gw-priority=NUMBER
    #[arg(long, alias = "net", default_value = "none")]
    pub network: String,
    #[arg(skip)]
    pub gw_priority: i64,
    /// More user-defined networks to join, by name or ID
    #[arg(skip)]
    pub other_networks: Vec<(String, crate::networks::Joining)>,
    /// Add a network-scoped alias on a user-defined network
    #[arg(long = "network-alias", alias = "net-alias")]
    pub network_aliases: Vec<String>,
    /// IPv4 address on a user-defined network with a configured subnet
    #[arg(long, value_parser = crate::networks::parse_ip)]
    pub ip: Option<std::net::Ipv4Addr>,
    /// MAC address on a user-defined network
    #[arg(long, value_name = "MAC")]
    pub mac_address: Option<crate::networks::mac::Mac>,
    /// Set a DNS server
    #[arg(long = "dns", value_name = "IP", value_parser = crate::networks::files::parse_dns)]
    pub dns: Vec<std::net::IpAddr>,
    /// Set a DNS search domain (`.` for none)
    #[arg(long = "dns-search", value_name = "DOMAIN")]
    pub dns_search: Vec<String>,
    /// Set a DNS resolver option
    #[arg(long = "dns-option", alias = "dns-opt", value_name = "OPTION")]
    pub dns_options: Vec<String>,
    /// Add a host-to-IP mapping to /etc/hosts (IP may be host-gateway)
    #[arg(long = "add-host", value_name = "HOST:IP")]
    pub add_hosts: Vec<String>,
    /// Publish a container port or range (`/tcp` or `/udp`) on the host
    #[arg(
        short = 'p',
        long,
        value_name = "[IP:][HOST[-END]:]CONTAINER[-END][/PROTO]"
    )]
    pub publish: Vec<PortSpec>,
    /// Publish every exposed port on a free loopback port
    #[arg(short = 'P', long)]
    pub publish_all: bool,
    /// Expose a port or range for --publish-all, in addition to the image's
    #[arg(long, value_name = "PORT[-END][/PROTO]")]
    pub expose: Vec<String>,
    /// Bind a host path or mount a named or anonymous volume
    #[arg(short = 'v', long = "volume", value_name = "[SOURCE:]TARGET[:OPTIONS]")]
    pub mounts: Vec<String>,
    /// Attach a bind, volume or tmpfs mount (type=,source=,target=,readonly,...)
    #[arg(long = "mount", value_name = "SPEC")]
    pub mount_specs: Vec<String>,
    /// Mount a tmpfs at PATH, with optional mount options
    #[arg(long, value_name = "PATH[:OPTIONS]")]
    pub tmpfs: Vec<String>,
    /// Use the volumes and binds of another container, with :ro to only read them
    #[arg(long, value_name = "CONTAINER[:MODE]", value_parser = mounts::parse_volumes_from)]
    pub volumes_from: Vec<String>,
    /// Volumes to use again for paths that would get a new anonymous one
    #[arg(skip)]
    pub kept_volumes: BTreeMap<String, String>,
    /// Driver of the volumes that are made: local
    #[arg(long, value_name = "DRIVER", value_parser = mounts::parse_driver)]
    pub volume_driver: Option<String>,
    /// Add a device of the host, or all in a folder, such as /dev/fuse
    #[arg(long = "device", value_name = "HOST[:CONTAINER][:PERMISSIONS]",
        value_parser = devices::parse)]
    pub devices: Vec<devices::Device>,
    /// Pull the image before starting or creating the container
    #[arg(long, value_enum, default_value_t)]
    pub pull: crate::registry::PullPolicy,
    /// Allow plain HTTP when pulling from a loopback registry
    #[arg(long)]
    pub insecure_registry: bool,
    /// Use this image platform (`OS/ARCH[/VARIANT]`), pulling it if needed
    #[arg(long)]
    pub platform: Option<String>,
    /// Restart policy: no, on-failure[:MAX], always or unless-stopped
    #[arg(long, value_name = "POLICY")]
    pub restart: Option<String>,
    #[command(flatten)]
    pub health: HealthOptions,
    #[command(flatten)]
    pub runtime: RuntimeOptions,
    #[command(flatten)]
    pub namespaces: Namespaces,
    #[command(flatten)]
    pub logging: log_driver::LogOptions,
    /// Run as USER[:GROUP], by name or numeric ID
    #[arg(short = 'u', long, value_name = "USER[:GROUP]")]
    pub user: Option<String>,
    /// Add a supplementary group, by name or numeric ID
    #[arg(long = "group-add", value_name = "GROUP")]
    pub group_add: Vec<String>,
    /// Run an init in the container that forwards signals and reaps processes
    #[arg(long, action = clap::ArgAction::Set, num_args = 0..=1, require_equals = true,
        default_value_t = false, default_missing_value = "true", value_name = "BOOL")]
    pub init: bool,
    #[arg(skip)]
    pub project: Option<String>,
    /// Image to run: a name, or the ID of a local image
    pub image: String,
    /// Command and arguments to run instead of the image's own command
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Container {
    #[serde(default)]
    pub id: String,
    // Stable storage and OCI runtime key, separate from the public name.
    #[serde(skip)]
    pub(crate) key: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_signal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_timeout: Option<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healthcheck: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<MountRecord>,
    /// Whether the files of the image got their owners. In older containers
    /// they all belong to root.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file_owners: bool,
    /// none, host, or the primary user-defined network. Older records omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_mode: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub networks: BTreeMap<String, crate::networks::Endpoint>,
    #[serde(flatten)]
    pub dns: crate::networks::files::DnsSettings,
    /// `80/tcp` keys from the image's EXPOSE and `--expose`. Older records
    /// omit it; readers fall back to the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposed_ports: Option<Vec<String>>,
    /// Bocker's init runs the command (`--init`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub init: bool,
    /// The options `inspect` shows as given. Older records omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) requested: Option<requested::Requested>,
}

pub struct Workspace {
    pub read_only: bool,
}

/// The image's exposed ports plus `--expose`, as `80/tcp` keys.
fn exposed_ports(config: &Value, expose: &[String]) -> Result<Vec<String>> {
    let mut exposed = json!({ "ExposedPorts": config["ExposedPorts"].clone() });
    for spec in expose {
        crate::image::config::expose(&mut exposed, spec)?;
    }
    Ok(exposed["ExposedPorts"]
        .as_object()
        .map(|ports| ports.keys().cloned().collect())
        .unwrap_or_default())
}

fn parse_stream(text: &str) -> Result<String> {
    let stream = text.to_ascii_lowercase();
    ensure!(
        matches!(stream.as_str(), "stdin" | "stdout" | "stderr"),
        "valid streams are STDIN, STDOUT and STDERR"
    );
    Ok(stream)
}

impl Create {
    /// Fills in the streams of a client that connects to the container, and
    /// returns which of them it shows.
    pub(crate) fn connect(&mut self) -> Shown {
        if self.attach.is_empty() {
            self.attach = vec!["stdout".into(), "stderr".into()];
        }
        let has = |stream: &str| self.attach.iter().any(|attached| attached == stream);
        let shown = Shown {
            stdout: has("stdout"),
            stderr: has("stderr"),
        };
        // As in Docker, `-i` connects the input in any case.
        if self.interactive && !has("stdin") {
            self.attach.push("stdin".into());
        }
        shown
    }

    fn joining(&self) -> crate::networks::Joining {
        crate::networks::Joining {
            aliases: self.network_aliases.clone(),
            ip: self.ip,
            mac: self.mac_address,
            gw_priority: self.gw_priority,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(signal) = &self.stop_signal {
            crate::image::config::normalize_signal(signal)?;
        }
        ensure!(
            self.stop_timeout.is_none_or(|t| t >= -1),
            "stop timeout must be -1 or nonnegative"
        );
        ensure!(
            !self.network.contains(':'),
            "unsupported network mode {:?}: use none, host or a network name",
            self.network
        );
        if !crate::networks::is_predefined(&self.network) {
            crate::networks::validate_name(&self.network)?;
        }
        ensure!(
            self.publish.is_empty() || self.network != "host",
            "port publishing requires an isolated container network"
        );
        if let Some(name) = &self.name {
            validate_name(name)?;
        }
        let mut exposed = Value::Null;
        for spec in &self.expose {
            crate::image::config::expose(&mut exposed, spec)?;
        }
        supervision::RestartPolicy::canonical(self.restart.as_deref())?;
        self.health.validate()?;
        self.logging.config()?;
        if let Some(user) = &self.user {
            users::validate(user)?;
        }
        self.dns_settings()?;
        self.annotations()?;
        let names = [&self.hostname, &self.domainname];
        self.namespaces
            .validate(names.into_iter().flatten().any(|name| !name.is_empty()))?;
        self.runtime.validate()?;
        self.runtime
            .check_sysctls(self.network != "host", self.namespaces.own_ipc())
    }

    /// The annotations by key. The last one of a key counts.
    fn annotations(&self) -> Result<BTreeMap<String, String>> {
        self.annotations
            .iter()
            .map(|text| {
                let (key, value) = text.split_once('=').unwrap_or((text, ""));
                ensure!(!key.is_empty(), "an annotation needs a key");
                Ok((key.to_owned(), value.to_owned()))
            })
            .collect()
    }

    /// The DNS options and `--add-host` entries, normalized for the record.
    pub fn dns_settings(&self) -> Result<crate::networks::files::DnsSettings> {
        Ok(crate::networks::files::DnsSettings {
            dns: self.dns.clone(),
            dns_search: self.dns_search.clone(),
            dns_options: self.dns_options.clone(),
            extra_hosts: self
                .add_hosts
                .iter()
                .map(|entry| crate::networks::files::parse_extra_host(entry))
                .collect::<Result<_>>()?,
        })
    }

    /// True when the container restarts itself after it exits.
    pub fn restarts(&self) -> bool {
        self.restart
            .as_deref()
            .is_some_and(|policy| !matches!(policy, "" | "no"))
    }
}

/// A host or domain name. The kernel takes 64 bytes, and any of them.
pub(crate) fn parse_hostname(text: &str) -> Result<String> {
    ensure!(text.len() <= 64, "{text:?} is too long (maximum 64 bytes)");
    ensure!(!text.contains('\0'), "{text:?} has a zero byte");
    Ok(text.to_owned())
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
        "invalid container name {name:?}"
    );
    Ok(())
}

pub fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    }
}

fn workspace_path(root: &Path, value: &str) -> Result<PathBuf> {
    let path = Path::new(value)
        .strip_prefix("/")
        .context("the container path must be absolute")?;
    let relative = layers::safe_relative(path)?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "the workspace cannot mount over /"
    );
    let target = layers::safe_parent(root, &relative, true)?;
    match fs::symlink_metadata(&target) {
        Ok(entry) => ensure!(entry.is_dir(), "workspace mount target must be a directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&target)?,
        Err(error) => return Err(error.into()),
    }
    Ok(target)
}

fn prepare_workdir(root: &Path, cwd: &str) -> Result<()> {
    let path = Path::new(cwd).strip_prefix("/")?;
    let Ok(relative) = layers::safe_relative(path) else {
        // Leave existing paths with parent components to the container runtime.
        return Ok(());
    };
    let mut target = root.to_owned();
    for part in &relative {
        target.push(part);
        match fs::symlink_metadata(&target) {
            Ok(entry) if entry.is_dir() => {}
            // A symlink in an image may have a container-relative target. Let the
            // runtime resolve it inside the root filesystem rather than following it here.
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&target).with_context(|| format!("prepare workdir {cwd}"))?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn read_assignments(files: &[PathBuf], mut apply: impl FnMut(&str) -> Result<()>) -> Result<()> {
    for path in files {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            apply(line).with_context(|| format!("{}:{}", path.display(), index + 1))?;
        }
    }
    Ok(())
}

fn labels(config: &Value, options: &Create) -> Result<BTreeMap<String, String>> {
    let mut labels = if config["Labels"].is_null() {
        BTreeMap::new()
    } else {
        serde_json::from_value(config["Labels"].clone()).context("invalid image labels")?
    };
    let mut apply = |line: &str, from_file: bool| -> Result<()> {
        let (key, value) = match line.split_once('=') {
            Some(pair) => pair,
            None if from_file => return Ok(()),
            None => (line, ""),
        };
        ensure!(
            !key.is_empty() && !key.contains(char::is_whitespace) && !line.contains('\0'),
            "invalid label key or value"
        );
        labels.insert(key.to_owned(), value.to_owned());
        Ok(())
    };
    read_assignments(&options.label_files, |line| apply(line, true))?;
    for label in &options.labels {
        apply(label, false)?;
    }
    Ok(labels)
}

/// The container's variables, and those that Docker adds without showing them
/// in `inspect`.
struct Environment {
    given: Vec<String>,
    added: Vec<String>,
}

fn environment(
    config: &Value,
    options: &Create,
    home: &str,
    hostname: &str,
) -> Result<Environment> {
    let mut added = BTreeMap::from([("HOME", home)]);
    if !options.runtime.build_step {
        added.insert("HOSTNAME", hostname);
    }
    if options.tty {
        added.insert("TERM", "xterm");
    }
    let mut values = BTreeMap::<String, String>::from([(
        "PATH".into(),
        "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
    )]);
    for variable in string_list(config, "Env")? {
        let (key, value) = variable
            .split_once('=')
            .context("image environment must use KEY=VALUE")?;
        ensure!(!key.is_empty(), "empty environment variable name");
        added.remove(key);
        values.insert(key.into(), value.into());
    }
    let mut apply = |variable: &str, from_file: bool| -> Result<()> {
        let (key, value) = variable
            .split_once('=')
            .map_or((variable, None), |(key, v)| (key, Some(v)));
        ensure!(
            !key.is_empty() && !key.contains(char::is_whitespace) && !variable.contains('\0'),
            "invalid environment variable"
        );
        if let Some(value) = value {
            added.remove(key);
            values.insert(key.into(), value.into());
        } else {
            match std::env::var(key) {
                Ok(value) => {
                    added.remove(key);
                    values.insert(key.into(), value);
                }
                Err(std::env::VarError::NotPresent) => {
                    if !from_file {
                        added.remove(key);
                        values.remove(key);
                    }
                }
                Err(std::env::VarError::NotUnicode(_)) => {
                    bail!("environment variable is not UTF-8")
                }
            }
        }
        Ok(())
    };
    read_assignments(&options.env_files, |line| apply(line, true))?;
    for variable in &options.env {
        apply(variable, false)?;
    }
    Ok(Environment {
        given: values
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect(),
        added: added
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect(),
    })
}

fn string_list(config: &Value, field: &str) -> Result<Vec<String>> {
    if config[field].is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(config[field].clone()).with_context(|| format!("invalid image {field}"))
}

/// The runtime spec, and the variables in it that nobody asked for.
pub fn make_spec(
    options: &Create,
    config: &Value,
    name: &str,
    root: &Path,
    workspace: Option<Workspace>,
) -> Result<(Value, Vec<String>)> {
    ensure!(
        config["os"] == "linux" && config["architecture"] == platform(),
        "this host can run only linux/{} images",
        platform()
    );
    let config = &config["config"];
    let user = options
        .user
        .as_deref()
        .unwrap_or_else(|| config["User"].as_str().unwrap_or_default());
    let user = users::resolve(root, user, &options.group_add)?;
    let (uid_mappings, gid_mappings) = users::mappings(&user)?;
    let user = user.without_callers_groups(&gid_mappings);

    let mut entrypoint = match &options.entrypoint {
        Some(value) if value.is_empty() => Vec::new(),
        Some(value) => vec![value.clone()],
        None => string_list(config, "Entrypoint")?,
    };
    let command = if options.command.is_empty() && options.entrypoint.is_none() {
        string_list(config, "Cmd")?
    } else {
        options.command.clone()
    };
    entrypoint.extend(command);
    ensure!(
        !entrypoint.is_empty(),
        "image has no command; specify a command after the image"
    );

    let mut mounts = vec![
        json!({"destination": "/proc", "type": "proc", "source": "proc", "options": ["nosuid", "noexec", "nodev"]}),
        json!({"destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "mode=755", "size=65536k"]}),
        json!({"destination": "/dev/pts", "type": "devpts", "source": "devpts", "options": ["nosuid", "noexec", "newinstance", "ptmxmode=0666", "mode=0620"]}),
        json!({"destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=65536k"]}),
    ];
    mounts.extend(sysfs::mounts(
        options.network == "host",
        options.runtime.privileged,
    ));
    let default_directory = config["WorkingDir"]
        .as_str()
        .filter(|path| !path.is_empty())
        .unwrap_or("/");
    let mut cwd = options.workdir.as_deref().unwrap_or(default_directory);
    if let Some(workspace) = workspace {
        cwd = options.workdir.as_deref().unwrap_or("/workspace");
        let target = where_permitted(|| workspace_path(root, cwd))?;
        let relative = target.strip_prefix(root)?;
        ensure!(
            !["proc", "dev", "sys"]
                .iter()
                .any(|path| relative.starts_with(path)),
            "workspace must mount outside /proc, /dev and /sys"
        );
        let source = std::env::current_dir()?;
        mounts.push(json!({"destination": cwd, "type": "bind", "source": source,
            "options": ["bind", "nosuid", "nodev", if workspace.read_only {"ro"} else {"rw"}]}));
    }
    ensure!(
        cwd.starts_with('/'),
        "the container working directory must be absolute"
    );
    where_permitted(|| prepare_workdir(root, cwd))?;

    let mut namespaces = vec![
        json!({"type": "pid"}),
        json!({"type": "ipc"}),
        json!({"type": "uts"}),
        json!({"type": "mount"}),
        json!({"type": "user"}),
    ];
    // User-defined networks stay isolated until they share a namespace.
    if options.network != "host" {
        namespaces.push(json!({"type": "network"}));
    }
    let hostname = options.hostname.as_deref().filter(|name| !name.is_empty());
    let hostname = hostname.unwrap_or(name);
    let environment = environment(config, options, &user.home, hostname)?;
    let env = [environment.given, environment.added.clone()].concat();
    let mut spec = json!({
        "ociVersion": "1.1.0",
        "hostname": hostname,
        "root": {"path": "rootfs", "readonly": false},
        "mounts": mounts,
        "process": {
            "terminal": options.tty, "user": user.process(), "args": entrypoint,
            "env": env, "cwd": cwd, "noNewPrivileges": true,
            "capabilities": {"bounding": [], "permitted": [], "effective": [], "inheritable": [], "ambient": []}
        },
        "linux": {
            // Container root is the calling user, never the host root account.
            "uidMappings": uid_mappings,
            "gidMappings": gid_mappings,
            "namespaces": namespaces, "rootfsPropagation": "private",
            "maskedPaths": ["/proc/kcore", "/proc/keys", "/proc/timer_list", "/proc/sched_debug",
                "/sys/firmware", "/sys/devices/virtual/powercap"],
            "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"],
            "seccomp": {
                "defaultAction": "SCMP_ACT_ALLOW",
                "syscalls": [{
                    "names": ["mount", "umount2", "pivot_root", "setns", "unshare", "bpf", "keyctl",
                        "add_key", "request_key", "perf_event_open", "userfaultfd", "ptrace", "open_by_handle_at",
                        "io_uring_setup", "io_uring_enter", "io_uring_register"],
                    "action": "SCMP_ACT_ERRNO"
                }]
            }
        }
    });
    if let Some(domain) = options
        .domainname
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        spec["domainname"] = json!(domain);
    }
    let annotations = options.annotations()?;
    if !annotations.is_empty() {
        spec["annotations"] = json!(annotations);
    }
    options.runtime.apply(&mut spec)?;
    if !options.runtime.build_step {
        options.namespaces.apply(&mut spec)?;
    }
    Ok((spec, environment.added))
}

/// Options for `update`.
#[derive(Args)]
pub struct Update {
    #[command(flatten)]
    pub resources: Resources,
    /// Restart policy: no, on-failure[:MAX], always or unless-stopped
    #[arg(long, value_name = "POLICY")]
    pub restart: Option<String>,
    #[arg(required = true, value_name = "CONTAINER")]
    pub containers: Vec<String>,
}

impl Store {
    pub(crate) fn bundle(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        Ok(self.root.join("containers").join(name))
    }

    pub fn create(&self, options: &Create, workspace: Option<Workspace>) -> Result<String> {
        Ok(self.create_record(options, workspace)?.name)
    }

    pub fn create_record(
        &self,
        options: &Create,
        workspace: Option<Workspace>,
    ) -> Result<Container> {
        options.validate()?;
        let _lock = self.lock()?;
        let index = self.index()?;
        let platform = options.platform.as_deref();
        let platform = platform.map(ImagePlatform::parse).transpose()?;
        let image = index
            .lookup_for(&options.image, platform.as_ref())?
            .with_context(|| format!("image {} is not loaded", options.image))?
            .image;
        let base = self.root.join("containers");
        let temp = tempfile::Builder::new()
            .prefix(".bocker-")
            .tempdir_in(&base)?;
        let temp = crate::image::layers::Staging::from(temp);
        let name = match &options.name {
            Some(name) => name.clone(),
            None => {
                let records = self.container_records()?;
                names::generate(|name| records.iter().any(|record| record.name == name))?
            }
        };
        self.check_name_available(&name)?;
        let (network_mode, networks) =
            self.container_networks(&options.network, options.joining(), &options.other_networks)?;
        let inherited = self.mounts_from(&options.volumes_from)?;
        let planned = mounts::plan(options, &image.config["config"], inherited)?;
        let devices = devices::mounts(&options.devices)?;
        if options.init {
            ensure!(
                !planned.iter().any(|mount| mount.target == init::PATH),
                "--init needs {}, but the container has a mount there",
                init::PATH
            );
            init::check()?;
        }
        let id = identity::new_id()?;
        // A renamed container can still own the original directory.
        let key = if self.bundle(&name)?.exists() {
            id.clone()
        } else {
            name.clone()
        };
        let final_path = self.bundle(&key)?;
        ensure!(!final_path.exists(), "container storage key already exists");
        let root = temp.path().join("rootfs");
        fs::create_dir(&root)?;
        let file_owners = self.apply_image_layers(image, &root, true)?;
        let mut requested =
            requested::Requested::new(options, &image.config["config"], workspace.as_ref())?;
        let (mut spec, added) = make_spec(options, &image.config, &name, &root, workspace)?;
        requested.added_env = added;
        requested.namespaces = self.resolve_namespaces(&options.namespaces)?;
        // The spec has none with `--uts host`.
        if spec["hostname"].is_null() {
            requested.hostname = Some(name.clone());
        }
        if let Some(network) = networks.keys().next() {
            crate::networks::check_shareable(&spec, network)?;
        }
        let mut created = Vec::new();
        let attached = self.attach_mounts(&planned, &root, &mut created);
        let (spec_mounts, mount_records) = match attached {
            Ok(attached) => attached,
            Err(error) => {
                for volume in created {
                    let _ = self.remove_volume_locked(&volume);
                }
                return Err(error);
            }
        };
        spec["mounts"]
            .as_array_mut()
            .context("spec mounts")?
            .extend(spec_mounts.into_iter().chain(devices));
        let record = Container {
            id,
            key,
            name: name.clone(),
            image: options.image.clone(),
            image_id: image.id.clone(),
            interactive: options.interactive,
            created: Some(crate::image::config::timestamp()),
            stop_signal: options.stop_signal.clone().or_else(|| {
                image.config["config"]["StopSignal"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            }),
            stop_timeout: options.stop_timeout,
            labels: labels(&image.config["config"], options)?,
            entrypoint_override: options.entrypoint.clone(),
            project: options.project.clone(),
            restart_policy: supervision::RestartPolicy::canonical(options.restart.as_deref())?,
            healthcheck: options.health.healthcheck(&image.config["config"])?,
            mounts: mount_records,
            file_owners,
            network_mode: Some(network_mode),
            networks,
            dns: options.dns_settings()?,
            exposed_ports: Some(exposed_ports(&image.config["config"], &options.expose)?),
            init: options.init,
            requested: Some(requested),
        };
        init::apply(&record, &mut spec)?;
        write_json(&temp.path().join("config.json"), &spec)?;
        write_json(&temp.path().join("container.json"), &record)?;
        // So that who waits for the start has the file open when it goes.
        if record.log_config().check_readable().is_err() {
            execution::create_output(temp.path())?;
        }
        // Host networking shares the host's ports, so there is nothing to publish.
        if options.network != "host" {
            let rules = ports::rules(
                &options.publish,
                options.publish_all,
                &options.expose,
                &image.config["config"],
            )?;
            if !rules.is_empty() {
                write_json(&temp.path().join("publish.json"), &rules)?;
            }
        }
        fs::rename(temp.path(), final_path)?;
        self.container_event(&record, "create", &[]);
        Ok(record)
    }

    /// Records an event for a container, with Docker's attributes: its
    /// labels, image and name, then `extra`.
    pub(crate) fn container_event(
        &self,
        record: &Container,
        action: &str,
        extra: &[(&str, String)],
    ) {
        let mut attributes = record.labels.clone();
        attributes.insert("image".into(), record.image.clone());
        attributes.insert("name".into(), record.name.clone());
        for (key, value) in extra {
            attributes.insert((*key).into(), value.clone());
        }
        self.record_event("container", action, &record.id, attributes);
    }

    /// Records an event for the container with this key, if it still exists.
    pub(crate) fn container_event_for(&self, key: &str, action: &str, extra: &[(&str, String)]) {
        if let Ok(record) = self.container_at(key) {
            self.container_event(&record, action, extra);
        }
    }

    pub fn runtime(&self) -> Result<Command> {
        ensure!(
            unsafe { libc::geteuid() } != 0,
            "run Bocker as a regular, non-root user"
        );
        let executable = std::env::current_exe()?.with_file_name("youki");
        ensure!(
            executable.is_file(),
            "bundled OCI runtime missing: {}",
            executable.display()
        );
        let mut command = Command::new(executable);
        command.arg("--root").arg(self.root.join("runtime"));
        // The container must not depend on what Bocker's caller ignores.
        unsafe {
            command.pre_exec(|| {
                init::default_signals();
                Ok(())
            });
        }
        Ok(command)
    }

    fn has_runtime_state(&self, name: &str) -> bool {
        self.root.join("runtime").join(name).exists()
    }

    pub(crate) fn state(&self, name: &str) -> Result<Value> {
        let deadline = Instant::now() + Duration::from_secs(1);
        while self.has_runtime_state(name) {
            let output = self.runtime()?.args(["state", name]).output()?;
            if output.status.success() {
                return Ok(serde_json::from_slice(&output.stdout)?);
            }
            // Another process may be removing the state, file by file, as
            // the monitor of a `--rm` container does. Look again.
            ensure!(
                !self.has_runtime_state(name) || Instant::now() < deadline,
                "read runtime state for {name}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            thread::sleep(Duration::from_millis(20));
        }
        Ok(json!({"status": "created"}))
    }

    /// Whether a container that was running has ended. Its runtime state may
    /// be gone already, because only an ended container is removed.
    fn has_ended(&self, name: &str) -> Result<bool> {
        Ok(self.state(name)?["status"] == "stopped" || !self.has_runtime_state(name))
    }

    pub fn published_ports(&self, name: &str) -> Result<Vec<ports::Binding>> {
        let name = self.resolve_container(name)?.key;
        let name = name.as_str();
        ensure!(
            self.state(name)?["status"] == "running",
            "container {name} is not running"
        );
        ports::bindings(&self.bundle(name)?)
    }

    pub fn project_containers(&self, project: &str) -> Result<Vec<Container>> {
        let mut records = self.container_records()?;
        records.retain(|record| record.project.as_deref() == Some(project));
        records.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(records)
    }

    pub fn start(&self, name: &str, detach: bool, interactive: bool) -> Result<ExitStatus> {
        Ok(self.start_with(name, detach, interactive, None)?.status())
    }

    /// Starts a new container in the background, and with `auto_remove` has it
    /// removed after its end, or now if it does not start.
    pub(crate) fn start_detached(
        &self,
        record: &Container,
        interactive: bool,
        auto_remove: bool,
    ) -> Result<ExitStatus> {
        if auto_remove {
            self.set_remove_on_exit(&record.key, &record.id)?;
        }
        let started = self.start(&record.id, true, interactive);
        if auto_remove && !started.as_ref().is_ok_and(ExitStatus::success) {
            let _ = self.remove_container(&record.id, false, true);
        }
        started
    }

    /// Starts a container in the foreground with client options for an
    /// interactive terminal.
    pub fn start_attached(
        &self,
        name: &str,
        interactive: bool,
        client: &execution::Client,
    ) -> Result<execution::Launched> {
        self.start_with(name, false, interactive, Some(client))
    }

    fn start_with(
        &self,
        name: &str,
        detach: bool,
        interactive: bool,
        client: Option<&execution::Client>,
    ) -> Result<execution::Launched> {
        let name = self.resolve_container(name)?.key;
        let name = name.as_str();
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        FileExt::try_lock_exclusive(&lock)
            .context("another operation is in progress for this container")?;
        supervision::reset(&bundle)?;
        let launched = self.start_locked(name, &bundle, detach, interactive, client);
        drop(lock);
        // A workload that exits while the start holds the lock leaves its
        // removal to the start.
        self.finish_removal(name)?;
        launched
    }

    fn start_locked(
        &self,
        name: &str,
        bundle: &Path,
        detach: bool,
        interactive: bool,
        client: Option<&execution::Client>,
    ) -> Result<execution::Launched> {
        // The foreground runtime owns the PTY inside the detached monitor.
        // Recreate its private input channel on each interactive launch.
        let interactive = interactive
            || (detach && read_json::<Container>(&bundle.join("container.json"))?.interactive);
        if self.root.join("runtime").join(name).exists() {
            ensure!(
                self.state(name)?["status"] == "stopped",
                "container {name} is already started"
            );
            self.delete_runtime(name)?;
        }
        let record: Container = read_json(&bundle.join("container.json"))?;
        let config_path = bundle.join("config.json");
        let original: Value = read_json(&config_path)?;
        let mut config = original.clone();
        crate::networks::files::apply(bundle, &record, &mut config)?;
        init::apply(&record, &mut config)?;
        let network = self.join_networks(&record, bundle, &mut config)?;
        let shared_memory = self.join_containers(&record, bundle, &mut config);
        let shared_memory = shared_memory.inspect_err(|_| {
            if let Some(network) = &network {
                self.leave_networks(network);
            }
        })?;
        namespaces::place(name, &record, &mut config)?;
        if let Some(adjustment) = config["process"]["oomScoreAdj"].as_i64() {
            runtime_options::check_oom_score(adjustment)?;
        }
        let binary = std::env::current_exe()?;
        let program = binary
            .to_str()
            .context("Bocker binary path must be UTF-8")?;
        let hook = |args: &[&str]| {
            let args = [&[program], args].concat();
            json!({"path": program, "args": args, "timeout": 10})
        };
        let mut hooks = Vec::new();
        // The loopback interface of a new network namespace starts down. The
        // hook does nothing new in a namespace that the network holder made.
        if own_network(&config) {
            hooks.push(hook(&["internal-loopback"]));
        }
        if let Some(pid) = shared_memory {
            let bundle = bundle.canonicalize()?;
            let bundle = bundle.to_str().context("store path must be UTF-8")?;
            hooks.push(hook(&["internal-share-memory", &pid.to_string(), bundle]));
        }
        if hooks.is_empty() {
            config.as_object_mut().context("spec")?.remove("hooks");
        } else {
            config["hooks"] = json!({"createContainer": hooks});
        }
        let relay = if bundle.join("publish.json").is_file() {
            let old_bindings = bundle.join("ports.json");
            if old_bindings.exists() {
                fs::remove_file(old_bindings)?;
            }
            Some(ports::Relay::reserve(bundle)?)
        } else {
            None
        };
        if config != original {
            let mut file = tempfile::NamedTempFile::new_in(bundle)?;
            serde_json::to_writer(file.as_file_mut(), &config)?;
            file.persist(config_path)?;
        }
        let startup = execution::Startup { relay, network };
        self.launch(name, bundle, detach, interactive, startup, client)
    }

    /// Changes a container's stored limits and restart policy, and the live
    /// cgroup limits of a running container.
    pub fn update(&self, name: &str, options: &Update) -> Result<()> {
        let _guard = self.lock()?;
        let record = self.resolve_container(name)?;
        let key = record.key.as_str();
        let bundle = self.bundle(key)?;
        let config_path = bundle.join("config.json");
        let mut config: Value = read_json(&config_path)?;
        let resources = &mut config["linux"]["resources"];
        options.resources.apply(resources)?;
        let restart = options
            .restart
            .as_deref()
            .map(|policy| supervision::RestartPolicy::canonical(Some(policy)))
            .transpose()?;
        if !options.resources.is_empty()
            && matches!(
                self.state(key)?["status"].as_str(),
                Some("running" | "paused")
            )
        {
            let mut file = tempfile::NamedTempFile::new_in(&bundle)?;
            let live = config["linux"]["resources"].clone();
            serde_json::to_writer(file.as_file_mut(), &live)?;
            let output = self
                .runtime()?
                .arg("update")
                .arg("-r")
                .arg(file.path())
                .arg(key)
                .output()?;
            ensure!(
                output.status.success(),
                "update {name}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        if config["linux"]["resources"].is_null() {
            config["linux"].as_object_mut().unwrap().remove("resources");
        }
        let mut file = tempfile::NamedTempFile::new_in(&bundle)?;
        serde_json::to_writer(file.as_file_mut(), &config)?;
        file.persist(&config_path)?;
        let mut requested = record.requested.clone().unwrap_or_default();
        let requested = requested.update(&options.resources).then_some(requested);
        if restart.is_some() || requested.is_some() {
            let path = bundle.join("container.json");
            let mut stored: Value = read_json(&path)?;
            match restart {
                Some(Some(policy)) => stored["restart_policy"] = json!(policy),
                Some(None) => {
                    stored.as_object_mut().unwrap().remove("restart_policy");
                }
                None => {}
            }
            if let Some(requested) = requested {
                stored["requested"] = json!(requested);
            }
            let mut file = tempfile::NamedTempFile::new_in(&bundle)?;
            serde_json::to_writer(file.as_file_mut(), &stored)?;
            file.persist(&path)?;
        }
        self.container_event(&record, "update", &[]);
        Ok(())
    }

    pub fn set_paused(&self, name: &str, pause: bool) -> Result<()> {
        let _guard = self.lock()?;
        let record = self.resolve_container(name)?;
        let name = record.key.as_str();
        ensure!(
            self.bundle(name)?.is_dir(),
            "container {name} does not exist"
        );
        let expected = if pause { "running" } else { "paused" };
        ensure!(
            self.state(name)?["status"] == expected,
            "container {name} is not {expected}"
        );
        self.freeze(name, pause)?;
        self.container_event(&record, if pause { "pause" } else { "unpause" }, &[]);
        Ok(())
    }

    pub(crate) fn freeze(&self, name: &str, pause: bool) -> Result<()> {
        let action = if pause { "pause" } else { "resume" };
        let result = self.runtime()?.args([action, name]).output()?;
        ensure!(
            result.status.success(),
            "{action} {name}: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        );
        Ok(())
    }

    pub fn stop(&self, name: &str, grace: Duration) -> Result<()> {
        let record = self.resolve_container(name)?;
        let signal = crate::image::config::normalize_signal(
            record.stop_signal.as_deref().unwrap_or("TERM"),
        )?;
        self.stop_recorded(&record.key, &signal, Some(grace))
    }

    pub fn stop_or_restart(
        &self,
        name: &str,
        signal: Option<&str>,
        timeout: Option<i64>,
        restart: bool,
    ) -> Result<()> {
        let record = self.resolve_container(name)?;
        let signal = crate::image::config::normalize_signal(
            signal.or(record.stop_signal.as_deref()).unwrap_or("TERM"),
        )?;
        let seconds = timeout.or(record.stop_timeout).unwrap_or(10);
        ensure!(seconds >= -1, "stop timeout must be -1 or nonnegative");
        let grace = u64::try_from(seconds).ok().map(Duration::from_secs);
        if restart {
            self.restart(&record.key, &signal, grace)
        } else {
            self.stop_recorded(&record.key, &signal, grace)
        }
    }

    fn restart(&self, name: &str, signal: &str, grace: Option<Duration>) -> Result<()> {
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        // Reject a detached start that would fail before interrupting the process.
        let _: Value = read_json(&bundle.join("config.json"))?;
        let already_locked = match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                ensure!(
                    matches!(
                        self.state(name)?["status"].as_str(),
                        Some("running" | "paused")
                    ),
                    "another operation is in progress for this container"
                );
                false
            }
            Err(error) => return Err(error.into()),
        };
        // Tells an attached `compose up` that the container comes back.
        let _restarting = supervision::user_restart(&bundle)?;
        self.stop_recorded(name, signal, grace)?;
        if !already_locked {
            // An attached start holds this lock until its runtime process exits.
            wait_operation_lock(&lock)?;
        }
        let held = lock.metadata()?;
        let current = fs::metadata(bundle.join("operation.lock"))?;
        ensure!(
            (held.dev(), held.ino()) == (current.dev(), current.ino()),
            "container {name} was replaced during restart"
        );
        supervision::reset(&bundle)?;
        ensure!(
            self.start_locked(name, &bundle, true, false, None)?
                .status()
                .success(),
            "container startup failed; see bocker logs {name}"
        );
        self.container_event_for(name, "restart", &[]);
        Ok(())
    }

    /// Stops a container and, if it was running, has Docker's `stop` event
    /// recorded, before `die`.
    fn stop_recorded(&self, name: &str, signal: &str, grace: Option<Duration>) -> Result<()> {
        let record = self.container_at(name)?;
        let mut stopping = execution::Stopping::begin(&self.bundle(name)?)?;
        if self.stop_with_signal(name, signal, grace)? {
            self.await_recorded_end(name);
            if stopping.take() {
                self.container_event(&record, "stop", &[]);
            }
        }
        Ok(())
    }

    /// Stops a container; returns whether it was running.
    fn stop_with_signal(&self, name: &str, signal: &str, grace: Option<Duration>) -> Result<bool> {
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        if !supervision::mark_stopped(&bundle)? {
            return Ok(false);
        }
        match self.state(name)?["status"].as_str() {
            Some("paused") => self.freeze(name, false)?,
            Some("running") => (),
            _ => return Ok(false),
        }
        self.signal(name, signal)?;
        if !self.wait_stopped(name, grace)? {
            self.signal(name, "KILL")?;
            ensure!(
                self.wait_stopped(name, Some(Duration::from_secs(3)))?,
                "container {name} did not stop"
            );
        }
        Ok(true)
    }

    fn signal(&self, name: &str, signal: &str) -> Result<()> {
        let record = self.container_at(name);
        let _signalling = execution::signalling(&self.bundle(name)?)?;
        let output = self.runtime()?.args(["kill", name, signal]).output()?;
        ensure!(
            output.status.success() || self.has_ended(name)?,
            "could not send {signal} to container {name}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let number = crate::image::config::signal_number(signal);
        // The signal can end a container with `--rm`, which is then gone.
        if let Ok(record) = record {
            self.container_event(&record, "kill", &[("signal", number)]);
        }
        Ok(())
    }

    pub fn kill(&self, name: &str, signal: &str) -> Result<()> {
        let record = self.resolve_container(name)?;
        let name = record.key.as_str();
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let state = self.state(name)?;
        ensure!(
            matches!(state["status"].as_str(), Some("running" | "paused")),
            "container {name} is not running"
        );
        // Like Docker, a kill with the stop signal or SIGKILL is a manual stop.
        let stop_signal = crate::image::config::normalize_signal(
            record.stop_signal.as_deref().unwrap_or("TERM"),
        )?;
        if matches!(signal, "KILL" | "9") || signal == stop_signal {
            ensure!(
                supervision::mark_stopped(&bundle)?,
                "container {name} is not running"
            );
        }
        self.signal(name, signal)?;
        if matches!(signal, "KILL" | "9") {
            ensure!(
                self.wait_stopped(name, Some(Duration::from_secs(3)))?,
                "container {name} did not stop"
            );
            self.await_recorded_end(name);
        }
        Ok(())
    }

    fn wait_stopped(&self, name: &str, timeout: Option<Duration>) -> Result<bool> {
        let start = Instant::now();
        loop {
            if self.has_ended(name)? {
                return Ok(true);
            }
            let remaining = timeout
                .map(|timeout| timeout.saturating_sub(start.elapsed()))
                .unwrap_or(Duration::from_millis(100));
            if remaining.is_zero() {
                return Ok(false);
            }
            thread::sleep(remaining.min(Duration::from_millis(100)));
        }
    }

    fn delete_runtime(&self, name: &str) -> Result<()> {
        let output = self.runtime()?.args(["delete", name]).output()?;
        if !output.status.success() {
            bail!(
                "release runtime state for {name}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.remove_container(name, false, false)
    }

    /// Removes a container and, with `volumes`, the anonymous volumes that
    /// no other container uses.
    pub fn remove_container(&self, name: &str, force: bool, volumes: bool) -> Result<()> {
        let _store_lock = self.lock()?;
        let record = self.resolve_container(name)?;
        let key = &record.key;
        if force
            && matches!(
                self.state(key)?["status"].as_str(),
                Some("running" | "paused")
            )
        {
            supervision::mark_stopped(&self.bundle(key)?)?;
            self.signal(key, "KILL")?;
            ensure!(
                self.wait_stopped(key, Some(Duration::from_secs(3)))?,
                "container {name} did not stop"
            );
            // What records the end needs the container's folder.
            self.await_recorded_end(key);
        }
        self.record_removed_exit(key, &record.id)?;
        self.remove_locked(key, force)?;
        self.container_event(&record, "destroy", &[]);
        if volumes {
            let users = self.volume_users()?;
            for name in record.mounts.iter().filter_map(|m| m.name.as_deref()) {
                if !users.contains_key(name)
                    && self.volume(name)?.is_some_and(|volume| volume.anonymous())
                {
                    self.remove_volume_locked(name)?;
                }
            }
        }
        Ok(())
    }

    fn remove_locked(&self, name: &str, wait: bool) -> Result<()> {
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        if wait {
            wait_operation_lock(&lock)?;
        } else {
            FileExt::try_lock_exclusive(&lock).map_err(|_| anyhow!("container {name} is busy"))?;
        }
        if self.root.join("runtime").join(name).exists() {
            ensure!(
                self.state(name)?["status"] == "stopped",
                "stop container {name} before removing it"
            );
            self.delete_runtime(name)?;
        }
        // Other commands may still write into the folder, as `stop` does. Once
        // it has moved, they find no container.
        let removed = tempfile::Builder::new()
            .prefix(".removed-")
            .tempdir_in(&self.root)?;
        let moved = removed.path().join(name);
        fs::rename(&bundle, &moved)?;
        if let Err(error) = cleanup::remove_tree(&moved) {
            // Keep what is left, so that `rm` can try again.
            let _ = fs::rename(&moved, &bundle);
            return Err(error);
        }
        Ok(())
    }
}

/// Whether the container has a network namespace, and not the host's.
pub(crate) fn own_network(spec: &Value) -> bool {
    spec["linux"]["namespaces"]
        .as_array()
        .is_some_and(|all| all.iter().any(|namespace| namespace["type"] == "network"))
}

fn open_operation_lock(bundle: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(bundle.join("operation.lock"))?)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(File::create(path)?, value)?;
    Ok(())
}

fn wait_operation_lock(lock: &File) -> Result<()> {
    let began = Instant::now();
    loop {
        match FileExt::try_lock_exclusive(lock) {
            Ok(()) => return Ok(()),
            Err(error)
                if error.kind() == ErrorKind::WouldBlock
                    && began.elapsed() < Duration::from_secs(3) =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(error).context("wait for previous container operation");
            }
        }
    }
}

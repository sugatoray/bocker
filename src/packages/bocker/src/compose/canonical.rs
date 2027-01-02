//! The form in which `compose config` prints a project: that of Docker
//! Compose, with each setting in its long form and nothing that isn't set.
//!
//! It works on the document and not on the types of the other modules. So
//! their fields, and the hash of a service's settings, don't depend on what
//! is printed, and a file whose variables are kept can be printed too.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use serde_yaml_ng::{Mapping, Value};

use super::{
    interpolate::key_text,
    model::{Port, bind_source},
    resources::grant_target,
    settings::mode,
};
use crate::{containers::runtime_options, image::config::duration_nanos};

/// What to change.
pub struct Form<'a> {
    /// The full path of a path in the file. None keeps the paths.
    pub path: Option<&'a dyn Fn(&str) -> String>,
    /// Fill in names and defaults.
    pub normalize: bool,
    /// Variables are still in the values.
    pub raw: bool,
}

/// `path` without `.` and `..`.
pub fn clean(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            part => clean.push(part),
        }
    }
    clean
}

/// Whether it stands for a setting that isn't set.
fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(set) => !set,
        Value::String(text) => text.is_empty(),
        Value::Sequence(items) => items.is_empty(),
        Value::Mapping(fields) => fields.is_empty(),
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::Tagged(_) => false,
    }
}

/// The fields of a mapping, those of `first` before the others, which are in
/// order of their names.
fn sorted(fields: Mapping, first: &[&str]) -> Mapping {
    let mut fields: Vec<(Value, Value)> = fields.into_iter().collect();
    fields.sort_by_key(|(name, _)| {
        let name = key_text(name);
        let place = first.iter().position(|field| *field == name);
        (place.unwrap_or(first.len()), name)
    });
    fields.into_iter().collect()
}

fn mapping<const N: usize>(fields: [(&str, Value); N]) -> Mapping {
    fields
        .into_iter()
        .map(|(name, value)| (name.into(), value))
        .collect()
}

/// A single value as text.
fn text(value: &mut Value) {
    if matches!(value, Value::Number(_) | Value::Bool(_)) {
        *value = key_text(value).into();
    }
}

fn texts(value: &mut Value) {
    for item in value.as_sequence_mut().into_iter().flatten() {
        text(item);
    }
}

/// A list, also if there is one value alone.
fn list(value: &mut Value) {
    if !matches!(value, Value::Sequence(_) | Value::Null) {
        *value = Value::Sequence(vec![value.take()]);
    }
}

/// The words of a command that is one text.
fn words(value: &mut Value) {
    if let Some(words) = value
        .as_str()
        .and_then(|text| shell_words::split(text).ok())
    {
        *value = words
            .into_iter()
            .map(Value::from)
            .collect::<Vec<_>>()
            .into();
    }
}

trait Take {
    fn take(&mut self) -> Value;
}

impl Take for Value {
    fn take(&mut self) -> Value {
        std::mem::replace(self, Value::Null)
    }
}

/// Names with values, as a sorted mapping with text values. One without a
/// value has `missing`.
fn pairs(value: &mut Value, missing: &Value) {
    let entries: BTreeMap<String, Value> = match value.take() {
        Value::Mapping(entries) => entries
            .into_iter()
            .map(|(name, mut value)| {
                text(&mut value);
                let value = if value.is_null() {
                    missing.clone()
                } else {
                    value
                };
                (key_text(&name), value)
            })
            .collect(),
        Value::Sequence(entries) => entries
            .iter()
            .map(|entry| {
                let entry = key_text(entry);
                match entry.split_once('=') {
                    Some((name, value)) => (name.to_owned(), value.into()),
                    None => (entry, missing.clone()),
                }
            })
            .collect(),
        _ => return,
    };
    *value = Value::Mapping(
        entries
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect(),
    );
}

/// A list of names as a mapping with a default value for each.
fn named(value: &mut Value, default: &Value) {
    if let Value::Sequence(names) = value {
        let names = names.iter().map(|name| (name.clone(), default.clone()));
        *value = Value::Mapping(names.collect());
    }
}

fn size(value: &mut Value) {
    text(value);
    if let Some(bytes) = value
        .as_str()
        .and_then(|text| runtime_options::size(text).ok())
    {
        *value = bytes.to_string().into();
    }
}

fn number(value: &mut Value) {
    if let Some(text) = value.as_str() {
        if let Ok(whole) = text.parse::<i64>() {
            *value = whole.into();
        } else if let Ok(number) = text.parse::<f64>() {
            *value = number.into();
        }
    }
    if let Some(number) = value.as_f64().filter(|number| number.fract() == 0.0) {
        *value = (number as i64).into();
    }
}

/// As Go prints a duration, such as `1m30s` or `1.5s`.
fn duration(value: &mut Value) {
    let nanos = value.as_str().and_then(|text| duration_nanos(text).ok());
    let Some(nanos) = nanos else { return };
    let decimal = |unit: u64, name: &str| {
        let fraction = format!("{:0width$}", nanos % unit, width = unit.ilog10() as usize);
        let fraction = fraction.trim_end_matches('0');
        let whole = nanos / unit % if unit == 1_000_000_000 { 60 } else { u64::MAX };
        match fraction {
            "" => format!("{whole}{name}"),
            fraction => format!("{whole}.{fraction}{name}"),
        }
    };
    let (hours, minutes) = (nanos / 3_600_000_000_000, nanos / 60_000_000_000 % 60);
    *value = match nanos {
        0 => "0s".into(),
        1..1_000 => format!("{nanos}ns"),
        1_000..1_000_000 => decimal(1_000, "µs"),
        1_000_000..1_000_000_000 => decimal(1_000_000, "ms"),
        _ if hours > 0 => format!("{hours}h{minutes}m{}", decimal(1_000_000_000, "s")),
        _ if minutes > 0 => format!("{minutes}m{}", decimal(1_000_000_000, "s")),
        _ => decimal(1_000_000_000, "s"),
    }
    .into();
}

/// A mode of a file, in octal.
fn octal(value: &mut Value) {
    if let Ok(bits) = mode(value, "mode") {
        *value = format!("{bits:04o}").into();
    }
}

fn change(fields: &mut Mapping, name: &str, change: impl FnOnce(&mut Value)) {
    if let Some(value) = fields.get_mut(name) {
        change(value);
    }
}

fn hosts(value: &mut Value) {
    if let Value::Mapping(hosts) = value {
        let hosts = hosts.iter();
        *value = hosts
            .map(|(host, ip)| Value::from(format!("{}={}", key_text(host), key_text(ip))))
            .collect::<Vec<_>>()
            .into();
    } else {
        for host in value.as_sequence_mut().into_iter().flatten() {
            if let Some((name, ip)) = host.as_str().and_then(|text| text.split_once([':', '='])) {
                *host = format!("{name}={ip}").into();
            }
        }
    }
}

/// The entries of `ports`, one for each pair of ports.
fn ports(value: &mut Value) {
    let Value::Sequence(entries) = value.take() else {
        return;
    };
    let ports = entries.into_iter().flat_map(|entry| {
        let fields = match &entry {
            Value::Mapping(port) => Some(vec![port.clone()]),
            port => short_port(&key_text(port)),
        };
        let Some(fields) = fields else {
            return vec![entry];
        };
        let complete = |mut port: Mapping| {
            change(&mut port, "published", text);
            port.entry("mode".into()).or_insert("ingress".into());
            port.entry("protocol".into()).or_insert("tcp".into());
            port.retain(|_, value| !blank(value));
            let order = ["name", "mode", "host_ip", "target", "published", "protocol"];
            Value::Mapping(sorted(port, &order))
        };
        fields.into_iter().map(complete).collect()
    });
    *value = ports.collect::<Vec<_>>().into();
}

/// The long form of `[[HOST:]PUBLISHED:]TARGET[/PROTOCOL]`.
fn short_port(port: &str) -> Option<Vec<Mapping>> {
    Port::Short(port.to_owned()).publish().ok()?;
    let (ports, protocol) = port.split_once('/').unwrap_or((port, "tcp"));
    let mut parts = ports.rsplitn(3, ':');
    let range = |text: &str| -> Option<(u16, u16)> {
        let (first, last) = text.split_once('-').unwrap_or((text, text));
        Some((first.parse().ok()?, last.parse().ok()?))
    };
    let (first, last) = range(parts.next()?)?;
    let published = parts.next().filter(|text| !text.is_empty());
    let host = parts.next().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let targets = (first..=last).enumerate().map(|(index, target)| {
        let published = match published {
            // One of the range is free for the one target.
            Some(ports) if first == last => ports.to_owned(),
            Some(ports) => range(ports)
                .map(|(start, _)| (start as usize + index).to_string())
                .unwrap_or_default(),
            None => String::new(),
        };
        mapping([
            ("host_ip", host.into()),
            ("target", target.into()),
            ("published", published.into()),
            ("protocol", protocol.to_ascii_lowercase().into()),
        ])
    });
    Some(targets.collect())
}

/// The long form of `[SOURCE:]TARGET[:OPTIONS]`.
fn short_mount(mount: &str) -> Mapping {
    let mut parts = mount.splitn(3, ':');
    let first = parts.next().unwrap_or_default();
    let Some(target) = parts.next() else {
        return mapping([
            ("type", "volume".into()),
            ("target", first.into()),
            ("volume", Mapping::new().into()),
        ]);
    };
    let kind = if bind_source(first) { "bind" } else { "volume" };
    let mut long = mapping([
        ("type", kind.into()),
        ("source", first.into()),
        ("target", target.into()),
    ]);
    let mut options = Mapping::new();
    for option in parts.next().unwrap_or_default().split(',') {
        match option {
            "ro" => {
                long.insert("read_only".into(), true.into());
            }
            "z" | "Z" if kind == "bind" => {
                options.insert("selinux".into(), option.into());
            }
            "nocopy" if kind == "volume" => {
                options.insert("nocopy".into(), true.into());
            }
            "shared" | "rshared" | "slave" | "rslave" | "private" | "rprivate" => {
                options.insert("propagation".into(), option.into());
            }
            _ => {}
        }
    }
    long.insert(kind.into(), options.into());
    long
}

fn healthcheck(check: &mut Mapping) {
    change(check, "test", |test| {
        if let Value::String(command) = test {
            *test = vec![Value::from("CMD-SHELL"), command.as_str().into()].into();
        }
    });
    for field in ["interval", "timeout", "start_period", "start_interval"] {
        change(check, field, duration);
    }
    check.retain(|_, value| !blank(value));
}

fn dependencies(value: &mut Value) {
    named(value, &Value::Null);
    for (_, options) in value.as_mapping_mut().into_iter().flatten() {
        if options.is_null() {
            *options = Mapping::new().into();
        }
        if let Value::Mapping(options) = options {
            options
                .entry("condition".into())
                .or_insert("service_started".into());
            options.entry("required".into()).or_insert(true.into());
            options.retain(|name, value| name == "required" || !blank(value));
            *options = sorted(std::mem::take(options), &["condition"]);
        }
    }
}

fn deploy(deploy: &mut Mapping) {
    change(deploy, "labels", |labels| pairs(labels, &"".into()));
    change(deploy, "resources", |resources| {
        for (_, amounts) in resources.as_mapping_mut().into_iter().flatten() {
            if let Value::Mapping(amounts) = amounts {
                change(amounts, "cpus", number);
                change(amounts, "memory", size);
            }
        }
    });
    change(deploy, "restart_policy", |policy| {
        if let Value::Mapping(policy) = policy {
            change(policy, "delay", duration);
            change(policy, "window", duration);
        }
    });
}

/// The settings of a service that get their long form also if variables stay.
const RAW: [&str; 11] = [
    "build",
    "configs",
    "depends_on",
    "devices",
    "env_file",
    "label_file",
    "networks",
    "ports",
    "secrets",
    "volumes",
    "expose",
];

impl Form<'_> {
    fn file(&self, path: &mut Value) {
        if let (Some(full), Some(text)) = (self.path, path.as_str()) {
            *path = full(text).into();
        }
    }

    /// Whether the short form of a value can't be read, because variables in
    /// it may have any of its parts.
    fn unclear(&self, value: &Value) -> bool {
        self.raw && value.as_str().is_some_and(|text| text.contains('$'))
    }

    fn mount(&self, mount: &mut Value) {
        if self.unclear(mount) {
            return;
        }
        if let Value::String(short) = mount {
            *mount = short_mount(short).into();
        }
        let Value::Mapping(fields) = mount else {
            return;
        };
        if fields.get("type").is_some_and(|kind| kind == "bind") {
            change(fields, "source", |source| self.file(source));
        }
        change(fields, "target", |target| {
            if let Some(text) = target.as_str().filter(|text| text.len() > 1) {
                *target = text.trim_end_matches('/').into();
            }
        });
        for kind in ["bind", "volume", "tmpfs"] {
            if let Some(Value::Mapping(options)) = fields.get_mut(kind) {
                change(options, "size", size);
                change(options, "labels", |labels| pairs(labels, &"".into()));
                options.retain(|name, value| match name.as_str() {
                    // It is the default.
                    Some("create_host_path") => *value != true,
                    _ => !blank(value),
                });
            }
        }
        fields.retain(|name, value| {
            matches!(name.as_str(), Some("bind" | "volume" | "tmpfs")) || !blank(value)
        });
        let order = ["type", "source", "target", "read_only", "consistency"];
        *fields = sorted(std::mem::take(fields), &order);
    }

    /// The uses of secrets or configs. `folder` says whether they have a
    /// place in a container.
    fn grants(value: &mut Value, folder: bool) {
        for grant in value.as_sequence_mut().into_iter().flatten() {
            if let Value::String(source) = grant {
                *grant = mapping([("source", source.as_str().into())]).into();
            }
            let Value::Mapping(grant) = grant else {
                continue;
            };
            if folder && grant.get("target").is_none_or(blank) {
                let source = grant.get("source").map(key_text).unwrap_or_default();
                grant.insert("target".into(), grant_target(false, &source, None).into());
            }
            for field in ["uid", "gid"] {
                change(grant, field, text);
            }
            change(grant, "mode", octal);
            grant.retain(|_, value| !blank(value));
            let order = ["source", "target", "uid", "gid", "mode"];
            *grant = sorted(std::mem::take(grant), &order);
        }
    }

    fn build(&self, build: &mut Value) {
        if let Value::String(context) = build {
            *build = mapping([("context", context.as_str().into())]).into();
        }
        let Value::Mapping(fields) = build else {
            return;
        };
        fields.entry("context".into()).or_insert(".".into());
        for (name, value) in fields.iter_mut() {
            match name.as_str().unwrap_or_default() {
                "context" => self.file(value),
                _ if self.raw && !matches!(name.as_str(), Some("ssh" | "secrets")) => {}
                "args" => pairs(value, &Value::Null),
                "labels" => pairs(value, &"".into()),
                "ssh" => self.sockets(value),
                "secrets" => Self::grants(value, false),
                "extra_hosts" => hosts(value),
                "shm_size" => size(value),
                "no_cache_filter" | "cache_from" | "cache_to" | "tags" => list(value),
                _ => {}
            }
        }
        fields.retain(|_, value| !blank(value));
        if self.normalize && !fields.contains_key("dockerfile_inline") {
            let dockerfile = fields.entry("dockerfile".into());
            dockerfile.or_insert("Dockerfile".into());
        }
        let order = ["context", "dockerfile", "dockerfile_inline", "args"];
        *fields = sorted(std::mem::take(fields), &order);
    }

    fn sockets(&self, value: &mut Value) {
        pairs(value, &Value::Null);
        let Value::Mapping(agents) = value else {
            return;
        };
        let agents = agents.iter_mut().map(|(name, socket)| {
            if blank(socket) {
                return name.clone();
            }
            self.file(socket);
            format!("{}={}", key_text(name), key_text(socket)).into()
        });
        *value = agents.collect::<Vec<_>>().into();
    }

    fn env_files(&self, value: &mut Value) {
        list(value);
        for file in value.as_sequence_mut().into_iter().flatten() {
            if let Value::String(path) = file {
                *file = mapping([("path", path.as_str().into())]).into();
            }
            if let Value::Mapping(file) = file {
                change(file, "path", |path| self.file(path));
                file.retain(|name, value| name != "required" || *value == false);
            }
        }
    }

    fn develop(&self, develop: &mut Value) {
        let rules = develop.get_mut("watch").and_then(Value::as_sequence_mut);
        for rule in rules.into_iter().flatten() {
            let Value::Mapping(fields) = rule else {
                continue;
            };
            change(fields, "path", |path| self.file(path));
            change(fields, "include", list);
            change(fields, "ignore", list);
            if let Some(Value::Mapping(hook)) = fields.get_mut("exec") {
                change(hook, "command", words);
                change(hook, "user", text);
                change(hook, "environment", |given| pairs(given, &Value::Null));
                hook.retain(|_, value| !blank(value));
            }
            fields.retain(|_, value| !blank(value));
            let order = ["path", "action", "target", "exec", "include", "ignore"];
            *fields = sorted(std::mem::take(fields), &order);
        }
    }

    /// A service.
    pub fn service(&self, fields: &mut Mapping) {
        for (name, value) in fields.iter_mut() {
            let name = name.as_str().unwrap_or_default();
            if self.raw && !RAW.contains(&name) {
                continue;
            }
            match name {
                "command" | "entrypoint" => words(value),
                "develop" => self.develop(value),
                "build" => self.build(value),
                "environment" => pairs(value, &Value::Null),
                "env_file" => self.env_files(value),
                "label_file" => {
                    list(value);
                    for file in value.as_sequence_mut().into_iter().flatten() {
                        self.file(file);
                    }
                }
                "labels" | "annotations" | "sysctls" => pairs(value, &"".into()),
                "dns" | "dns_search" | "tmpfs" => list(value),
                "expose" | "group_add" => texts(value),
                "extra_hosts" => hosts(value),
                "ports" => ports(value),
                "volumes" => {
                    for mount in value.as_sequence_mut().into_iter().flatten() {
                        self.mount(mount);
                    }
                }
                "secrets" => Self::grants(value, true),
                "configs" => Self::grants(value, false),
                "devices" => {
                    for device in value.as_sequence_mut().into_iter().flatten() {
                        if !self.unclear(device) {
                            long_device(device);
                        }
                    }
                }
                "depends_on" => dependencies(value),
                "networks" => named(value, &Value::Null),
                "mem_limit" | "mem_reservation" | "memswap_limit" | "shm_size" => {
                    size(value);
                    if *value == "0" {
                        *value = Value::Null;
                    }
                }
                "image" | "user" | "hostname" | "domainname" | "container_name" | "working_dir"
                | "cpuset" => text(value),
                "cpus" => number(value),
                "stop_grace_period" => duration(value),
                "healthcheck" => {
                    if let Value::Mapping(check) = value {
                        healthcheck(check);
                    }
                }
                "logging" => {
                    if let Value::Mapping(logging) = value {
                        change(logging, "options", |options| pairs(options, &"".into()));
                    }
                }
                "deploy" => {
                    if let Value::Mapping(fields) = value {
                        deploy(fields);
                    }
                }
                _ => {}
            }
        }
        fields.retain(|name, value| match name.as_str() {
            _ if self.raw => true,
            // They replace those of the image.
            Some("command" | "entrypoint") => !value.is_null(),
            Some("init") => !value.is_null(),
            _ => !blank(value),
        });
        if self.normalize
            && !fields.contains_key("networks")
            && !fields.contains_key("network_mode")
        {
            let default = mapping([("default", Value::Null)]);
            fields.insert("networks".into(), default.into());
        }
        *fields = sorted(std::mem::take(fields), &[]);
    }

    /// A network, volume, secret or config of `project`.
    pub fn resource(&self, project: &str, key: &str, value: &mut Value) {
        if value.is_null() {
            *value = Mapping::new().into();
        }
        let Value::Mapping(fields) = value else {
            return;
        };
        if let Some(Value::Mapping(external)) = fields.get_mut("external") {
            let name = external.shift_remove("name");
            fields.insert("external".into(), true.into());
            if let Some(name) = name {
                fields.entry("name".into()).or_insert(name);
            }
        }
        change(fields, "labels", |labels| pairs(labels, &"".into()));
        change(fields, "driver_opts", |options| pairs(options, &"".into()));
        change(fields, "file", |file| self.file(file));
        fields.retain(|name, value| {
            matches!(name.as_str(), Some("enable_ipv4" | "enable_ipv6")) || !blank(value)
        });
        if self.normalize {
            let external = fields.get("external").is_some();
            fields.entry("name".into()).or_insert_with(|| {
                if external {
                    key.into()
                } else {
                    format!("{project}_{key}").into()
                }
            });
        }
        *fields = sorted(std::mem::take(fields), &["name"]);
    }
}

fn long_device(device: &mut Value) {
    if let Value::String(short) = device {
        let mut parts = short.splitn(3, ':');
        let source = parts.next().unwrap_or_default();
        let fields = mapping([
            ("source", source.into()),
            ("target", parts.next().unwrap_or(source).into()),
            ("permissions", parts.next().unwrap_or("rwm").into()),
        ]);
        *device = fields.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_those_of_go() {
        for (given, expected) in [
            ("90s", "1m30s"),
            ("1h", "1h0m0s"),
            ("1h30m", "1h30m0s"),
            ("1500ms", "1.5s"),
            ("61.25s", "1m1.25s"),
            ("100ms", "100ms"),
            ("1.5ms", "1.5ms"),
            ("2us", "2µs"),
            ("5ns", "5ns"),
            ("0s", "0s"),
            ("later", "later"),
        ] {
            let mut value = given.into();
            duration(&mut value);
            assert_eq!(value, expected, "{given}");
        }
    }

    #[test]
    fn numbers_are_whole_if_they_can_be() {
        for (given, expected) in [
            (Value::from("0.5"), Value::from(0.5)),
            ("2".into(), 2.into()),
            (1.0.into(), 1.into()),
            ("$CPUS".into(), "$CPUS".into()),
        ] {
            let mut value = given;
            number(&mut value);
            assert_eq!(value, expected);
        }
    }
}

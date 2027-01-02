//! Several Compose files as one: later files change what earlier ones say,
//! by the rules of Docker Compose. The tags `!reset` and `!override` remove
//! or replace a value of the earlier files instead of merging with it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, mem,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde_yaml_ng::{Mapping, Value, value::TaggedValue};

use super::{
    extensions,
    interpolate::{self, key_text},
    resources::grant_target,
    settings::merge_logging,
    variables::Variables,
};

const FILES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];
const OVERRIDES: [&str; 4] = [
    "compose.override.yml",
    "compose.override.yaml",
    "docker-compose.override.yml",
    "docker-compose.override.yaml",
];

/// The Compose file of the nearest folder that has one, from `directory`
/// upwards, and the override file beside it.
/// There is no Compose file here.
#[derive(Debug)]
pub struct NoFile;

impl std::fmt::Display for NoFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no Compose file found")
    }
}

impl std::error::Error for NoFile {}

pub fn default_files(directory: &Path) -> Result<Vec<PathBuf>> {
    for directory in directory.ancestors() {
        if let Some(file) = first_file(directory, FILES) {
            return Ok(std::iter::once(file)
                .chain(first_file(directory, OVERRIDES))
                .collect());
        }
    }
    Err(NoFile.into())
}

fn first_file(directory: &Path, names: [&str; 4]) -> Option<PathBuf> {
    let mut found = names.iter().filter(|name| directory.join(name).is_file());
    let file = found.next()?;
    let others: Vec<&str> = found.copied().collect();
    if !others.is_empty() {
        eprintln!(
            "bocker: warning: using {file}, and not {} beside it",
            others.join(", ")
        );
    }
    Some(directory.join(file))
}

/// One Compose file.
pub struct Source {
    pub path: PathBuf,
    pub text: String,
    pub document: Value,
    /// Where a tag makes the values of earlier files go away.
    dropped: Vec<Vec<Value>>,
}

impl Source {
    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(path, text).with_context(|| path.display().to_string())
    }

    fn parse(path: &Path, text: String) -> Result<Self> {
        let mut document = serde_yaml_ng::from_str(&text)?;
        let mut dropped = Vec::new();
        if !untag(&mut document, &mut Vec::new(), &mut dropped) {
            bail!("!reset cannot be set on the whole file");
        }
        extensions::merge(&mut document, &mut Vec::new())?;
        Ok(Self {
            path: path.to_owned(),
            text,
            document,
            dropped,
        })
    }

    pub fn interpolate(&mut self, variables: &Variables) -> Result<()> {
        if !variables.raw {
            interpolate::tree(&mut self.document, &mut Vec::new(), variables)
                .with_context(|| self.path.display().to_string())?;
        }
        extensions::drop_fields(&mut self.document);
        Ok(())
    }

    /// This file merged over the ones before it.
    pub fn over(&self, mut base: Value) -> Result<Value> {
        for path in &self.dropped {
            remove(&mut base, path);
        }
        documents(base, self.document.clone()).with_context(|| self.path.display().to_string())
    }

    /// The service `name` of this file merged over the one that it extends.
    pub fn over_service(&self, name: &Value, base: Value, service: Value) -> Result<Value> {
        let document = |service| {
            let services = Mapping::from_iter([(name.clone(), service)]);
            Value::Mapping(Mapping::from_iter([(
                "services".into(),
                Value::Mapping(services),
            )]))
        };
        let mut base = document(base);
        // A tag on the whole service is about other files.
        for path in self.dropped.iter().filter(|path| path.len() > 2) {
            remove(&mut base, path);
        }
        let mut merged =
            documents(base, document(service)).with_context(|| self.path.display().to_string())?;
        Ok(mem::take(&mut merged["services"][name]))
    }
}

/// Included files as one.
pub fn documents(base: Value, over: Value) -> Result<Value> {
    let mut merged = merge(base, over, &mut Vec::new())?;
    unique(&mut merged, &mut Vec::new());
    Ok(merged)
}

/// Takes the `!reset` and `!override` tags out of a tree and notes where they
/// were. False if the value itself is to be removed.
fn untag(value: &mut Value, path: &mut Vec<Value>, dropped: &mut Vec<Vec<Value>>) -> bool {
    if let Value::Tagged(tagged) = value {
        let reset = tagged.tag == "!reset";
        if reset || tagged.tag == "!override" {
            dropped.push(path.clone());
            *value = mem::take(&mut tagged.value);
        }
        if reset {
            return false;
        }
    }
    match value {
        Value::Mapping(entries) => entries.retain(|key, item| {
            // A merge key's fields belong to the mapping that has it.
            let merge_key = key.as_str() == Some("<<");
            if !merge_key {
                path.push(key.clone());
            }
            let keep = untag(item, path, dropped);
            if !merge_key {
                path.pop();
            }
            keep
        }),
        Value::Sequence(items) => {
            // No path leads into a list, so a tag there affects its own file.
            path.push(Value::Null);
            items.retain_mut(|item| untag(item, path, dropped));
            path.pop();
        }
        Value::Tagged(tagged) => {
            let TaggedValue { value, .. } = tagged.as_mut();
            return untag(value, path, dropped);
        }
        _ => {}
    }
    true
}

/// Removes the value at `path`, if there is one.
fn remove(document: &mut Value, path: &[Value]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut value = document;
    for (depth, key) in parents.iter().enumerate() {
        let Some(next) = value.as_mapping_mut().and_then(|map| map.get_mut(key)) else {
            return;
        };
        value = next;
        // A short form stands for a mapping, whose fields can go too.
        if let [Value::String(section), _, Value::String(field)] = &path[..=depth]
            && section == "services"
            && !value.is_null()
            && let Some(map) = long_form(field, value)
        {
            *value = Value::Mapping(map);
        }
    }
    if let Value::Mapping(map) = value {
        map.shift_remove(last);
    }
}

/// The mapping that the short form of a service's field stands for. None if
/// the field or its value has no such form.
fn long_form(field: &str, value: &Value) -> Option<Mapping> {
    let options = match field {
        "build" => {
            return match value {
                Value::Mapping(map) => Some(map.clone()),
                Value::String(_) => Some(Mapping::from_iter([("context".into(), value.clone())])),
                _ => None,
            };
        }
        "depends_on" => Value::Mapping(Mapping::from_iter([
            ("condition".into(), "service_started".into()),
            ("required".into(), true.into()),
        ])),
        "networks" => Value::Null,
        _ => return None,
    };
    match value {
        Value::Mapping(map) => Some(map.clone()),
        Value::Sequence(names) => names
            .iter()
            .map(|name| name.is_string().then(|| (name.clone(), options.clone())))
            .collect(),
        _ => None,
    }
}

fn merge(base: Value, over: Value, path: &mut Vec<String>) -> Result<Value> {
    let place: Vec<&str> = path.iter().map(String::as_str).collect();
    if let ["services", _, "command" | "entrypoint"] | ["services", _, "healthcheck", "test"] =
        place[..]
    {
        return Ok(over);
    }
    if over.is_null() {
        return Ok(base);
    }
    if base.is_null() {
        return Ok(over);
    }
    match place[..] {
        ["services", _, field @ ("build" | "depends_on" | "networks")] => {
            let (Some(base), Some(over)) = (long_form(field, &base), long_form(field, &over))
            else {
                return cannot_override(path);
            };
            return merge_mappings(base, over, path);
        }
        // `unique` settles which entry of each name, path or port stays.
        // One number, or a soft and a hard one.
        ["services", _, "ulimits", _] | ["services", _, "build", "ulimits", _]
            if base.is_mapping() != over.is_mapping() =>
        {
            return Ok(over);
        }
        ["services", _, "environment" | "env_file"] | ["services", _, "build", "args" | "ssh"] => {
            let mut entries = list(base, path)?;
            entries.extend(list(over, path)?);
            return Ok(Value::Sequence(entries));
        }
        ["networks" | "volumes" | "secrets" | "configs", _, "labels"]
        | ["services", _, "labels" | "annotations" | "sysctls"]
        | ["services", _, "deploy" | "build", "labels"] => {
            let mut entries = list(base, path)?;
            entries.extend(list(over, path)?);
            let labels = entries.iter().map(|entry| {
                let entry = key_text(entry);
                let (name, value) = entry.split_once('=').unwrap_or((&entry, ""));
                (name.into(), value.into())
            });
            return Ok(Value::Mapping(labels.collect()));
        }
        [
            "services",
            _,
            "dns" | "dns_opt" | "dns_search" | "extra_hosts" | "tmpfs" | "label_file",
        ]
        | ["services", _, "build", "extra_hosts"] => {
            return Ok(append(list(base, path)?, list(over, path)?));
        }
        _ => {}
    }
    let keyed = matches!(
        place[..],
        [
            "services",
            _,
            "ports" | "volumes" | "devices" | "secrets" | "configs"
        ]
    );
    match (base, over) {
        (Value::Mapping(mut base), Value::Mapping(over))
            if matches!(place[..], ["services", _, "logging"]) =>
        {
            merge_logging(&mut base, &over);
            merge_mappings(base, over, path)
        }
        (Value::Mapping(base), Value::Mapping(over)) => merge_mappings(base, over, path),
        (Value::Sequence(base), Value::Sequence(over))
            if matches!(place[..], ["networks", _, "ipam", "config"]) =>
        {
            merge_subnets(base, over, path)
        }
        (Value::Sequence(mut base), Value::Sequence(over)) if keyed => {
            base.extend(over);
            Ok(Value::Sequence(base))
        }
        (Value::Sequence(base), Value::Sequence(over)) => Ok(append(base, over)),
        (Value::Mapping(_) | Value::Sequence(_), _) => cannot_override(path),
        (_, over) => Ok(over),
    }
}

/// The entries of `ipam.config`, of which those with the same subnet are one.
fn merge_subnets(mut base: Vec<Value>, over: Vec<Value>, path: &mut Vec<String>) -> Result<Value> {
    for item in over {
        let subnet = item.get("subnet");
        match base.iter_mut().find(|entry| entry.get("subnet") == subnet) {
            Some(entry) => *entry = merge(mem::take(entry), item, path)?,
            None => base.push(item),
        }
    }
    Ok(Value::Sequence(base))
}

fn cannot_override<T>(path: &[String]) -> Result<T> {
    if path.is_empty() {
        bail!("cannot override the project: the file must be a mapping");
    }
    bail!("cannot override {}", path.join("."))
}

fn merge_mappings(mut base: Mapping, over: Mapping, path: &mut Vec<String>) -> Result<Value> {
    for (key, item) in over {
        match base.get_mut(&key) {
            Some(current) => {
                path.push(key_text(&key));
                *current = merge(mem::take(current), item, path)?;
                path.pop();
            }
            None => {
                base.insert(key, item);
            }
        }
    }
    Ok(Value::Mapping(base))
}

fn append(mut base: Vec<Value>, over: Vec<Value>) -> Value {
    for item in over {
        if !base.contains(&item) {
            base.push(item);
        }
    }
    Value::Sequence(base)
}

/// A field that may be one string or a mapping, as a list. A mapping's
/// entries become `KEY=VALUE`, or `KEY` for one without a value.
fn list(value: Value, path: &[String]) -> Result<Vec<Value>> {
    Ok(match value {
        Value::Sequence(items) => items,
        Value::String(_) => vec![value],
        Value::Mapping(entries) => {
            let mut items = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let key = key_text(&key);
                match value {
                    Value::Null => items.push(key.into()),
                    Value::Mapping(_) | Value::Sequence(_) | Value::Tagged(_) => {
                        bail!("{}.{key} needs a single value", path.join("."))
                    }
                    value => items.push(format!("{key}={}", key_text(&value)).into()),
                }
            }
            items
        }
        _ => return cannot_override(path),
    })
}

/// Drops the entries of a list that a later one redefines. The later one
/// takes the place of the first.
fn unique(value: &mut Value, path: &mut Vec<String>) {
    match value {
        Value::Mapping(entries) => {
            for (key, item) in entries.iter_mut() {
                path.push(key_text(key));
                unique(item, path);
                path.pop();
            }
        }
        Value::Sequence(items) => {
            let place: Vec<&str> = path.iter().map(String::as_str).collect();
            let identity: fn(&Value) -> Option<String> = match place[..] {
                ["services", _, "ports"] => return unique_ports(items),
                ["services", _, "volumes"] => mount_target,
                ["services", _, "devices"] => device_target,
                ["services", _, "secrets"] => |grant| granted(false, grant),
                ["services", _, "configs"] => |grant| granted(true, grant),
                ["services", _, "expose"] => |port| Some(key_text(port)),
                ["services", _, "env_file"] => |file| {
                    let path = file.get("path").unwrap_or(file);
                    path.as_str().map(str::to_owned)
                },
                [
                    "services",
                    _,
                    "environment" | "cap_add" | "cap_drop" | "dns" | "dns_opt" | "dns_search"
                    | "profiles",
                ]
                | ["services", _, "networks", _, "aliases"]
                | ["services", _, "build", "args" | "ssh"] => |item| {
                    let text = item.as_str()?;
                    Some(text.split_once('=').map_or(text, |(key, _)| key).to_owned())
                },
                _ => return,
            };
            let keyed = items.drain(..).map(|item| (identity(&item), item));
            *items = last_by_key(keyed.collect());
        }
        _ => {}
    }
}

/// The last value of each key, where the key came first. Values without a key
/// all stay.
fn last_by_key(entries: Vec<(Option<String>, Value)>) -> Vec<Value> {
    let mut places = BTreeMap::new();
    let mut items = Vec::with_capacity(entries.len());
    for (key, item) in entries {
        if let Some(key) = key {
            if let Some(&place) = places.get(&key) {
                items[place] = item;
                continue;
            }
            places.insert(key, items.len());
        }
        items.push(item);
    }
    items
}

/// The path in the container of a `volumes` entry.
fn mount_target(mount: &Value) -> Option<String> {
    let target = match mount {
        Value::String(text) => text.split(':').nth(1).unwrap_or(text),
        _ => mount.get("target")?.as_str()?,
    };
    let mut clean = PathBuf::new();
    for part in Path::new(target).components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            part => clean.push(part),
        }
    }
    Some(clean.display().to_string())
}

/// The path in the container of a secret or config.
fn granted(config: bool, grant: &Value) -> Option<String> {
    let source = grant.get("source").unwrap_or(grant).as_str()?;
    let target = grant.get("target").and_then(Value::as_str);
    Some(grant_target(config, source, target))
}

/// The path in the container of a `devices` entry.
fn device_target(device: &Value) -> Option<String> {
    let Value::String(text) = device else {
        let target = device.get("target").or_else(|| device.get("source"))?;
        return Some(target.as_str()?.to_owned());
    };
    let mut parts = text.split(':');
    let host = parts.next()?;
    let target = parts.next().filter(|target| target.starts_with('/'));
    Some(target.unwrap_or(host).to_owned())
}

/// Ranges stay as they are written, unless a port in one is published again.
fn unique_ports(items: &mut Vec<Value>) {
    let ports: Vec<_> = items.iter().flat_map(single_ports).collect();
    let mut seen = BTreeSet::new();
    if ports.iter().all(|(key, _)| seen.insert(key)) {
        return;
    }
    let ports = ports.into_iter().map(|(key, port)| (Some(key), port));
    *items = last_by_key(ports.collect());
}

/// The ports of a `ports` entry, each with what makes it the same as another
/// one: host address, host port, container port and protocol.
fn single_ports(port: &Value) -> Vec<(String, Value)> {
    let text = match port {
        Value::String(_) | Value::Number(_) => key_text(port),
        // Not a form that Bocker reads.
        _ => return vec![(format!("{port:?}"), port.clone())],
    };
    let (ports, protocol) = match text.rsplit_once('/') {
        Some((ports, protocol)) => (ports, protocol.to_ascii_lowercase()),
        None => (&text[..], "tcp".into()),
    };
    let mut fields = ports.rsplitn(3, ':');
    let target = fields.next().unwrap_or_default();
    let published = fields.next().unwrap_or_default();
    let host = fields.next();
    let key = |published: &str, target: &str| {
        let host = host.unwrap_or("0.0.0.0");
        format!("{host}:{published}:{target}/{protocol}")
    };
    let single = || vec![(key(published, target), port.clone())];
    let Some(targets) = range(target) else {
        return single();
    };
    let sources: Vec<String> = match range(published) {
        Some(sources) if sources.len() == targets.len() => {
            sources.map(|port| port.to_string()).collect()
        }
        None if published.is_empty() => vec![String::new(); targets.len()],
        _ => return single(),
    };
    targets
        .zip(sources)
        .map(|(target, published)| {
            let target = target.to_string();
            let port = match (host, &published[..]) {
                (Some(host), _) => format!("{host}:{published}:{target}/{protocol}"),
                (None, "") => format!("{target}/{protocol}"),
                (None, _) => format!("{published}:{target}/{protocol}"),
            };
            (key(&published, &target), port.into())
        })
        .collect()
}

/// `FIRST-LAST`, and None for a single port.
fn range(text: &str) -> Option<std::ops::Range<usize>> {
    let (first, last) = text.split_once('-')?;
    let (first, last): (u16, u16) = (first.parse().ok()?, last.parse().ok()?);
    (first <= last).then(|| first.into()..usize::from(last) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(files: &[&str]) -> Result<Value> {
        files.iter().try_fold(Value::Null, |base, text| {
            Source::parse(Path::new("FILE"), text.to_string())?.over(base)
        })
    }

    #[test]
    fn merges_the_fields_of_a_service_as_docker_does() {
        // Each expected value is what `docker compose config` makes of the
        // files, in the form in which Bocker keeps it.
        for (files, expected) in [
            // Scalars and mappings.
            (&["user: a", "user: b"][..], "user: b"),
            (&["user: a", "user:"], "user: a"),
            (&["user:", "user: a"], "user: a"),
            (
                &[
                    "healthcheck: { test: a, retries: 1 }",
                    "healthcheck: { retries: 2 }",
                ],
                "healthcheck: { test: a, retries: 2 }",
            ),
            // Replaced as a whole, even by nothing.
            (
                &[
                    "{ command: [a, b], entrypoint: a }",
                    "{ command: [c], entrypoint: [d] }",
                ],
                "{ command: [c], entrypoint: [d] }",
            ),
            (&["command: a", "command:"], "command:"),
            (
                &[
                    "healthcheck: { test: [CMD, a] }",
                    "healthcheck: { test: [CMD, b] }",
                ],
                "healthcheck: { test: [CMD, b] }",
            ),
            // Lists.
            (
                &[
                    "{ cap_add: [A, B], profiles: [p], security_opt: [l=1], group_add: [1, '2'] }",
                    "{ cap_add: [B, C], profiles: [q, p], security_opt: [l=1, l=2], group_add: ['1', '2'] }",
                ],
                "{ cap_add: [A, B, C], profiles: [p, q], security_opt: [l=1, l=2], group_add: [1, '2', '1'] }",
            ),
            (
                &[
                    "{ dns: 1.1.1.1, dns_search: [a, b], dns_opt: ['a:1'] }",
                    "{ dns: [2.2.2.2, 1.1.1.1], dns_search: c, dns_opt: ['a:2'] }",
                ],
                "{ dns: [1.1.1.1, 2.2.2.2], dns_search: [a, b, c], dns_opt: ['a:1', 'a:2'] }",
            ),
            (
                &[
                    "extra_hosts: { h: 1.1.1.1 }",
                    "extra_hosts: ['h=2.2.2.2', 'h=1.1.1.1']",
                ],
                "extra_hosts: ['h=1.1.1.1', 'h=2.2.2.2']",
            ),
            (
                &[
                    "env_file: a.env",
                    "env_file: [b.env, { path: a.env, required: false }, { path: c.env }]",
                ],
                "env_file: [{ path: a.env, required: false }, b.env, { path: c.env }]",
            ),
            // By name.
            (
                &[
                    "environment: { A: 1, B: x, C: true }",
                    "environment: [A=9=8, D, B]",
                ],
                "environment: [A=9=8, B, C=true, D]",
            ),
            (
                &[
                    "environment: [A=1, A=2, B=3]",
                    "environment: { B: , E: 1.5 }",
                ],
                "environment: [A=2, B, E=1.5]",
            ),
            // By path in the container.
            (
                &[
                    "volumes: ['v:/a/', './b:/b:ro', /c]",
                    "volumes: ['w:/a', './x:/d/../b', './c:/c', 'v:/e']",
                ],
                "volumes: ['w:/a', './x:/d/../b', './c:/c', 'v:/e']",
            ),
            // The last entry wins, also when the base has it already.
            (
                &["volumes: ['v:/a']", "volumes: ['w:/a', 'v:/a']"],
                "volumes: ['v:/a']",
            ),
            (
                &["ports: ['0.0.0.0:1:1']", "ports: ['1:1', '0.0.0.0:1:1']"],
                "ports: ['0.0.0.0:1:1']",
            ),
            // By address, ports and protocol.
            (
                &[
                    "ports: ['80', '1:1', '127.0.0.1:1:1', '5:5/udp', 90]",
                    "ports: ['80/tcp', '0.0.0.0:1:1', '5:5', '9:80', 90]",
                ],
                "ports: [80/tcp, '0.0.0.0:1:1', '127.0.0.1:1:1', '5:5/udp', 90, '5:5', '9:80']",
            ),
            (
                &["ports: ['8080-8082:80-82']", "ports: ['1:1']"],
                "ports: ['8080-8082:80-82', '1:1']",
            ),
            (
                &[
                    "ports: ['8080-8082:80-82']",
                    "ports: ['0.0.0.0:8081:81', '70-71']",
                ],
                "ports: ['8080:80/tcp', '0.0.0.0:8081:81', '8082:82/tcp', 70/tcp, 71/tcp]",
            ),
            // Short and long forms.
            (
                &["build: ./a", "build: { dockerfile: D }"],
                "build: { context: ./a, dockerfile: D }",
            ),
            (
                &["build: { context: a, dockerfile: D }", "build: b"],
                "build: { context: b, dockerfile: D }",
            ),
            (&["build: ./a"], "build: ./a"),
            (
                &[
                    "networks: [n, m]",
                    "networks: { m: { aliases: [a] }, o: }",
                    "networks: { m: { aliases: [b, a] } }",
                ],
                "networks: { n: , m: { aliases: [a, b] }, o: }",
            ),
            (
                &[
                    "depends_on: { a: { condition: service_healthy } }",
                    "depends_on: [a, b]",
                ],
                "depends_on: { a: { condition: service_started, required: true }, b: { condition: service_started, required: true } }",
            ),
            (
                &[
                    "depends_on: [a]",
                    "depends_on: { a: { condition: service_healthy } }",
                ],
                "depends_on: { a: { condition: service_healthy, required: true } }",
            ),
            // Tags.
            (
                &[
                    "{ user: a, ports: ['1:1'], command: x }",
                    "{ user: !reset , ports: !reset ['2:2'] }",
                ],
                "command: x",
            ),
            (
                &[
                    "{ ports: ['1:1'], environment: { A: 1 } }",
                    "{ ports: !override ['2:2'], environment: !override [B=1] }",
                ],
                "{ ports: ['2:2'], environment: [B=1] }",
            ),
            (
                &[
                    "environment: { A: 1, B: 2 }",
                    "environment: { A: !reset null }",
                ],
                "environment: [B=2]",
            ),
            (
                &[
                    "{ depends_on: [a, b], networks: [n, m], build: ./a }",
                    "{ depends_on: { a: !reset }, networks: { n: !reset {} }, build: { context: !reset , dockerfile: D } }",
                ],
                "{ depends_on: { b: { condition: service_started, required: true } }, networks: { m: }, build: { dockerfile: D } }",
            ),
            (
                &["ports: ['1:1']", "ports: [!reset '1:1', !override '2:2']"],
                "ports: ['1:1', '2:2']",
            ),
            (&["{ user: a, ports: !reset ['1:1'] }"], "user: a"),
            (
                &[
                    "{ ports: ['1:1'], user: a }",
                    "{ <<: { ports: !reset [], user: !override b }, ports: ['2:2'] }",
                ],
                "{ ports: ['2:2'], user: b }",
            ),
        ] {
            let services: Vec<String> = files
                .iter()
                .map(|service| {
                    let service = if service.starts_with('{') {
                        service.to_string()
                    } else {
                        format!("{{ {service} }}")
                    };
                    format!("services: {{ web: {service} }}")
                })
                .collect();
            let services: Vec<&str> = services.iter().map(String::as_str).collect();
            let expected: Value = serde_yaml_ng::from_str(expected).unwrap();
            assert_eq!(
                merged(&services).unwrap()["services"]["web"],
                expected,
                "{files:?}"
            );
        }
    }

    #[test]
    fn merges_projects() {
        let project = merged(&[
            "{ name: a, services: { web: { image: a }, db: { image: d } }, volumes: { v: }, networks: { n: { internal: true, labels: { A: 1, B: 2 } } } }",
            "# empty",
            "{ name: b, services: { web: !override { user: b }, db: !reset , new: { image: n } }, volumes: { v: { driver: local } }, networks: { n: { labels: [A=3, C] }, m: } }",
        ])
        .unwrap();
        let expected: Value = serde_yaml_ng::from_str(
            "{ name: b, services: { web: { user: b }, new: { image: n } }, volumes: { v: { driver: local } }, networks: { n: { internal: true, labels: { A: '3', B: '2', C: '' } }, m: } }",
        )
        .unwrap();
        assert_eq!(project, expected);
    }

    #[test]
    fn refuses_values_that_do_not_fit() {
        for (base, over, message) in [
            (
                "services: { a: {} }",
                "services: [a]",
                "cannot override services",
            ),
            (
                "services: { a: { healthcheck: {} } }",
                "services: { a: { healthcheck: x } }",
                "cannot override services.a.healthcheck",
            ),
            (
                "services: { a: { networks: [n] } }",
                "services: { a: { networks: [1] } }",
                "cannot override services.a.networks",
            ),
            (
                "services: { a: { environment: { A: 1 } } }",
                "services: { a: { environment: { B: [] } } }",
                "services.a.environment.B needs a single value",
            ),
            ("services: {}", "[]", "the file must be a mapping"),
            (
                "services: {}",
                "!reset {}",
                "!reset cannot be set on the whole file",
            ),
        ] {
            let error = format!("{:#}", merged(&[base, over]).unwrap_err());
            assert!(error.contains(message), "{over}: {error}");
        }
    }
}

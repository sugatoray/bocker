//! Engine API endpoints that change the store (slice E3): containers,
//! images, networks and volumes, without streams. Each one calls the same
//! store code as the matching `bocker` command.

use std::path::Path;

use anyhow::{Result, anyhow};
use clap::Parser;
use serde_json::{Value, json};

use super::read::{filters, image_not_found, store};
use super::{ApiError, Query, Reply};
use crate::containers::{Container, Create, Update};
use crate::store::Store;

pub(super) fn bad(message: impl Into<String>) -> anyhow::Error {
    ApiError::new(400, message).into()
}

pub(super) fn conflict(message: impl Into<String>) -> anyhow::Error {
    ApiError::new(409, message).into()
}

/// Marks any error as a bad parameter, keeping errors that already have a status.
fn as_bad(error: anyhow::Error) -> anyhow::Error {
    if error.downcast_ref::<ApiError>().is_some() {
        error
    } else {
        bad(format!("{error:#}"))
    }
}

pub(super) fn no_content() -> Reply {
    Reply {
        status: 204,
        body: Vec::new(),
        content_type: "text/plain; charset=utf-8",
    }
}

fn not_modified() -> Reply {
    Reply {
        status: 304,
        ..no_content()
    }
}

pub(super) fn parse_body(body: &[u8]) -> Result<Value> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(body).map_err(|e| bad(format!("invalid JSON body: {e}")))
}

fn truthy(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "True" | "TRUE"))
}

fn find_container(store: &Store, reference: &str) -> Result<Container> {
    store
        .resolve_container(reference)
        .map_err(|_| ApiError::new(404, format!("No such container: {reference}")).into())
}

fn status(store: &Store, container: &Container) -> Result<String> {
    Ok(store.state(&container.key)?["status"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned())
}

fn name_in_use(store: &Store, name: &str) -> Result<Option<String>> {
    let name = name.strip_prefix('/').unwrap_or(name);
    Ok(store
        .container_records()?
        .into_iter()
        .find(|r| r.name == name || r.id == name)
        .map(|r| r.id))
}

fn name_conflict(name: &str, id: &str) -> String {
    let name = name.strip_prefix('/').unwrap_or(name);
    format!(
        "Conflict. The container name \"/{name}\" is already in use by container \"{id}\". You have to remove (or rename) that container to be able to reuse that name."
    )
}

#[derive(Parser)]
#[command(no_binary_name = true)]
struct CreateArgs {
    #[command(flatten)]
    create: Create,
}

#[derive(Parser)]
#[command(no_binary_name = true)]
struct CommitArgs {
    #[command(flatten)]
    commit: crate::containers::files::Commit,
}

/// `POST /commit`
pub(super) fn commit(root: &Path, query: &Query) -> Result<Reply> {
    let store = store(root);
    let container = query.get("container").unwrap_or_default();
    find_container(&store, container)?;
    let mut args = Vec::new();
    for (flag, name) in [("--author", "author"), ("--message", "comment")] {
        if let Some(value) = query.get(name).filter(|v| !v.is_empty()) {
            args.extend([flag.to_owned(), value.to_owned()]);
        }
    }
    for change in query.get_all("changes") {
        for line in change.lines().filter(|line| !line.trim().is_empty()) {
            args.extend(["--change".to_owned(), line.to_owned()]);
        }
    }
    let pause = query.get("pause").is_none_or(|p| truthy(Some(p)));
    args.push(format!("--pause={pause}"));
    args.push(container.to_owned());
    if let Some(repo) = query.get("repo").filter(|r| !r.is_empty()) {
        args.push(match query.get("tag").filter(|t| !t.is_empty()) {
            Some(tag) => format!("{repo}:{tag}"),
            None => repo.to_owned(),
        });
    }
    let parsed = CommitArgs::try_parse_from(&args).map_err(|e| bad(e.to_string()))?;
    let id = crate::containers::files::commit(&store, parsed.commit).map_err(as_bad)?;
    Ok(Reply::json(201, json!({ "Id": id })))
}

#[derive(Parser)]
#[command(no_binary_name = true)]
struct UpdateArgs {
    #[command(flatten)]
    update: Update,
}

pub(super) fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        Value::String(text) if !text.is_empty() => vec![text.clone()],
        _ => Vec::new(),
    }
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64().filter(|n| *n != 0)
}

/// Pushes `--flag value` for each value.
fn push_each(args: &mut Vec<String>, flag: &str, values: Vec<String>) {
    for value in values {
        args.push(format!("--{flag}"));
        args.push(value);
    }
}

/// The resource flags shared by create and update.
fn resource_args(args: &mut Vec<String>, config: &Value) {
    for (field, flag) in [
        ("Memory", "memory"),
        ("MemoryReservation", "memory-reservation"),
        ("CpuShares", "cpu-shares"),
        ("CpuPeriod", "cpu-period"),
        ("CpuQuota", "cpu-quota"),
        ("PidsLimit", "pids-limit"),
    ] {
        if let Some(value) = number(&config[field]).filter(|n| *n > 0) {
            args.push(format!("--{flag}={value}"));
        }
    }
    if let Some(swap) = number(&config["MemorySwap"]) {
        args.push(format!("--memory-swap={swap}"));
    }
    if let Some(nanos) = number(&config["NanoCpus"]).filter(|n| *n > 0) {
        args.push(format!("--cpus={}", nanos as f64 / 1e9));
    }
    for (field, flag) in [("CpusetCpus", "cpuset-cpus"), ("CpusetMems", "cpuset-mems")] {
        if let Some(value) = config[field].as_str().filter(|v| !v.is_empty()) {
            args.push(format!("--{flag}={value}"));
        }
    }
}

fn restart_arg(policy: &Value) -> Option<String> {
    let name = policy["Name"].as_str().filter(|n| !n.is_empty())?;
    Some(match number(&policy["MaximumRetryCount"]) {
        Some(count) if name == "on-failure" => format!("on-failure:{count}"),
        _ => name.to_owned(),
    })
}

/// The `bocker create` arguments for a Docker create request. Fields with
/// no Bocker flag are ignored.
fn create_args(body: &Value, query: &Query) -> Result<(Vec<String>, bool)> {
    let host = &body["HostConfig"];
    let mut args = Vec::new();
    if let Some(name) = query.get("name").filter(|n| !n.is_empty()) {
        args.push(format!("--name={}", name.strip_prefix('/').unwrap_or(name)));
    }
    if let Some(platform) = query.get("platform").filter(|p| !p.is_empty()) {
        args.push(format!("--platform={platform}"));
    }
    if host["AutoRemove"].as_bool() == Some(true)
        && restart_arg(&host["RestartPolicy"]).is_some_and(|policy| policy != "no")
    {
        return Err(bad(
            "conflicting options: cannot specify both --restart and --rm",
        ));
    }
    if body["Tty"].as_bool() == Some(true) {
        args.push("--tty".into());
    }
    if body["OpenStdin"].as_bool() == Some(true) {
        args.push("--interactive".into());
    }
    for (field, flag) in [
        ("User", "user"),
        ("WorkingDir", "workdir"),
        ("StopSignal", "stop-signal"),
    ] {
        if let Some(value) = body[field].as_str().filter(|v| !v.is_empty()) {
            args.push(format!("--{flag}={value}"));
        }
    }
    if let Some(timeout) = body["StopTimeout"].as_i64() {
        args.push(format!("--stop-timeout={timeout}"));
    }
    push_each(&mut args, "env", strings(&body["Env"]));
    if let Some(labels) = body["Labels"].as_object() {
        for (key, value) in labels {
            args.push(format!(
                "--label={key}={}",
                value.as_str().unwrap_or_default()
            ));
        }
    }
    if let Some(ports) = body["ExposedPorts"].as_object() {
        push_each(&mut args, "expose", ports.keys().cloned().collect());
    }
    let mut command = strings(&body["Cmd"]);
    if let Value::Array(entrypoint) = &body["Entrypoint"] {
        let mut entrypoint = entrypoint.iter().filter_map(Value::as_str);
        args.push(format!(
            "--entrypoint={}",
            entrypoint.next().unwrap_or_default()
        ));
        // Bocker takes one entrypoint word; the rest leads the command.
        let rest: Vec<String> = entrypoint.map(str::to_owned).collect();
        command.splice(0..0, rest);
    } else if let Some(entrypoint) = body["Entrypoint"].as_str() {
        args.push(format!("--entrypoint={entrypoint}"));
    }
    if body["Healthcheck"]["Test"]
        .as_array()
        .is_some_and(|t| t.first().and_then(Value::as_str) == Some("NONE"))
    {
        args.push("--no-healthcheck".into());
    }
    push_each(&mut args, "volume", strings(&host["Binds"]));
    if let Some(mounts) = host["Mounts"].as_array() {
        for mount in mounts {
            let mut spec = format!(
                "type={},target={}",
                mount["Type"].as_str().unwrap_or("volume"),
                mount["Target"].as_str().unwrap_or_default()
            );
            if let Some(source) = mount["Source"].as_str().filter(|s| !s.is_empty()) {
                spec.push_str(&format!(",source={source}"));
            }
            if mount["ReadOnly"].as_bool() == Some(true) {
                spec.push_str(",readonly");
            }
            let volume = &mount["VolumeOptions"];
            if volume["NoCopy"].as_bool() == Some(true) {
                spec.push_str(",volume-nocopy");
            }
            if let Some(driver) = volume["DriverConfig"]["Name"]
                .as_str()
                .filter(|d| !d.is_empty())
            {
                spec.push_str(&format!(",volume-driver={driver}"));
            }
            if let Some(options) = volume["DriverConfig"]["Options"].as_object() {
                for (key, value) in options {
                    let value = value.as_str().unwrap_or_default();
                    // The --mount syntax splits fields at commas.
                    if value.contains(',') {
                        return Err(bad(format!(
                            "volume option {key}={value:?} has a comma, which a --mount field can't carry"
                        )));
                    }
                    spec.push_str(&format!(",volume-opt={key}={value}"));
                }
            }
            args.push(format!("--mount={spec}"));
        }
    }
    if let Some(tmpfs) = host["Tmpfs"].as_object() {
        for (path, options) in tmpfs {
            match options.as_str().filter(|o| !o.is_empty()) {
                Some(options) => args.push(format!("--tmpfs={path}:{options}")),
                None => args.push(format!("--tmpfs={path}")),
            }
        }
    }
    if let Some(bindings) = host["PortBindings"].as_object() {
        for (port, hosts) in bindings {
            let hosts = hosts.as_array().cloned().unwrap_or_default();
            if hosts.is_empty() {
                args.push(format!("--publish={port}"));
            }
            for binding in hosts {
                let ip = binding["HostIp"].as_str().unwrap_or_default();
                let host_port = binding["HostPort"].as_str().unwrap_or_default();
                let spec = match (ip.is_empty(), host_port.is_empty()) {
                    (true, true) => port.clone(),
                    (true, false) => format!("{host_port}:{port}"),
                    (false, _) => format!("{ip}:{host_port}:{port}"),
                };
                args.push(format!("--publish={spec}"));
            }
        }
    }
    if host["PublishAllPorts"].as_bool() == Some(true) {
        args.push("--publish-all".into());
    }
    let network = match host["NetworkMode"].as_str().unwrap_or_default() {
        "" | "default" => "none",
        other => other,
    };
    args.push(format!("--network={network}"));
    if let Some(endpoint) = body["NetworkingConfig"]["EndpointsConfig"].get(network) {
        push_each(&mut args, "network-alias", strings(&endpoint["Aliases"]));
        if let Some(ip) = endpoint["IPAMConfig"]["IPv4Address"]
            .as_str()
            .filter(|ip| !ip.is_empty())
        {
            args.push(format!("--ip={ip}"));
        }
    }
    if let Some(restart) = restart_arg(&host["RestartPolicy"]) {
        args.push(format!("--restart={restart}"));
    }
    resource_args(&mut args, host);
    if let Some(size) = number(&host["ShmSize"]).filter(|n| *n > 0) {
        args.push(format!("--shm-size={size}"));
    }
    if let Some(ulimits) = host["Ulimits"].as_array() {
        for limit in ulimits {
            args.push(format!(
                "--ulimit={}={}:{}",
                limit["Name"].as_str().unwrap_or_default(),
                limit["Soft"].as_i64().unwrap_or_default(),
                limit["Hard"].as_i64().unwrap_or_default()
            ));
        }
    }
    push_each(&mut args, "cap-add", strings(&host["CapAdd"]));
    push_each(&mut args, "cap-drop", strings(&host["CapDrop"]));
    push_each(&mut args, "security-opt", strings(&host["SecurityOpt"]));
    if host["Privileged"].as_bool() == Some(true) {
        args.push("--privileged".into());
    }
    push_each(&mut args, "dns", strings(&host["Dns"]));
    push_each(&mut args, "dns-search", strings(&host["DnsSearch"]));
    push_each(&mut args, "dns-option", strings(&host["DnsOptions"]));
    push_each(&mut args, "add-host", strings(&host["ExtraHosts"]));
    push_each(&mut args, "group-add", strings(&host["GroupAdd"]));
    let image = body["Image"]
        .as_str()
        .filter(|i| !i.is_empty())
        .ok_or_else(|| bad("config cannot be empty in order to create a container"))?;
    args.push(image.to_owned());
    args.extend(command);
    Ok((args, host["ReadonlyRootfs"].as_bool() == Some(true)))
}

/// A Go duration in nanoseconds as a Bocker duration, or None for zero.
fn nanos(value: &Value) -> Option<String> {
    number(value).filter(|n| *n > 0).map(|n| format!("{n}ns"))
}

/// `POST /containers/create`
pub(super) fn create_container(root: &Path, query: &Query, body: &[u8]) -> Result<Reply> {
    let body = parse_body(body)?;
    let (args, read_only) = create_args(&body, query)?;
    let mut create = CreateArgs::try_parse_from(&args)
        .map_err(|e| {
            bad(e
                .render()
                .to_string()
                .trim()
                .trim_start_matches("error: ")
                .to_owned())
        })?
        .create;
    create.runtime.read_only = read_only;
    let health = &body["Healthcheck"];
    if let Some(test) = health["Test"].as_array().filter(|t| !t.is_empty()) {
        let test: Vec<String> = test
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if test[0] != "NONE" {
            create.health.test = Some(test);
        }
    }
    if !create.health.no_healthcheck {
        create.health.health_interval = nanos(&health["Interval"]);
        create.health.health_timeout = nanos(&health["Timeout"]);
        create.health.health_start_period = nanos(&health["StartPeriod"]);
        create.health.health_retries =
            number(&health["Retries"]).and_then(|n| u32::try_from(n).ok());
    }
    let store = store(root);
    {
        let _lock = store.lock()?;
        if store
            .index()?
            .lookup(&create.image)
            .ok()
            .flatten()
            .is_none()
        {
            return Err(image_not_found(&create.image));
        }
        if let Some(name) = &create.name
            && let Some(id) = name_in_use(&store, name)?
        {
            return Err(conflict(name_conflict(name, &id)));
        }
    }
    create.validate().map_err(as_bad)?;
    let record = store.create_record(&create, None).map_err(as_bad)?;
    if body["HostConfig"]["AutoRemove"].as_bool() == Some(true) {
        store.set_remove_on_exit(&record.key, &record.id)?;
    }
    if body["StdinOnce"].as_bool() == Some(true) && create.interactive {
        store.set_stdin_once(&record.key)?;
    }
    Ok(Reply::json(201, json!({ "Id": record.id, "Warnings": [] })))
}

fn running(status: &str) -> bool {
    matches!(status, "running" | "paused")
}

fn timeout(query: &Query) -> Result<Option<i64>> {
    query
        .get("t")
        .or_else(|| query.get("timeout"))
        .filter(|t| !t.is_empty())
        .map(|t| t.parse().map_err(|_| bad(format!("invalid timeout {t:?}"))))
        .transpose()
}

fn signal(query: &Query, default: Option<&str>) -> Result<Option<String>> {
    query
        .get("signal")
        .filter(|s| !s.is_empty())
        .or(default)
        .map(|s| crate::image::config::normalize_signal(s).map_err(as_bad))
        .transpose()
}

/// `POST /containers/{id}/{action}` and `DELETE /containers/{id}`.
pub(super) fn container_action(
    root: &Path,
    reference: &str,
    action: &str,
    query: &Query,
    body: &[u8],
) -> Result<Reply> {
    let store = store(root);
    let container = find_container(&store, reference)?;
    let id = container.id.clone();
    let state = status(&store, &container)?;
    match action {
        "start" => {
            if running(&state) {
                return Ok(not_modified());
            }
            let started = store.start(&id, true, false)?;
            if !started.success() {
                return Err(anyhow!(
                    "container startup failed; see bocker logs {}",
                    container.name
                ));
            }
        }
        "stop" | "restart" => {
            let restart = action == "restart";
            if !restart && !running(&state) {
                return Ok(not_modified());
            }
            let timeout = timeout(query)?;
            if timeout.is_some_and(|t| t < -1) {
                return Err(bad("stop timeout must be -1 or nonnegative"));
            }
            let signal = signal(query, None)?;
            store.stop_or_restart(&id, signal.as_deref(), timeout, restart)?;
        }
        "kill" => {
            let signal = signal(query, Some("KILL"))?.expect("a default");
            if !running(&state) {
                return Err(conflict(format!("Container {id} is not running")));
            }
            store.kill(&id, &signal)?;
        }
        "pause" | "unpause" => {
            let pause = action == "pause";
            match (pause, state.as_str()) {
                (true, "paused") => {
                    return Err(conflict(format!("Container {id} is already paused")));
                }
                (true, "running") | (false, "paused") => store.set_paused(&id, pause)?,
                (true, _) => return Err(conflict(format!("Container {id} is not running"))),
                (false, _) => return Err(conflict(format!("Container {id} is not paused"))),
            }
        }
        "resize" => {
            let size = |key| {
                query
                    .get(key)
                    .unwrap_or("0")
                    .parse::<u16>()
                    .map_err(|_| bad(format!("invalid {key}: {:?}", query.get(key))))
            };
            let (rows, columns) = (size("h")?, size("w")?);
            if !running(&state) {
                return Err(conflict(format!("Container {id} is not running")));
            }
            store.resize_terminal(&container.key, rows, columns)?;
            return Ok(Reply {
                status: 200,
                ..no_content()
            });
        }
        "rename" => {
            let name = query
                .get("name")
                .filter(|n| !n.is_empty())
                .ok_or_else(|| bad("name is required"))?;
            if let Some(other) = name_in_use(&store, name)? {
                return Err(conflict(format!(
                    "Error when allocating new name: {}",
                    name_conflict(name, &other)
                )));
            }
            store.rename_container(&id, name).map_err(as_bad)?;
        }
        "update" => {
            let body = parse_body(body)?;
            let mut args = Vec::new();
            resource_args(&mut args, &body);
            if let Some(restart) = restart_arg(&body["RestartPolicy"]) {
                args.push(format!("--restart={restart}"));
            }
            if !args.is_empty() {
                args.push(id.clone());
                let update = UpdateArgs::try_parse_from(&args)
                    .map_err(|e| bad(e.render().to_string().trim().to_owned()))?
                    .update;
                store.update(&id, &update).map_err(as_bad)?;
            }
            return Ok(Reply::json(200, json!({ "Warnings": [] })));
        }
        "delete" => {
            let force = truthy(query.get("force"));
            if running(&state) && !force {
                return Err(conflict(format!(
                    "cannot remove container \"/{}\": container is running: stop the container before removing or force remove",
                    container.name
                )));
            }
            store.remove_container(&id, force, truthy(query.get("v")))?;
        }
        _ => return Err(ApiError::new(404, "page not found").into()),
    }
    Ok(no_content())
}

/// `POST /images/create?fromSrc=`: imports a root filesystem archive from
/// the request body (`-`) or a URL, as `bocker import` does.
pub(super) fn import_image(
    root: &Path,
    query: &Query,
    source: &str,
    body: super::http::BodyStream,
) -> Result<Reply> {
    let url = source.starts_with("http://") || source.starts_with("https://");
    if source != "-" && !url {
        return Err(bad(format!(
            "fromSrc must be - (the request body) or an HTTP(S) URL, not {source:?}"
        )));
    }
    let reference = query.get("repo").filter(|r| !r.is_empty()).map(|repo| {
        match query.get("tag").filter(|t| !t.is_empty()) {
            Some(tag) => format!("{repo}:{tag}"),
            None => repo.to_owned(),
        }
    });
    let options = crate::image::Import {
        message: query
            .get("message")
            .filter(|m| !m.is_empty())
            .map(str::to_owned),
        changes: query.get_all("changes"),
        platform: query
            .get("platform")
            .filter(|p| !p.is_empty())
            .map(str::to_owned),
        archive: source.into(),
        reference,
    };
    let store = store(root);
    let id = if url {
        crate::image::import(&store, options)
    } else {
        crate::image::import_from(&store, options, body, "-")
    }
    .map_err(|error| bad(format!("{error:#}")))?;
    let mut reply = serde_json::to_vec(&json!({ "status": id }))?;
    reply.push(b'\n');
    Ok(Reply {
        status: 200,
        body: reply,
        content_type: "application/json",
    })
}

/// `POST /images/create` with `fromSrc`; pulls are in `pull.rs`.
/// Turns Docker's prune filters into the CLI's `key=value` filter arguments.
fn prune_filters(query: &Query, allowed: &[&str]) -> Result<Vec<String>> {
    Ok(filters(query, allowed)?
        .into_iter()
        .flat_map(|(key, values)| values.into_iter().map(move |v| format!("{key}={v}")))
        .collect())
}

/// `POST /containers/prune`
pub(super) fn prune_containers(root: &Path, query: &Query) -> Result<Reply> {
    let args = prune_filters(query, &["until", "label", "label!"])?;
    let filters = crate::image::prune::Filters::parse(&args).map_err(as_bad)?;
    let (deleted, reclaimed) = store(root).prune_containers_matching(&filters)?;
    Ok(Reply::json(
        200,
        json!({ "ContainersDeleted": deleted, "SpaceReclaimed": reclaimed.unwrap_or(0) }),
    ))
}

/// `POST /images/{name}/tag`
pub(super) fn tag_image(root: &Path, name: &str, query: &Query) -> Result<Reply> {
    let repo = query
        .get("repo")
        .filter(|r| !r.is_empty())
        .ok_or_else(|| bad("repository name must be specified"))?;
    let target = match query.get("tag").filter(|t| !t.is_empty()) {
        Some(tag) => format!("{repo}:{tag}"),
        None => repo.to_owned(),
    };
    let target = crate::image::reference::parse_tag(&target).map_err(as_bad)?;
    let store = store(root);
    if store.index()?.lookup(name).ok().flatten().is_none() {
        return Err(image_not_found(name));
    }
    store.tag_image(name, &target)?;
    Ok(Reply {
        status: 201,
        ..no_content()
    })
}

fn short(id: &str) -> &str {
    let hex = id.strip_prefix("sha256:").unwrap_or(id);
    &hex[..hex.len().min(12)]
}

/// `DELETE /images/{name}`: Docker's checks, then the store's removal.
pub(super) fn remove_image(root: &Path, name: &str, query: &Query) -> Result<Reply> {
    let force = truthy(query.get("force"));
    let store = store(root);
    let _lock = store.lock()?;
    let index = store.index()?;
    let (id, by_id) = match index.lookup(name) {
        Ok(Some(resolved)) => (resolved.image.id.clone(), resolved.reference.is_none()),
        Ok(None) => return Err(image_not_found(name)),
        Err(error) => return Err(conflict(format!("{error:#}"))),
    };
    let tags = index.tags.values().filter(|v| **v == id).count();
    if by_id && tags > 1 && !force {
        return Err(conflict(format!(
            "conflict: unable to delete {} (must be forced) - image is referenced in multiple repositories",
            short(&id)
        )));
    }
    let mut after = store.index()?;
    let (untagged, deleted) = after.remove_reference(name)?;
    if deleted.is_some() {
        for record in store.container_records()? {
            if record.image_id != id {
                continue;
            }
            if running(&status(&store, &record)?) {
                return Err(conflict(format!(
                    "conflict: unable to delete {} (cannot be forced) - image is being used by running container {}",
                    short(&id),
                    short(&record.id)
                )));
            }
            if !force {
                return Err(conflict(match untagged.first().filter(|_| !by_id) {
                    Some(tag) => format!(
                        "conflict: unable to remove repository reference \"{tag}\" (must force) - container {} is using its referenced image {}",
                        short(&record.id),
                        short(&id)
                    ),
                    None => format!(
                        "conflict: unable to delete {} (must be forced) - image is being used by stopped container {}",
                        short(&id),
                        short(&record.id)
                    ),
                }));
            }
        }
        store.save_after_image_removal(&after)?;
    } else {
        store.save_index(&after)?;
    }
    let mut report: Vec<Value> = untagged
        .into_iter()
        .map(|tag| json!({ "Untagged": tag }))
        .collect();
    report.extend(deleted.map(|id| json!({ "Deleted": id })));
    Ok(Reply::json(200, Value::Array(report)))
}

/// `POST /images/prune`
pub(super) fn prune_images(root: &Path, query: &Query) -> Result<Reply> {
    let parsed = filters(query, &["dangling", "until", "label", "label!"])?;
    let mut all = false;
    let mut args = Vec::new();
    for (key, values) in parsed {
        for value in values {
            if key == "dangling" {
                match value.as_str() {
                    "false" | "0" => all = true,
                    "true" | "1" => {}
                    _ => return Err(bad(format!("invalid filter 'dangling={value}'"))),
                }
            } else {
                args.push(format!("{key}={value}"));
            }
        }
    }
    let filters = crate::image::prune::Filters::parse(&args).map_err(as_bad)?;
    let (untagged, removed, reclaimed) =
        crate::image::prune::prune_images(&store(root), all, &filters)?;
    let mut deleted: Vec<Value> = untagged
        .into_iter()
        .map(|tag| json!({ "Untagged": tag }))
        .collect();
    deleted.extend(removed.into_iter().map(|id| json!({ "Deleted": id })));
    Ok(Reply::json(
        200,
        json!({ "ImagesDeleted": deleted, "SpaceReclaimed": reclaimed }),
    ))
}

fn find_network(store: &Store, reference: &str) -> Result<crate::networks::Network> {
    store.find_network(reference).map_err(|error| {
        let message = format!("{error:#}");
        let status = if message.ends_with("not found") {
            404
        } else {
            400
        };
        ApiError::new(status, message).into()
    })
}

fn forbidden(error: anyhow::Error) -> anyhow::Error {
    ApiError::new(403, format!("{error:#}")).into()
}

fn labels(value: &Value) -> std::collections::BTreeMap<String, String> {
    value
        .as_object()
        .map(|labels| {
            labels
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// `POST /networks/create`
pub(super) fn create_network(root: &Path, body: &[u8]) -> Result<Reply> {
    let body = parse_body(body)?;
    let name = body["Name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| bad("network name is required"))?;
    if body["EnableIPv6"].as_bool() == Some(true) {
        return Err(bad("IPv6 networks are not supported"));
    }
    let ipam = &body["IPAM"]["Config"][0];
    let gateway = ipam["Gateway"]
        .as_str()
        .filter(|g| !g.is_empty())
        .map(|g| g.parse().map_err(|_| bad(format!("invalid gateway {g:?}"))))
        .transpose()?;
    let new = crate::networks::NewNetwork {
        driver: body["Driver"]
            .as_str()
            .filter(|d| !d.is_empty())
            .unwrap_or("bridge")
            .to_owned(),
        options: labels(&body["Options"])
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect(),
        labels: labels(&body["Labels"]),
        subnet: ipam["Subnet"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        gateway,
        internal: body["Internal"].as_bool() == Some(true),
        attachable: body["Attachable"].as_bool() == Some(true),
    };
    let store = store(root);
    let _lock = store.lock()?;
    let network = store.create_network(name, new).map_err(|error| {
        let message = format!("{error:#}");
        if message.contains("already exists") {
            conflict(message)
        } else {
            bad(message)
        }
    })?;
    Ok(Reply::json(201, json!({ "Id": network.id, "Warning": "" })))
}

/// `POST /networks/{id}/connect|disconnect` and `DELETE /networks/{id}`.
pub(super) fn network_action(
    root: &Path,
    reference: &str,
    action: &str,
    body: &[u8],
) -> Result<Reply> {
    let store = store(root);
    let network = find_network(&store, reference)?;
    match action {
        "connect" | "disconnect" => {
            let body = parse_body(body)?;
            let container = body["Container"]
                .as_str()
                .filter(|c| !c.is_empty())
                .ok_or_else(|| bad("container is required"))?;
            let container = find_container(&store, container)?;
            if action == "connect" {
                let endpoint = &body["EndpointConfig"];
                let ip = endpoint["IPAMConfig"]["IPv4Address"]
                    .as_str()
                    .filter(|ip| !ip.is_empty())
                    .map(|ip| crate::networks::parse_ip(ip).map_err(as_bad))
                    .transpose()?;
                store
                    .connect_network(
                        &network.id,
                        &container.id,
                        strings(&endpoint["Aliases"]),
                        ip,
                    )
                    .map_err(|error| {
                        if format!("{error:#}").contains("already exists") {
                            forbidden(error)
                        } else {
                            as_bad(error)
                        }
                    })?;
            } else {
                let force = body["Force"].as_bool() == Some(true);
                store
                    .disconnect_network(&network.id, &container.id, force)
                    .map_err(|error| {
                        if format!("{error:#}").contains("is not connected") {
                            forbidden(error)
                        } else {
                            as_bad(error)
                        }
                    })?;
            }
            Ok(Reply::json(200, Value::Null))
        }
        "delete" => {
            let _lock = store.lock()?;
            let network = find_network(&store, reference)?;
            store.remove_network_locked(&network).map_err(forbidden)?;
            Ok(no_content())
        }
        _ => Err(ApiError::new(404, "page not found").into()),
    }
}

/// `POST /networks/prune`
pub(super) fn prune_networks(root: &Path, query: &Query) -> Result<Reply> {
    let args = prune_filters(query, &["until", "label", "label!"])?;
    let filters = crate::image::prune::Filters::parse(&args).map_err(as_bad)?;
    let deleted = store(root).prune_networks(&filters)?;
    Ok(Reply::json(200, json!({ "NetworksDeleted": deleted })))
}

/// `POST /volumes/create`
pub(super) fn create_volume(root: &Path, body: &[u8]) -> Result<Reply> {
    let body = parse_body(body)?;
    let name = body["Name"].as_str().filter(|n| !n.is_empty());
    if let Some(name) = name {
        crate::volumes::validate_name(name).map_err(as_bad)?;
    }
    let driver = body["Driver"]
        .as_str()
        .filter(|d| !d.is_empty())
        .unwrap_or("local");
    if driver != "local" {
        return Err(bad(format!("unsupported volume driver {driver:?}")));
    }
    let mut options = std::collections::BTreeMap::new();
    if let Some(given) = body["DriverOpts"].as_object() {
        for (key, value) in given {
            let Some(value) = value.as_str() else {
                return Err(bad(format!("volume option {key:?} must be a string")));
            };
            options.insert(key.clone(), value.to_owned());
        }
    }
    let options = crate::volumes::local_options(options).map_err(as_bad)?;
    let store = store(root);
    let name = {
        let _lock = store.lock()?;
        store
            .ensure_volume(name, labels(&body["Labels"]), options)?
            .0
            .name
    };
    Ok(Reply::json(201, super::read::volume(root, &name)?))
}

/// `DELETE /volumes/{name}`
pub(super) fn remove_volume(root: &Path, name: &str, query: &Query) -> Result<Reply> {
    let store = store(root);
    let _lock = store.lock()?;
    if store.volume(name)?.is_none() {
        if truthy(query.get("force")) {
            return Ok(no_content());
        }
        return Err(ApiError::new(404, format!("get {name}: no such volume")).into());
    }
    if let Some(ids) = store.volume_users()?.get(name) {
        let ids: std::collections::BTreeSet<&str> = ids.iter().map(|id| short(id)).collect();
        return Err(conflict(format!(
            "remove {name}: volume is in use - [{}]",
            ids.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    store.remove_volume_locked(name)?;
    Ok(no_content())
}

/// `POST /volumes/prune`
pub(super) fn prune_volumes(root: &Path, query: &Query) -> Result<Reply> {
    let parsed = filters(query, &["all", "label", "label!"])?;
    let all = parsed
        .get("all")
        .is_some_and(|values| values.iter().any(|v| matches!(v.as_str(), "true" | "1")));
    let parse = |key: &str| -> Result<Vec<crate::image::Label<'_>>> {
        parsed
            .get(key)
            .into_iter()
            .flatten()
            .map(|value| crate::image::Label::parse(value).map_err(as_bad))
            .collect()
    };
    let (include, exclude) = (parse("label")?, parse("label!")?);
    let (deleted, reclaimed) = store(root).prune_volumes(all, &include, &exclude)?;
    Ok(Reply::json(
        200,
        json!({ "VolumesDeleted": deleted, "SpaceReclaimed": reclaimed }),
    ))
}

/// `POST /build/prune`. Bocker keeps only cache mounts, so `all` changes
/// nothing; space limits are refused.
pub(super) fn prune_build_cache(root: &Path, query: &Query) -> Result<Reply> {
    for limit in [
        "keep-storage",
        "reserved-space",
        "max-used-space",
        "min-free-space",
    ] {
        if query
            .get(limit)
            .is_some_and(|value| !value.is_empty() && value != "0")
        {
            return Err(bad(format!("{limit} is not supported: use filters")));
        }
    }
    let args = prune_filters(query, &["until", "id"])?;
    let filters = crate::builder::cache::Filters::parse(&args).map_err(as_bad)?;
    let (deleted, reclaimed) = crate::builder::cache::prune(root, &filters)?;
    Ok(Reply::json(
        200,
        json!({"CachesDeleted": deleted, "SpaceReclaimed": reclaimed}),
    ))
}

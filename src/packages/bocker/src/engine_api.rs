//! `bocker system service`: the Docker Engine API on a Unix socket, so Docker
//! clients can use Bocker. Handlers use the same store and container code as
//! the CLI. Design and slices: docs/design/engine-api.md.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::store::Store;

mod read;
mod write;

pub(crate) use read::tree_size;

pub const API_VERSION: (u32, u32) = (1, 47);
pub const MIN_API_VERSION: (u32, u32) = (1, 24);
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn version_text((major, minor): (u32, u32)) -> String {
    format!("{major}.{minor}")
}

/// The socket path for `--host unix:///PATH`, or the default.
pub fn socket_path(host: Option<&str>, store: &Store) -> Result<PathBuf> {
    match host {
        Some(host) => match host.strip_prefix("unix://") {
            Some(path) if path.starts_with('/') => Ok(PathBuf::from(path)),
            _ => bail!("--host must be unix:///PATH, not {host:?}"),
        },
        None => Ok(match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(runtime) => PathBuf::from(runtime).join("bocker/docker.sock"),
            None => store.root.join("docker.sock"),
        }),
    }
}

/// Serves until the process is stopped.
pub fn serve(host: Option<&str>) -> Result<i32> {
    let store = Store::open()?;
    let socket = socket_path(host, &store)?;
    let parent = socket
        .parent()
        .context("the socket path has no directory")?;
    std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    if socket.exists() {
        if UnixStream::connect(&socket).is_ok() {
            bail!(
                "another service is already listening on {}",
                socket.display()
            );
        }
        std::fs::remove_file(&socket)
            .with_context(|| format!("remove the old socket {}", socket.display()))?;
    }
    // Bind under a private umask so the socket is never reachable by others.
    let previous = unsafe { libc::umask(0o177) };
    let server = Server::http_unix(&socket);
    unsafe { libc::umask(previous) };
    let server = server.map_err(|e| anyhow::anyhow!("listen on {}: {e}", socket.display()))?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    eprintln!(
        "bocker: serving the Docker Engine API on unix://{}",
        socket.display()
    );
    let root = store.root.clone();
    for request in server.incoming_requests() {
        let root = root.clone();
        thread::spawn(move || handle(request, &root));
    }
    Ok(0)
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
}

impl Reply {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            body: serde_json::to_vec(&value).expect("JSON serializes"),
            content_type: "application/json",
        }
    }

    fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, json!({ "message": message.into() }))
    }

    fn text(body: &str) -> Self {
        Self {
            status: 200,
            body: body.as_bytes().to_vec(),
            content_type: "text/plain; charset=utf-8",
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn handle(mut request: Request, root: &Path) {
    let mut body = Vec::new();
    let reply = match std::io::Read::read_to_end(request.as_reader(), &mut body) {
        Ok(_) => route(request.method(), request.url(), &body, root),
        Err(error) => Reply::error(400, format!("read the request body: {error}")),
    };
    let response = Response::from_data(reply.body)
        .with_status_code(StatusCode(reply.status))
        .with_header(header("Content-Type", reply.content_type))
        .with_header(header("Api-Version", &version_text(API_VERSION)))
        .with_header(header("Docker-Experimental", "false"))
        .with_header(header("Ostype", "linux"))
        .with_header(header("Server", &format!("Bocker/{VERSION} (linux)")));
    let _ = request.respond(response);
}

/// Splits `/v1.47/info` into the requested API version and `/info`.
fn split_version(path: &str) -> (Option<(u32, u32)>, &str) {
    let Some(rest) = path.strip_prefix("/v") else {
        return (None, path);
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let parsed = rest[..end]
        .split_once('.')
        .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)));
    match parsed {
        Some(version) => (
            Some(version),
            if end == rest.len() { "/" } else { &rest[end..] },
        ),
        None => (None, path),
    }
}

/// An error with the HTTP status Docker gives it.
#[derive(Debug)]
pub(crate) struct ApiError {
    status: u16,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// Decodes `%XX` escapes and `+`. Invalid escapes are kept as they are.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The query parameters of a request URL, decoded.
pub(crate) struct Query(Vec<(String, String)>);

impl Query {
    fn parse(url: &str) -> Self {
        let query = url.split_once('?').map_or("", |(_, query)| query);
        Self(
            query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (percent_decode(name), percent_decode(value))
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn route(method: &Method, url: &str, body: &[u8], root: &Path) -> Reply {
    let path = url.split('?').next().unwrap_or(url);
    let query = Query::parse(url);
    let (version, path) = split_version(path);
    if let Some(version) = version {
        if version > API_VERSION {
            return Reply::error(
                400,
                format!(
                    "client version {} is too new. Maximum supported API version is {}",
                    version_text(version),
                    version_text(API_VERSION)
                ),
            );
        }
        if version < MIN_API_VERSION {
            return Reply::error(
                400,
                format!(
                    "client version {} is too old. Minimum supported API version is {}, please upgrade your client to a newer version",
                    version_text(version),
                    version_text(MIN_API_VERSION)
                ),
            );
        }
    }
    let ok = |value: Result<Value>| value.map(|v| Reply::json(200, v));
    let result = match (method, path) {
        (Method::Get | Method::Head, "/_ping") => return Reply::text("OK"),
        (Method::Get, "/version") => Ok(Reply::json(200, version_document())),
        (Method::Get, "/info") => ok(info_document(root)),
        (Method::Get, "/images/json") => ok(read::images(root, &query)),
        (Method::Get, "/containers/json") => ok(read::containers(root, &query)),
        (Method::Get, "/networks") => ok(read::networks(root, &query)),
        (Method::Get, "/volumes") => ok(read::volumes(root, &query)),
        (Method::Get, "/system/df") => ok(read::disk_usage(root)),
        (Method::Get, path) => match read::object(root, path) {
            Some(result) => ok(result),
            None => return Reply::error(404, "page not found"),
        },
        (Method::Post, "/containers/create") => write::create_container(root, &query, body),
        (Method::Post, "/containers/prune") => write::prune_containers(root, &query),
        (Method::Post, "/images/prune") => write::prune_images(root, &query),
        (Method::Post, "/networks/create") => write::create_network(root, body),
        (Method::Post, "/networks/prune") => write::prune_networks(root, &query),
        (Method::Post, "/volumes/create") => write::create_volume(root, body),
        (Method::Post, "/volumes/prune") => write::prune_volumes(root, &query),
        (Method::Post, path) => {
            if let Some((id, action)) = path
                .strip_prefix("/containers/")
                .and_then(|rest| rest.split_once('/'))
                .filter(|(id, action)| !id.is_empty() && !action.contains('/'))
            {
                write::container_action(root, &percent_decode(id), action, &query, body)
            } else if let Some(name) = path
                .strip_prefix("/images/")
                .and_then(|rest| rest.strip_suffix("/tag"))
                .filter(|name| !name.is_empty())
            {
                write::tag_image(root, &percent_decode(name), &query)
            } else if let Some((id, action)) = path
                .strip_prefix("/networks/")
                .and_then(|rest| rest.split_once('/'))
                .filter(|(id, action)| !id.is_empty() && !action.contains('/'))
            {
                write::network_action(root, &percent_decode(id), action, body)
            } else {
                return Reply::error(404, "page not found");
            }
        }
        (Method::Delete, path) => {
            if let Some(id) = path
                .strip_prefix("/containers/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                write::container_action(root, &percent_decode(id), "delete", &query, body)
            } else if let Some(name) = path.strip_prefix("/images/").filter(|n| !n.is_empty()) {
                write::remove_image(root, &percent_decode(name), &query)
            } else if let Some(id) = path
                .strip_prefix("/networks/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                write::network_action(root, &percent_decode(id), "delete", body)
            } else if let Some(name) = path
                .strip_prefix("/volumes/")
                .filter(|name| !name.is_empty() && !name.contains('/'))
            {
                write::remove_volume(root, &percent_decode(name), &query)
            } else {
                return Reply::error(404, "page not found");
            }
        }
        _ => return Reply::error(404, "page not found"),
    };
    match result {
        Ok(reply) => reply,
        Err(error) => match error.downcast_ref::<ApiError>() {
            Some(api) => Reply::error(api.status, api.message.clone()),
            None => Reply::error(500, format!("{error:#}")),
        },
    }
}

fn uname() -> (String, String) {
    let mut name: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut name) } != 0 {
        return (String::new(), String::new());
    }
    let field = |chars: &[libc::c_char]| {
        let bytes: Vec<u8> = chars
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (field(&name.release), field(&name.machine))
}

fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn version_document() -> Value {
    let (kernel, _) = uname();
    let api = version_text(API_VERSION);
    let min = version_text(MIN_API_VERSION);
    json!({
        "Platform": { "Name": format!("Bocker {VERSION}") },
        "Components": [{
            "Name": "Engine",
            "Version": VERSION,
            "Details": {
                "ApiVersion": api,
                "MinAPIVersion": min,
                "Os": "linux",
                "Arch": go_arch(),
                "KernelVersion": kernel,
                "Experimental": "false",
            }
        }],
        "Version": VERSION,
        "ApiVersion": api,
        "MinAPIVersion": min,
        "GitCommit": "",
        "GoVersion": "",
        "Os": "linux",
        "Arch": go_arch(),
        "KernelVersion": kernel,
        "Experimental": false,
        "BuildTime": "",
    })
}

fn memory_total() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find_map(|line| line.strip_prefix("MemTotal:"))
                .and_then(|value| {
                    value
                        .trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
        })
        .map_or(0, |kib| kib * 1024)
}

fn operating_system() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|release| {
            release
                .lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| "Linux".into())
}

fn info_document(root: &Path) -> Result<Value> {
    let store = Store {
        root: root.to_path_buf(),
    };
    let images = store.index()?.images.len();
    let (mut running, mut paused, mut stopped) = (0, 0, 0);
    for container in store.container_records()? {
        match store.state(&container.key)?["status"].as_str() {
            Some("running") => running += 1,
            Some("paused") => paused += 1,
            _ => stopped += 1,
        }
    }
    let (kernel, machine) = uname();
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let id = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(root.as_os_str().as_encoded_bytes())
    );
    Ok(json!({
        "ID": id,
        "Containers": running + paused + stopped,
        "ContainersRunning": running,
        "ContainersPaused": paused,
        "ContainersStopped": stopped,
        "Images": images,
        "Driver": "bocker",
        "DriverStatus": [],
        "Plugins": {
            "Volume": ["local"],
            "Network": ["bridge", "host", "none"],
            "Authorization": null,
            "Log": ["json-file"],
        },
        "MemoryLimit": true,
        "SwapLimit": true,
        "CpuCfsPeriod": true,
        "CpuCfsQuota": true,
        "CPUShares": true,
        "CPUSet": true,
        "PidsLimit": true,
        "IPv4Forwarding": true,
        "Debug": false,
        "LoggingDriver": "json-file",
        "CgroupDriver": "cgroupfs",
        "CgroupVersion": "2",
        "KernelVersion": kernel,
        "OperatingSystem": operating_system(),
        "OSVersion": "",
        "OSType": "linux",
        "Architecture": machine,
        "IndexServerAddress": "https://index.docker.io/v1/",
        "NCPU": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "MemTotal": memory_total(),
        "DockerRootDir": root,
        "HttpProxy": "",
        "HttpsProxy": "",
        "NoProxy": "",
        "Name": hostname.trim(),
        "Labels": [],
        "ExperimentalBuild": false,
        "ServerVersion": VERSION,
        "Runtimes": { "youki": { "path": "youki" } },
        "DefaultRuntime": "youki",
        "Swarm": {
            "NodeID": "",
            "NodeAddr": "",
            "LocalNodeState": "inactive",
            "ControlAvailable": false,
            "Error": "",
            "RemoteManagers": null,
        },
        "LiveRestoreEnabled": true,
        "Isolation": "",
        "InitBinary": "",
        "SecurityOptions": ["name=seccomp,profile=builtin", "name=rootless", "name=cgroupns"],
        "Warnings": [],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_version_prefixes() {
        assert_eq!(split_version("/v1.47/info"), (Some((1, 47)), "/info"));
        assert_eq!(
            split_version("/v1.24/containers/json"),
            (Some((1, 24)), "/containers/json")
        );
        assert_eq!(split_version("/v1.47"), (Some((1, 47)), "/"));
        assert_eq!(split_version("/info"), (None, "/info"));
        assert_eq!(split_version("/volumes/x"), (None, "/volumes/x"));
        assert_eq!(split_version("/vx.1/info"), (None, "/vx.1/info"));
    }

    #[test]
    fn decodes_query_parameters() {
        assert_eq!(percent_decode("a%2Fb+c%"), "a/b c%");
        assert_eq!(percent_decode("%7B%22x%22%7D"), r#"{"x"}"#);
        assert_eq!(percent_decode("%zz"), "%zz");
        let query = Query::parse("/containers/json?all=1&filters=%7B%7D");
        assert_eq!(query.get("all"), Some("1"));
        assert_eq!(query.get("filters"), Some("{}"));
        assert_eq!(query.get("size"), None);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!((1, 9) < (1, 24));
        assert!((1, 100) > API_VERSION);
    }

    #[test]
    fn host_must_be_a_unix_socket() {
        let store = Store {
            root: PathBuf::from("/store"),
        };
        assert_eq!(
            socket_path(Some("unix:///run/d.sock"), &store).unwrap(),
            PathBuf::from("/run/d.sock")
        );
        assert!(
            socket_path(Some("tcp://0.0.0.0:2375"), &store)
                .unwrap_err()
                .to_string()
                .contains("unix:///PATH")
        );
    }
}

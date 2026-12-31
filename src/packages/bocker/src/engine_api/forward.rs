//! The host side of the Engine API through the Bocker VM: each connection is
//! relayed to the guest's Engine API byte for byte, so streams and hijacked
//! attach and exec connections pass unchanged. With `BOCKER_SHARES`, host
//! paths in container create requests (`HostConfig.Binds` and bind
//! `HostConfig.Mounts`) are first rewritten to where the guest sees them, as
//! the command bridge rewrites command lines, and a path outside every share
//! is refused with 400, as Docker Desktop refuses unshared mounts.
//!
//! Docker socket mounts (`-v /var/run/docker.sock:/var/run/docker.sock`, or
//! this forwarder's own socket) point at the guest's own Engine API socket,
//! as Docker Desktop points them at its VM's, so a container that drives
//! Docker (Testcontainers, CI runners, dev containers) reaches the engine it
//! runs in. That rule comes before the shares.
//!
//! On the way back, with `BOCKER_SHARES`, bind sources in container
//! documents (`GET /containers/{id}/json` and `GET /containers/json`) are
//! mapped from the guest's paths to the host's, so `docker inspect`, Compose
//! and dev-container tools see the paths the user gave. The guest answers
//! one request per connection and closes, so its whole reply is read, and a
//! path outside every share (the guest's Docker socket, say) is left alone.
//!
//! Host-folder volumes work the same way: `DriverOpts.device` in
//! `POST /volumes/create` is rewritten through the shares (an unshared
//! folder is refused), and volume documents (`/volumes`, `/volumes/{name}`
//! and the create reply) show it as the host path again.

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::bridge::client::Address;
use crate::bridge::http::{read_body, read_request};
use crate::bridge::paths::{Shares, rewrite_volume};

/// Turns a request body into the one the guest gets, or a refusal.
type Rewrite = fn(&[u8], &Target) -> Result<Vec<u8>, String>;

/// The guest's Engine API socket when `BOCKER_VM_DOCKER_SOCKET` doesn't
/// name another: where the Bocker VM serves it.
pub(crate) const GUEST_DOCKER_SOCKET: &str = "/run/bocker/docker.sock";

/// Where a forwarded connection goes, and how its create requests change.
pub(crate) struct Target {
    pub address: Address,
    pub shares: Option<Shares>,
    /// Host paths that mean the Docker engine.
    pub sockets: Vec<String>,
    pub guest_socket: String,
}

/// `/var/run/docker.sock` and the sockets this forwarder serves on.
pub(crate) fn docker_sockets(served: &[PathBuf]) -> Vec<String> {
    let mut sockets = vec!["/var/run/docker.sock".to_string()];
    sockets.extend(served.iter().map(|path| path.display().to_string()));
    sockets
}

pub(crate) fn guest_socket() -> String {
    std::env::var("BOCKER_VM_DOCKER_SOCKET")
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| GUEST_DOCKER_SOCKET.to_string())
}

pub(crate) fn connection(client: UnixStream, target: &Target) {
    let address = &target.address;
    let guest = match address.connect() {
        Ok(guest) => guest,
        Err(error) => {
            eprintln!("bocker: the Engine API at {address}: {error}");
            return;
        }
    };
    let Ok(read_side) = client.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_side);
    let Ok(Some(request)) = read_request(&mut reader) else {
        return;
    };
    let Ok(mut upstream) = guest.try_clone() else {
        return;
    };
    let mut head = format!("{} {} HTTP/1.1\r\n", request.method, request.target);
    let rewrite: Option<Rewrite> = match (request.method.as_str(), endpoint(&request.target)) {
        ("POST", "/containers/create") => Some(rewrite_create),
        ("POST", "/volumes/create") if target.shares.is_some() => Some(rewrite_volume_create),
        _ => None,
    };
    let sent = if let Some(rewrite) = rewrite {
        let body = match read_body(&mut reader, &request) {
            Ok(body) => body,
            Err(error) => return refuse(&client, &error.to_string()),
        };
        let body = match rewrite(&body, target) {
            Ok(body) => body,
            Err(message) => return refuse(&client, &format!("Mounts denied: {message}")),
        };
        for (name, value) in request.headers() {
            if !name.eq_ignore_ascii_case("content-length")
                && !name.eq_ignore_ascii_case("transfer-encoding")
            {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        upstream
            .write_all(head.as_bytes())
            .and_then(|()| upstream.write_all(&body))
    } else {
        for (name, value) in request.headers() {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        // Whatever the reader already took past the head goes first.
        upstream
            .write_all(head.as_bytes())
            .and_then(|()| upstream.write_all(reader.buffer()))
    };
    if sent.is_err() {
        return;
    }
    match &target.shares {
        Some(shares) if shows_host_paths(&request.method, endpoint(&request.target)) => {
            answer_with_host_paths(client, guest, shares)
        }
        _ => crate::buildkit::serve::relay(client, guest),
    }
}

/// Replies that carry host paths: container documents (`/containers/json`,
/// `/containers/{id}/json`) and volume documents (`/volumes`,
/// `/volumes/{name}`, and the reply to `POST /volumes/create`).
fn shows_host_paths(method: &str, endpoint: &str) -> bool {
    let one = |prefix: &str, suffix: &str| {
        endpoint
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
    };
    match method {
        "GET" => {
            endpoint == "/containers/json"
                || one("/containers/", "/json")
                || endpoint == "/volumes"
                || (one("/volumes/", "") && endpoint != "/volumes/prune")
        }
        "POST" => endpoint == "/volumes/create",
        _ => false,
    }
}

/// The volume create body with a host folder's `device` as the guest sees it.
fn rewrite_volume_create(body: &[u8], target: &Target) -> Result<Vec<u8>, String> {
    let Some(shares) = &target.shares else {
        return Ok(body.to_vec());
    };
    let Ok(mut json) = serde_json::from_slice::<Value>(body) else {
        return Ok(body.to_vec());
    };
    if let Some(device) = json.pointer_mut("/DriverOpts/device")
        && let Some(path) = device.as_str()
    {
        *device = Value::String(shares.rewrite_absolute(path)?);
    }
    serde_json::to_vec(&json).map_err(|error| error.to_string())
}

/// Reads the guest's whole reply and sends it on with bind sources mapped
/// back to host paths. A reply that isn't a JSON document with a
/// Content-Length goes on as it came.
fn answer_with_host_paths(mut client: UnixStream, mut guest: UnixStream, shares: &Shares) {
    let mut reply = Vec::new();
    if guest.read_to_end(&mut reply).is_err() {
        return;
    }
    let rewritten = (|| {
        let split = reply.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = std::str::from_utf8(&reply[..split]).ok()?;
        let body = &reply[split + 4..];
        let length = head.lines().skip(1).find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })?;
        if length != body.len()
            || !(head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.1 201"))
        {
            return None;
        }
        let mut json: Value = serde_json::from_slice(body).ok()?;
        match &mut json {
            Value::Array(containers) => containers
                .iter_mut()
                .for_each(|container| host_paths(container, shares)),
            Value::Object(list) if list.contains_key("Volumes") => {
                if let Some(Value::Array(volumes)) = list.get_mut("Volumes") {
                    volumes
                        .iter_mut()
                        .for_each(|volume| host_paths(volume, shares));
                }
            }
            document => host_paths(document, shares),
        }
        let body = serde_json::to_vec(&json).ok()?;
        let mut out = String::new();
        for line in head.lines() {
            match line.split_once(':') {
                Some((name, _)) if name.trim().eq_ignore_ascii_case("content-length") => {
                    out.push_str(&format!("Content-Length: {}\r\n", body.len()))
                }
                _ => out.push_str(&format!("{line}\r\n")),
            }
        }
        out.push_str("\r\n");
        let mut bytes = out.into_bytes();
        bytes.extend(body);
        Some(bytes)
    })();
    let _ = client.write_all(rewritten.as_deref().unwrap_or(&reply));
    let _ = client.shutdown(std::net::Shutdown::Both);
}

/// Maps bind sources in one container document back to host paths: the
/// `Mounts` list, and `HostConfig.Binds`/`HostConfig.Mounts` where present.
fn host_paths(container: &mut Value, shares: &Shares) {
    let Some(container) = container.as_object_mut() else {
        return;
    };
    let mut mounts: Vec<&mut Value> = Vec::new();
    let mut binds: Vec<&mut Value> = Vec::new();
    for (key, value) in container.iter_mut() {
        match (key.as_str(), value) {
            ("Options", Value::Object(options)) => {
                if let Some(device) = options.get_mut("device")
                    && let Some(host) = device.as_str().and_then(|path| shares.to_host(path))
                {
                    *device = Value::String(host);
                }
            }
            ("Mounts", Value::Array(list)) => mounts.extend(list.iter_mut()),
            ("HostConfig", Value::Object(host_config)) => {
                for (key, value) in host_config.iter_mut() {
                    match (key.as_str(), value) {
                        ("Mounts", Value::Array(list)) => mounts.extend(list.iter_mut()),
                        ("Binds", Value::Array(list)) => binds.extend(list.iter_mut()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    for bind in binds {
        if let Some((source, rest)) = bind.as_str().and_then(|spec| spec.split_once(':'))
            && let Some(host) = shares.to_host(source)
        {
            *bind = Value::String(format!("{host}:{rest}"));
        }
    }
    // A host-folder volume's folder is a source too, so volume mounts are
    // mapped as well; a store volume's path is in no share.
    for mount in mounts {
        if mount["Type"] != "bind" && mount["Type"] != "volume" {
            continue;
        }
        if let Some(source) = mount.get_mut("Source")
            && let Some(host) = source.as_str().and_then(|path| shares.to_host(path))
        {
            *source = Value::String(host);
        }
    }
}

/// The path without a version prefix or query: `/v1.47/containers/create?name=x`
/// is `/containers/create`.
fn endpoint(target: &str) -> &str {
    let path = target.split('?').next().unwrap_or_default();
    match path
        .strip_prefix("/v")
        .and_then(|rest| rest.find('/').map(|i| (rest, i)))
    {
        Some((rest, i)) if rest[..i].chars().all(|c| c.is_ascii_digit() || c == '.') => &rest[i..],
        _ => path,
    }
}

/// The create body with Docker socket mounts pointed at the guest's socket
/// and host paths turned into guest paths. A body that isn't JSON goes on
/// unchanged, for the guest to reject.
fn rewrite_create(body: &[u8], target: &Target) -> Result<Vec<u8>, String> {
    let Ok(mut json) = serde_json::from_slice::<Value>(body) else {
        return Ok(body.to_vec());
    };
    let Some(host) = json.get_mut("HostConfig").and_then(Value::as_object_mut) else {
        return Ok(body.to_vec());
    };
    let engine = |path: &str| target.sockets.iter().any(|socket| socket == path);
    if let Some(binds) = host.get_mut("Binds").and_then(Value::as_array_mut) {
        for bind in binds {
            let Some(spec) = bind.as_str() else { continue };
            let spec = match spec.split_once(':') {
                Some((source, rest)) if engine(source) => {
                    format!("{}:{rest}", target.guest_socket)
                }
                _ => match &target.shares {
                    Some(shares) => rewrite_volume(spec, shares)?,
                    None => continue,
                },
            };
            *bind = Value::String(spec);
        }
    }
    if let Some(mounts) = host.get_mut("Mounts").and_then(Value::as_array_mut) {
        for mount in mounts {
            // A volume this mount creates may be a host folder.
            if mount["Type"] == "volume" {
                if let Some(shares) = &target.shares
                    && let Some(device) =
                        mount.pointer_mut("/VolumeOptions/DriverConfig/Options/device")
                    && let Some(path) = device.as_str()
                {
                    *device = Value::String(shares.rewrite_absolute(path)?);
                }
                continue;
            }
            if mount["Type"] != "bind" {
                continue;
            }
            if let Some(source) = mount.get_mut("Source")
                && let Some(path) = source.as_str()
            {
                let path = if engine(path) {
                    target.guest_socket.clone()
                } else {
                    match &target.shares {
                        Some(shares) => shares.rewrite_absolute(path)?,
                        None => continue,
                    }
                };
                *source = Value::String(path);
            }
        }
    }
    serde_json::to_vec(&json).map_err(|error| error.to_string())
}

fn refuse(client: &UnixStream, message: &str) {
    let body = json!({ "message": message }).to_string();
    let mut client = client;
    let _ = write!(
        client,
        "HTTP/1.1 400 Bad Request\r\nApi-Version: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        super::version_text(super::API_VERSION),
        body.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::paths::Style;

    fn target(shares: Option<Shares>) -> Target {
        Target {
            address: Address::Unix("/guest.sock".into()),
            shares,
            sockets: docker_sockets(&[PathBuf::from("/home/me/.bocker/docker.sock")]),
            guest_socket: GUEST_DOCKER_SOCKET.to_string(),
        }
    }

    fn rewritten(body: Value, shares: &Shares) -> Result<Value, String> {
        rewrite_create(body.to_string().as_bytes(), &target(Some(shares.clone())))
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
    }

    #[test]
    fn points_docker_socket_mounts_at_the_vm_socket() {
        let body = json!({"HostConfig": {
            "Binds": ["/var/run/docker.sock:/var/run/docker.sock", "/home/me/.bocker/docker.sock:/d.sock:ro", "/src:/src"],
            "Mounts": [{"Type": "bind", "Source": "/var/run/docker.sock", "Target": "/m.sock"}]
        }});
        let out: Value = serde_json::from_slice(
            &rewrite_create(body.to_string().as_bytes(), &target(None)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            out["HostConfig"]["Binds"],
            json!([
                "/run/bocker/docker.sock:/var/run/docker.sock",
                "/run/bocker/docker.sock:/d.sock:ro",
                "/src:/src"
            ])
        );
        assert_eq!(
            out["HostConfig"]["Mounts"][0]["Source"],
            "/run/bocker/docker.sock"
        );
    }

    #[test]
    fn maps_bind_sources_back_in_container_documents() {
        let shares = Shares::parse("C:\\Users\\me=/mnt/c/Users/me", Style::Windows).unwrap();
        let mut document = json!({
            "Mounts": [
                {"Type": "bind", "Source": "/mnt/c/Users/me/src", "Destination": "/src"},
                {"Type": "bind", "Source": "/run/bocker/docker.sock", "Destination": "/d.sock"},
                {"Type": "volume", "Source": "/mnt/c/Users/me/v", "Name": "v"}
            ],
            "HostConfig": {"Binds": ["/mnt/c/Users/me/data:/data:ro", "named:/n"]}
        });
        host_paths(&mut document, &shares);
        assert_eq!(document["Mounts"][0]["Source"], "C:\\Users\\me\\src");
        assert_eq!(document["Mounts"][1]["Source"], "/run/bocker/docker.sock");
        // A host-folder volume's folder maps back too.
        assert_eq!(document["Mounts"][2]["Source"], "C:\\Users\\me\\v");
        assert_eq!(
            document["HostConfig"]["Binds"],
            json!(["C:\\Users\\me\\data:/data:ro", "named:/n"])
        );
        assert!(shows_host_paths("GET", "/containers/json"));
        assert!(shows_host_paths("GET", "/containers/abc/json"));
        assert!(!shows_host_paths("GET", "/containers/abc/logs"));
        assert!(!shows_host_paths("GET", "/containers//json"));
        assert!(shows_host_paths("GET", "/volumes"));
        assert!(shows_host_paths("GET", "/volumes/data"));
        assert!(shows_host_paths("POST", "/volumes/create"));
        assert!(!shows_host_paths("POST", "/volumes/prune"));
        assert!(!shows_host_paths("DELETE", "/volumes/data"));
        let mut volume = json!({"Name": "v", "Options": {"type": "none", "o": "bind", "device": "/mnt/c/Users/me/db"}});
        host_paths(&mut volume, &shares);
        assert_eq!(volume["Options"]["device"], "C:\\Users\\me\\db");
    }

    #[test]
    fn finds_the_endpoint_behind_versions_and_queries() {
        assert_eq!(
            endpoint("/v1.47/containers/create?name=x"),
            "/containers/create"
        );
        assert_eq!(endpoint("/containers/create"), "/containers/create");
        assert_eq!(endpoint("/volumes"), "/volumes");
        assert_eq!(endpoint("/vx/containers/create"), "/vx/containers/create");
    }

    #[test]
    fn rewrites_windows_binds_and_mounts() {
        let shares = Shares::parse("C:\\Users\\me=/mnt/c/Users/me", Style::Windows).unwrap();
        let body = json!({"HostConfig": {
            "Binds": ["c:\\Users\\me\\src:/src:ro", "named:/v"],
            "Mounts": [{"Type": "bind", "Source": "C:\\Users\\me\\data", "Target": "/data"}]
        }});
        let out = rewritten(body, &shares).unwrap();
        assert_eq!(
            out["HostConfig"]["Binds"],
            json!(["/mnt/c/Users/me/src:/src:ro", "named:/v"])
        );
        assert_eq!(
            out["HostConfig"]["Mounts"][0]["Source"],
            "/mnt/c/Users/me/data"
        );
        let refused = rewritten(json!({"HostConfig": {"Binds": ["D:\\x:/x"]}}), &shares);
        assert!(
            refused
                .unwrap_err()
                .contains("D:\\x is not in a folder shared")
        );
    }

    #[test]
    fn leaves_bodies_without_host_paths_alone() {
        let shares = Shares::parse("/Users/me=/Users/me", Style::Posix).unwrap();
        let plain = json!({"Image": "x"});
        assert_eq!(rewritten(plain.clone(), &shares).unwrap(), plain);
        assert_eq!(
            rewrite_create(b"not json", &target(Some(shares))).unwrap(),
            b"not json"
        );
    }
}

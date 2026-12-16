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

use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::http::{read_body, read_request};
use crate::bridge::client::Address;
use crate::bridge::paths::{Shares, rewrite_volume};

/// The guest's Engine API socket when `BOCKER_GUEST_DOCKER_SOCKET` doesn't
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
    std::env::var("BOCKER_GUEST_DOCKER_SOCKET")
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
    let sent = if request.method == "POST" && endpoint(&request.target) == "/containers/create" {
        let body = match read_body(&mut reader, &request) {
            Ok(body) => body,
            Err(error) => return refuse(&client, &error.to_string()),
        };
        let body = match rewrite_create(&body, target) {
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
    if sent.is_ok() {
        crate::buildkit_serve::relay(client, guest);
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

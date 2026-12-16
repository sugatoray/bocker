//! The host side of the Engine API through the Bocker VM: each connection is
//! relayed to the guest's Engine API byte for byte, so streams and hijacked
//! attach and exec connections pass unchanged. With `BOCKER_SHARES`, host
//! paths in container create requests (`HostConfig.Binds` and bind
//! `HostConfig.Mounts`) are first rewritten to where the guest sees them, as
//! the command bridge rewrites command lines, and a path outside every share
//! is refused with 400, as Docker Desktop refuses unshared mounts.

use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;

use serde_json::{Value, json};

use super::http::{read_body, read_request};
use crate::bridge::client::Address;
use crate::bridge::paths::{Shares, rewrite_volume};

pub(crate) fn connection(client: UnixStream, address: &Address, shares: Option<&Shares>) {
    let guest = match address.connect() {
        Ok(guest) => guest,
        Err(error) => {
            eprintln!("bocker: the Engine API at {address}: {error}");
            return;
        }
    };
    let Some(shares) = shares else {
        return crate::buildkit_serve::relay(client, guest);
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
        let body = match rewrite_create(&body, shares) {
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

/// The create body with host paths turned into guest paths. A body that
/// isn't JSON goes on unchanged, for the guest to reject.
fn rewrite_create(body: &[u8], shares: &Shares) -> Result<Vec<u8>, String> {
    let Ok(mut json) = serde_json::from_slice::<Value>(body) else {
        return Ok(body.to_vec());
    };
    let Some(host) = json.get_mut("HostConfig").and_then(Value::as_object_mut) else {
        return Ok(body.to_vec());
    };
    if let Some(binds) = host.get_mut("Binds").and_then(Value::as_array_mut) {
        for bind in binds {
            if let Some(spec) = bind.as_str() {
                *bind = Value::String(rewrite_volume(spec, shares)?);
            }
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
                *source = Value::String(shares.rewrite_absolute(path)?);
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

    fn rewritten(body: Value, shares: &Shares) -> Result<Value, String> {
        rewrite_create(body.to_string().as_bytes(), shares)
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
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
        assert_eq!(rewrite_create(b"not json", &shares).unwrap(), b"not json");
    }
}

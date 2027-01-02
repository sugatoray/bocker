//! `POST /images/create?fromImage=`: pulls with Bocker's registry client and
//! streams Docker's progress lines as the layers arrive. The pull runs on its
//! own thread; a failure before any progress gets an HTTP status, as Docker
//! gives one for a missing image.

use std::path::Path;
use std::sync::mpsc;
use std::thread;

use anyhow::Result;
use base64::Engine;
use serde_json::{Value, json};

use super::read::store;
use super::{ApiError, Outcome, Query};
use crate::bridge::http::Request;
use crate::registry::auth::Credentials;
use crate::registry::{PullEvent, Pulled, pull_image_with};

/// Routes pulls, or None for other requests.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    (method == "POST" && path == "/images/create" && query.get("fromSrc").is_none())
        .then(|| pull(root, query, request))
}

/// Whether Docker treats a registry as insecure without configuration: one
/// on a loopback address.
pub(super) fn loopback(registry: &str) -> bool {
    let host = match registry.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => registry.rsplit_once(':').map_or(registry, |(host, _)| host),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// The login a client sends in `X-Registry-Auth`: base64url JSON with a
/// username and password. Identity tokens and empty logins give None.
pub(super) fn client_credentials(header: Option<&str>) -> Option<Credentials> {
    let text = header?.trim();
    let engines = [
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
        base64::engine::general_purpose::STANDARD,
    ];
    let bytes = engines.iter().find_map(|engine| engine.decode(text).ok())?;
    let auth: Value = serde_json::from_slice(&bytes).ok()?;
    let username = auth["username"].as_str().filter(|u| !u.is_empty())?;
    Some(Credentials {
        username: username.to_owned(),
        password: auth["password"].as_str().unwrap_or_default().to_owned(),
    })
}

/// Docker's short layer ID: the first 12 hex digits of the digest.
pub(super) fn short(digest: &str) -> String {
    digest
        .trim_start_matches("sha256:")
        .chars()
        .take(12)
        .collect()
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1}MB", bytes as f64 / 1_000_000.0)
}

/// Docker's text progress bar, e.g. `[=====>    ]  1.2MB/2.4MB`.
pub(super) fn bar(current: u64, total: u64) -> String {
    const WIDTH: u64 = 50;
    let filled = (current.min(total) * WIDTH)
        .checked_div(total)
        .unwrap_or(WIDTH);
    let mut bar = "=".repeat(filled as usize);
    if filled < WIDTH {
        bar.push('>');
        bar.push_str(&" ".repeat((WIDTH - filled - 1) as usize));
    }
    format!("[{bar}]  {}/{}", megabytes(current), megabytes(total))
}

fn layer_line(status: &str, digest: &str) -> Value {
    json!({ "status": status, "progressDetail": {}, "id": short(digest) })
}

/// The progress lines for one event.
fn lines(event: &PullEvent<'_>) -> Vec<Value> {
    match event {
        PullEvent::Layers(layers) => layers
            .iter()
            .map(|layer| layer_line("Pulling fs layer", layer))
            .collect(),
        PullEvent::Downloading {
            layer,
            current,
            total,
        } => vec![json!({
            "status": "Downloading",
            "progressDetail": { "current": current, "total": total },
            "progress": bar(*current, *total),
            "id": short(layer),
        })],
        PullEvent::Downloaded(layer) => vec![
            layer_line("Verifying Checksum", layer),
            layer_line("Download complete", layer),
        ],
    }
}

enum Message {
    Lines(Vec<Value>, Option<Vec<String>>),
    Done(Result<Pulled>),
}

fn failure(error: &anyhow::Error, name: &str, repository: &str) -> anyhow::Error {
    let message = format!("{error:#}");
    let (status, text) = if message.contains("404") || message.contains("MANIFEST_UNKNOWN") {
        (404, format!("manifest for {name} not found: {message}"))
    } else if message.contains("credentials") || message.contains("401") {
        (
            401,
            format!("pull access denied for {repository}: {message}"),
        )
    } else {
        (500, message)
    };
    ApiError::new(status, text).into()
}

fn pull(root: &Path, query: &Query, request: &Request) -> Result<Outcome> {
    let image = query
        .get("fromImage")
        .filter(|i| !i.is_empty())
        .ok_or_else(|| ApiError::new(400, "fromImage is required"))?;
    let input = match query.get("tag").filter(|t| !t.is_empty()) {
        Some(tag) if tag.starts_with("sha256:") => format!("{image}@{tag}"),
        Some(tag) => format!("{image}:{tag}"),
        None => image.to_owned(),
    };
    let reference = crate::image::reference::Reference::parse(&input)
        .map_err(|e| ApiError::new(400, format!("{e:#}")))?;
    let platform = query
        .get("platform")
        .filter(|p| !p.is_empty())
        .map(str::to_owned);
    let credentials = client_credentials(request.header("X-Registry-Auth"));
    let store = store(root);
    let before: Vec<String> = {
        let index = store.index()?;
        let found = index.lookup(&reference.name).ok().flatten();
        let images = found.map_or_else(Vec::new, |found| index.platforms(&found));
        images.into_iter().map(|image| image.id.clone()).collect()
    };
    let insecure = loopback(&reference.registry);

    let (sender, receiver) = mpsc::channel();
    let worker = store.clone();
    thread::spawn(move || {
        let events = sender.clone();
        let result = pull_image_with(
            &worker,
            &input,
            insecure,
            platform.as_deref(),
            credentials,
            &mut |event| {
                let layers = match &event {
                    PullEvent::Layers(layers) => Some(layers.to_vec()),
                    _ => None,
                };
                let _ = events.send(Message::Lines(lines(&event), layers));
            },
        );
        let _ = sender.send(Message::Done(result));
    });
    let name = reference.name.clone();
    let repository = reference.repository_name().to_owned();
    // Wait for progress or a failure before answering.
    let first = receiver
        .recv()
        .map_err(|_| anyhow::anyhow!("the pull stopped unexpectedly"))?;
    if let Message::Done(Err(error)) = &first {
        return Err(failure(error, &name, &repository));
    }
    let heading = json!({
        "status": format!("Pulling from {}", reference.repository),
        "id": reference.selector,
    });
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            let mut send = |line: &Value| -> std::io::Result<()> {
                serde_json::to_writer(&mut *out, line)?;
                out.write_all(b"\n")?;
                out.flush()
            };
            send(&heading)?;
            let mut layers = Vec::new();
            let mut message = Some(first);
            while let Some(next) = message.take().or_else(|| receiver.recv().ok()) {
                match next {
                    Message::Lines(lines, listed) => {
                        if let Some(listed) = listed {
                            layers = listed;
                        }
                        for line in &lines {
                            send(line)?;
                        }
                    }
                    Message::Done(Ok(pulled)) => {
                        for layer in &layers {
                            send(&layer_line("Pull complete", layer))?;
                        }
                        send(&json!({ "status": format!("Digest: {}", pulled.digest) }))?;
                        let status = if before.contains(&pulled.id) {
                            format!("Status: Image is up to date for {}", pulled.name)
                        } else {
                            format!("Status: Downloaded newer image for {}", pulled.name)
                        };
                        return send(&json!({ "status": status }));
                    }
                    Message::Done(Err(error)) => {
                        let message = format!("{error:#}");
                        return send(&json!({
                            "errorDetail": { "message": message },
                            "error": message,
                        }));
                    }
                }
            }
            Ok(())
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_dockers_progress_bar() {
        assert!(bar(0, 100).starts_with("[>"));
        assert!(bar(50, 100).starts_with(&format!("[{}>", "=".repeat(25))));
        assert!(bar(100, 100).starts_with(&format!("[{}]", "=".repeat(50))));
        assert_eq!(short("sha256:0123456789abcdef"), "0123456789ab");
    }

    #[test]
    fn reads_the_clients_login() {
        let encoded = base64::engine::general_purpose::URL_SAFE
            .encode(r#"{"username":"u","password":"p","serveraddress":"r"}"#);
        let found = client_credentials(Some(&encoded)).unwrap();
        assert_eq!(
            (found.username.as_str(), found.password.as_str()),
            ("u", "p")
        );
        // The Docker CLI sends `{}` when it has no login.
        assert!(client_credentials(Some("e30=")).is_none());
        assert!(client_credentials(Some("not base64!")).is_none());
        assert!(client_credentials(None).is_none());
    }

    #[test]
    fn treats_loopback_registries_as_insecure() {
        assert!(loopback("127.0.0.1:5000"));
        assert!(loopback("localhost:5000"));
        assert!(loopback("[::1]:5000"));
        assert!(!loopback("registry.example:5000"));
        assert!(!loopback("docker.io"));
    }
}

//! Image archives through the Engine API (slice E5): `GET /images/get` and
//! `/images/{name}/get` (save), `POST /images/load`, and imports through
//! `POST /images/create?fromSrc=`. Bodies stream from the client.

use std::path::Path;

use anyhow::Result;
use serde_json::json;

use super::http::Request;
use super::read::{image_not_found, store};
use super::write::{bad, import_image};
use super::{Outcome, Query, Reply, percent_decode};

/// Routes image archive requests, or None for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    match (method, path) {
        ("GET", "/images/get") => Some(save(root, query.get_all("names"))),
        ("GET", path) => {
            let name = path
                .strip_prefix("/images/")?
                .strip_suffix("/get")
                .filter(|name| !name.is_empty())?;
            Some(save(root, vec![percent_decode(name)]))
        }
        ("POST", "/images/load") => Some(load(root, request)),
        ("POST", "/images/create") => {
            let source = query.get("fromSrc")?;
            Some(import_image(root, query, source, request.take_body()).map(Outcome::from))
        }
        _ => None,
    }
}

/// `GET /images/get`: a Docker image archive, streamed.
fn save(root: &Path, names: Vec<String>) -> Result<Outcome> {
    if names.is_empty() {
        return Err(bad("no image names were given"));
    }
    let store = store(root);
    let index = store.index()?;
    for name in &names {
        if index.resolve_reference(name).is_err() {
            return Err(image_not_found(name));
        }
    }
    Ok(Outcome::Stream {
        content_type: "application/x-tar",
        write: Box::new(move |out| {
            crate::archive::write_docker_archive(&store, &names, out).map_err(std::io::Error::other)
        }),
    })
}

/// `POST /images/load`: loads an archive from the request body.
fn load(root: &Path, request: &Request) -> Result<Outcome> {
    let loaded = store(root)
        .load(request.take_body(), None)
        .map_err(|error| bad(format!("{error:#}")))?;
    let mut body = Vec::new();
    for reference in loaded {
        let line = if reference.starts_with("sha256:") {
            format!("Loaded image ID: {reference}\n")
        } else {
            format!("Loaded image: {reference}\n")
        };
        serde_json::to_writer(&mut body, &json!({ "stream": line }))?;
        body.push(b'\n');
    }
    Ok(Reply {
        status: 200,
        body,
        content_type: "application/json",
    }
    .into())
}

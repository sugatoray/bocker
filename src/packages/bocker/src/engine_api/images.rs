//! Image archives through the Engine API (slice E5): `GET /images/get` and
//! `/images/{name}/get` (save), `POST /images/load`, imports through
//! `POST /images/create?fromSrc=`, and `POST /build` (Docker's classic
//! builder API). Bodies stream from the client.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::json;

use super::platform::{self, Platforms};
use super::read::{image_not_found, store};
use super::write::{as_bad, bad, import_image};
use super::{Outcome, Query, Reply, percent_decode};
use crate::bridge::http::Request;

/// Routes image archive requests, or None for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    match (method, path) {
        ("GET", "/images/get") => Some(save(root, query, query.get_all("names"))),
        ("GET", path) => {
            let name = path
                .strip_prefix("/images/")?
                .strip_suffix("/get")
                .filter(|name| !name.is_empty())?;
            Some(save(root, query, vec![percent_decode(name)]))
        }
        ("POST", "/images/load") => Some(load(root, query, request)),
        ("POST", "/build") => Some(build(root, query, request)),
        ("POST", "/images/create") => {
            let source = query.get("fromSrc")?;
            Some(import_image(root, query, source, request.take_body()).map(Outcome::from))
        }
        _ => None,
    }
}

/// `GET /images/get`: a Docker image archive, streamed, with all platforms of
/// the images or only those of `platform`.
fn save(root: &Path, query: &Query, names: Vec<String>) -> Result<Outcome> {
    if names.is_empty() {
        return Err(bad("no image names were given"));
    }
    let platforms = Platforms::parse(query, "platform")?;
    let store = store(root);
    let index = store.index()?;
    for name in &names {
        let Ok(found) = index.resolve_reference(name) else {
            return Err(image_not_found(name));
        };
        let platforms = platforms.list();
        if !crate::image::save::provides(&index, &found, &platforms) {
            return Err(platform::missing(name, &platforms));
        }
    }
    Ok(Outcome::Stream {
        content_type: "application/x-tar",
        write: Box::new(move |out| {
            crate::image::save::write_docker_archive(&store, &names, &platforms.list(), out)
                .map_err(std::io::Error::other)
        }),
    })
}

/// `POST /images/load`: loads an archive from the request body, or only the
/// platforms in it that `platform` names.
fn load(root: &Path, query: &Query, request: &Request) -> Result<Outcome> {
    let platforms = Platforms::parse(query, "platform")?;
    let loaded = store(root)
        .load(request.take_body(), &platforms.list())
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

/// A JSON object parameter (`buildargs`, `labels`) as `KEY=VALUE` entries.
/// A null value is an argument the client left unset.
fn object_entries(query: &Query, name: &str) -> Result<Vec<String>> {
    let Some(text) = query.get(name).filter(|text| !text.is_empty()) else {
        return Ok(Vec::new());
    };
    let map: std::collections::BTreeMap<String, Option<String>> =
        serde_json::from_str(text).map_err(|e| bad(format!("invalid {name}: {e}")))?;
    Ok(map
        .into_iter()
        .filter_map(|(name, value)| Some(format!("{name}={}", value?)))
        .collect())
}

/// The `ulimits` parameter as `TYPE=SOFT:HARD` entries.
fn ulimits(query: &Query) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Ulimit {
        name: String,
        soft: i64,
        hard: i64,
    }
    let Some(text) = query.get("ulimits").filter(|text| !text.is_empty()) else {
        return Ok(Vec::new());
    };
    let limits: Option<Vec<Ulimit>> =
        serde_json::from_str(text).map_err(|e| bad(format!("invalid ulimits: {e}")))?;
    Ok(limits
        .unwrap_or_default()
        .into_iter()
        .map(|limit| format!("{}={}:{}", limit.name, limit.soft, limit.hard))
        .collect())
}

/// `POST /build`: builds from a tar context in the body with Bocker's
/// builder, streaming Docker's classic builder output.
fn build(root: &Path, query: &Query, request: &Request) -> Result<Outcome> {
    let tags: Vec<String> = query
        .get_all("t")
        .into_iter()
        .filter(|tag| !tag.is_empty())
        .collect();
    let labels = object_entries(query, "labels")?;
    let build_args = object_entries(query, "buildargs")?;
    let target = query
        .get("target")
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let quiet = matches!(query.get("q"), Some("1" | "true" | "True"));
    let pull = matches!(query.get("pull"), Some("1" | "true" | "True"));
    let no_cache = matches!(query.get("nocache"), Some("1" | "true" | "True"));
    let file = match query.get("dockerfile").filter(|f| !f.is_empty()) {
        Some(file) => Some(
            crate::image::layers::safe_relative(Path::new(file))
                .map_err(|e| bad(format!("invalid dockerfile path: {e:#}")))?,
        ),
        None => None,
    };
    let network = match query.get("networkmode") {
        Some("host") => "host",
        _ => "none",
    }
    .to_owned();
    let mut options = crate::builder::Build {
        tag: tags.clone(),
        target,
        labels,
        network,
        build_args,
        no_cache,
        pull,
        add_hosts: query
            .get_all("extrahosts")
            .into_iter()
            .filter(|host| !host.is_empty())
            .collect(),
        shm_size: query
            .get("shmsize")
            .filter(|size| !size.is_empty())
            .map(str::to_owned),
        ulimits: ulimits(query)?,
        // Secrets and SSH agents need BuildKit's session; the classic API
        // has no way to send them.
        ..Default::default()
    };
    options.step_settings().map_err(as_bad)?;
    let store = store(root);
    // The context lives in the store, outside any directory it names.
    let directory = tempfile::Builder::new()
        .prefix("build-context-")
        .tempdir_in(&store.root)?;
    let context: PathBuf = directory.path().join("context");
    std::fs::create_dir(&context)?;
    tar::Archive::new(crate::image::layers::decoded(request.take_body())?)
        .unpack(&context)
        .map_err(|e| bad(format!("invalid build context: {e}")))?;
    options.file = file.map(|file| context.join(file));
    options.context = context;
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            let _directory = directory;
            let mut send = |line: serde_json::Value| -> std::io::Result<()> {
                serde_json::to_writer(&mut *out, &line)?;
                out.write_all(b"\n")?;
                out.flush()
            };
            let mut lines = Vec::new();
            let result = crate::builder::build_with(&store, &options, &mut |step| {
                lines.push(json!({ "stream": format!("{step}\n") }));
            });
            // `q` (`docker build -q`): no progress, only the image ID.
            if !quiet {
                for line in lines {
                    send(line)?;
                }
            }
            match result {
                Ok(id) if quiet => {
                    send(json!({ "aux": { "ID": id } }))?;
                    send(json!({ "stream": format!("{id}\n") }))
                }
                Ok(id) => {
                    send(json!({ "aux": { "ID": id } }))?;
                    let short: String = id.trim_start_matches("sha256:").chars().take(12).collect();
                    send(json!({ "stream": format!("Successfully built {short}\n") }))?;
                    for tag in &tags {
                        send(json!({ "stream": format!("Successfully tagged {tag}\n") }))?;
                    }
                    Ok(())
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    send(json!({ "errorDetail": { "message": message }, "error": message }))
                }
            }
        }),
    })
}

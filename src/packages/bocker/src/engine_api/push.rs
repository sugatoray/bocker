//! Registry logins and pushes through the Engine API (slice E5): `POST /auth`
//! checks a login without saving it, as `dockerd` does (the Docker client
//! keeps its own), and `POST /images/{name}/push` streams Docker's progress.

use std::path::Path;

use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use super::platform::Platforms;
use super::pull::{bar, client_credentials, loopback, short};
use super::read::store;
use super::write::{bad, parse_body};
use super::{ApiError, Outcome, Query, Reply, percent_decode};
use crate::bridge::http::Request;
use crate::registry::auth::Credentials;
use crate::registry::{LoginRefused, PushEvent, local_tags, push_image_with, try_login};

/// Routes `/auth` and pushes, or None for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    if method != "POST" {
        return None;
    }
    if path == "/auth" {
        return Some(auth(&request.body).map(Outcome::from));
    }
    let name = path
        .strip_prefix("/images/")?
        .strip_suffix("/push")
        .filter(|name| !name.is_empty())?;
    Some(push(root, &percent_decode(name), query, request))
}

#[derive(Deserialize)]
struct Login {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default, rename = "serveraddress")]
    server: String,
}

/// The registry a login names: `https://index.docker.io/v1/` is Docker
/// Hub, and a scheme or path around a host is dropped.
fn registry_name(server: &str) -> String {
    let host = server
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let host = host.split('/').next().unwrap_or(host);
    match host {
        "" | "index.docker.io" | "registry-1.docker.io" => "docker.io".to_owned(),
        host => host.to_owned(),
    }
}

/// `POST /auth`
fn auth(body: &[u8]) -> Result<Reply> {
    let login: Login = serde_json::from_value(parse_body(body)?).map_err(|e| bad(e.to_string()))?;
    if login.username.is_empty() || login.password.is_empty() {
        return Err(bad("a username and password are required"));
    }
    let registry = registry_name(&login.server);
    let credentials = Credentials {
        username: login.username,
        password: login.password,
    };
    match try_login(&registry, loopback(&registry), &credentials) {
        Ok(_) => Ok(Reply::json(
            200,
            json!({ "Status": "Login Succeeded", "IdentityToken": "" }),
        )),
        Err(error) => match error.downcast_ref::<LoginRefused>() {
            Some(refused) if matches!(refused.status, 401 | 403) => {
                Err(ApiError::new(401, refused.to_string()).into())
            }
            _ => Err(ApiError::new(500, format!("{error:#}")).into()),
        },
    }
}

fn layer_line(status: &str, digest: &str) -> Value {
    json!({ "status": status, "progressDetail": {}, "id": short(digest) })
}

/// The local tags of `name`'s repository, in order: the one asked for, or
/// all of them when no tag is given (`docker push --all-tags`).
fn tags_to_push(root: &Path, name: &str, tag: Option<&str>) -> Result<Vec<String>> {
    let index = store(root).index()?;
    if let Some(tag) = tag {
        let found = index.resolve_reference(&format!("{name}:{tag}")).is_ok();
        return Ok(if found {
            vec![tag.to_owned()]
        } else {
            Vec::new()
        });
    }
    let repository = crate::image::reference::Reference::parse(name);
    Ok(repository.map_or_else(|_| Vec::new(), |repository| local_tags(&index, &repository)))
}

/// `POST /images/{name}/push`
fn push(root: &Path, name: &str, query: &Query, request: &Request) -> Result<Outcome> {
    let platforms = Platforms::parse(query, "platform")?;
    let tags = tags_to_push(root, name, query.get("tag").filter(|tag| !tag.is_empty()))?;
    if tags.is_empty() {
        return Err(ApiError::new(
            404,
            format!("An image does not exist locally with the tag: {name}"),
        )
        .into());
    }
    let store = store(root);
    let credentials = client_credentials(request.header("x-registry-auth"));
    let registry = crate::image::reference::Reference::parse(name)
        .map(|reference| reference.registry)
        .unwrap_or_default();
    let insecure = loopback(&registry);
    let name = name.to_owned();
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            let mut send = |line: Value| -> std::io::Result<()> {
                serde_json::to_writer(&mut *out, &line)?;
                out.write_all(b"\n")?;
                out.flush()
            };
            send(json!({ "status": format!("The push refers to repository [{name}]") }))?;
            for tag in tags {
                let mut lines = Vec::new();
                let result = push_image_with(
                    &store,
                    &format!("{name}:{tag}"),
                    platforms.list().first(),
                    insecure,
                    credentials.clone(),
                    &mut |event| match event {
                        PushEvent::Layers(layers) => {
                            lines.extend(layers.iter().map(|l| layer_line("Preparing", l)));
                        }
                        PushEvent::Exists(layer) => {
                            lines.push(layer_line("Layer already exists", layer));
                        }
                        PushEvent::Uploading(layer, size) => lines.push(json!({
                            "status": "Pushing",
                            "progressDetail": { "current": size, "total": size },
                            "progress": bar(size, size),
                            "id": short(layer),
                        })),
                        PushEvent::Pushed(layer) => lines.push(layer_line("Pushed", layer)),
                    },
                );
                for line in lines.drain(..) {
                    send(line)?;
                }
                match result {
                    Ok(pushed) => {
                        send(json!({
                            "status": format!("{tag}: digest: {} size: {}", pushed.digest, pushed.size)
                        }))?;
                        if let Some(index) = pushed.instead_of {
                            send(json!({
                                "progressDetail": {},
                                "aux": {
                                    "manifestPushedInsteadOfIndex": true,
                                    "originalIndex": { "digest": index },
                                    "selectedManifest": { "digest": pushed.digest },
                                },
                            }))?;
                        }
                        send(json!({
                            "progressDetail": {},
                            "aux": { "Tag": tag, "Digest": pushed.digest, "Size": pushed.size },
                        }))?;
                    }
                    Err(error) => {
                        let message = format!("{error:#}");
                        return send(
                            json!({ "errorDetail": { "message": message }, "error": message }),
                        );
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
    fn names_the_registry_a_login_is_for() {
        assert_eq!(registry_name("https://index.docker.io/v1/"), "docker.io");
        assert_eq!(registry_name(""), "docker.io");
        assert_eq!(registry_name("127.0.0.1:5000"), "127.0.0.1:5000");
        assert_eq!(registry_name("http://localhost:5000/v2/"), "localhost:5000");
    }
}

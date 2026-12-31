use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Value, json};
use tiny_http::{Method, Request, Response, ResponseBox};

use super::{
    ApiResult, Failure, Role, add_header, authorize, data::Data, empty, endpoint_not_found, header,
    json_response, validate_repo,
};
use crate::desktop::ui::fonts;
use crate::image::reference::{valid_tag, validate_digest};

const HTML: &str = include_str!("ui/index.html");
const STYLES: &str = include_str!("ui/registry.css");
const SCRIPT: &str = include_str!("ui/registry.js");
// The browser interface (`bocker ui`) has the same themes, and their fonts.
const THEME_STYLES: &str = include_str!("../desktop/ui/theme.css");
const THEME_SCRIPT: &str = include_str!("../desktop/ui/theme.js");

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Variant {
    platform: String,
    image_id: String,
    size: u64,
    layers: usize,
    labels: BTreeMap<String, String>,
}

pub fn route(
    request: &Request,
    data: &Data,
    path: &str,
    query: &str,
    require_grants: bool,
) -> ApiResult<ResponseBox> {
    let delete = path == "/api/image" && request.method() == &Method::Delete;
    if !delete && !matches!(request.method(), Method::Get | Method::Head) {
        return Err(endpoint_not_found());
    }
    match path {
        "/" => Ok(asset(HTML, "text/html; charset=utf-8")),
        "/registry.css" => Ok(asset(STYLES, "text/css; charset=utf-8")),
        "/registry.js" => Ok(asset(SCRIPT, "text/javascript; charset=utf-8")),
        "/theme.css" => Ok(asset(THEME_STYLES, "text/css; charset=utf-8")),
        "/theme.js" => Ok(asset(THEME_SCRIPT, "text/javascript; charset=utf-8")),
        "/api/repositories" => {
            let access = authorize(request, data, false, require_grants)?;
            let index = data.index()?;
            let repositories: Vec<_> = index
                .repositories
                .iter()
                .filter(|(name, repo)| !repo.tags.is_empty() && access.permits(name, Role::Read))
                .map(|(name, repo)| {
                    let tags: Vec<_> = repo.tags.iter().map(|(name, tag)| {
                        json!({"name":name,"digest":tag.digest,"updated":tag.updated})
                    }).collect();
                    json!({"name":name,"tags":tags})
                })
                .collect();
            Ok(json_response(200, json!({"repositories": repositories})))
        }
        "/api/image" => {
            let access = authorize(request, data, false, require_grants)?;
            let query: BTreeMap<_, _> = url::form_urlencoded::parse(query.as_bytes()).collect();
            let repo = query
                .get("repository")
                .map(|value| value.as_ref())
                .unwrap_or_default();
            let tag = query
                .get("tag")
                .map(|value| value.as_ref())
                .unwrap_or_default();
            validate_repo(repo)?;
            if !valid_tag(tag) {
                return Err(Failure::new(400, "TAG_INVALID", "invalid tag"));
            }
            if delete {
                access.require(repo, Role::Admin)?;
                let digest = header(request, "If-Match")
                    .and_then(|value| value.strip_prefix('"'))
                    .and_then(|value| value.strip_suffix('"'))
                    .filter(|digest| validate_digest(digest).is_ok())
                    .ok_or_else(|| {
                        Failure::new(428, "TAG_DIGEST_REQUIRED", "tag digest is required")
                    })?;
                data.delete_tag(repo, tag, Some(digest))?;
                return Ok(empty(202));
            }
            access.require(repo, Role::Read)?;
            image(data, repo, tag, access.permits(repo, Role::Admin))
        }
        _ => match fonts::find(path) {
            Some(font) => Ok(add_header(
                Response::from_data(font).boxed(),
                "Content-Type",
                fonts::TYPE,
            )),
            None => Err(endpoint_not_found()),
        },
    }
}

fn asset(content: &str, mime: &str) -> ResponseBox {
    let response = add_header(Response::from_string(content).boxed(), "Content-Type", mime);
    let response = add_header(response, "X-Content-Type-Options", "nosniff");
    add_header(
        response,
        "Content-Security-Policy",
        "default-src 'self'; object-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'",
    )
}

fn image(data: &Data, repo: &str, tag: &str, can_delete: bool) -> ApiResult<ResponseBox> {
    let (digest, manifest, _) = data.open_manifest(repo, tag)?;
    let mut pending = vec![digest.clone()];
    let mut visited = BTreeSet::new();
    let mut variants = Vec::new();
    while let Some(child) = pending.pop() {
        if !visited.insert(child.clone()) {
            continue;
        }
        let (_, _, file) = data.open_manifest(repo, &child)?;
        let document: Value = serde_json::from_reader(file).map_err(anyhow::Error::from)?;
        if let Some(entries) = document["manifests"].as_array() {
            pending.extend(
                entries
                    .iter()
                    .rev()
                    .filter_map(|entry| entry["digest"].as_str().map(str::to_owned)),
            );
        } else if let Some(variant) = variant(data, repo, &document)? {
            variants.push(variant);
        }
    }
    Ok(json_response(
        200,
        json!({
            "digest": digest, "mediaType": manifest.media_type, "variants": variants,
            "canDelete": can_delete,
        }),
    ))
}

fn variant(data: &Data, repo: &str, document: &Value) -> ApiResult<Option<Variant>> {
    let Some(digest) = document.pointer("/config/digest").and_then(Value::as_str) else {
        return Ok(None);
    };
    validate_digest(digest)?;
    let config: Value =
        serde_json::from_reader(data.open_blob(repo, digest)?).unwrap_or(Value::Null);
    let labels = config
        .pointer("/config/Labels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_owned())))
        .collect();
    let layers = document["layers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let size = layers
        .iter()
        .filter_map(|layer| layer["size"].as_u64())
        .fold(0_u64, u64::saturating_add);
    let platform = match (
        config["os"].as_str(),
        config["architecture"].as_str(),
        config["variant"].as_str(),
    ) {
        (Some(os), Some(arch), Some(variant)) if !variant.is_empty() => {
            format!("{os}/{arch}/{variant}")
        }
        (Some(os), Some(arch), _) => format!("{os}/{arch}"),
        _ => "Unspecified".to_owned(),
    };
    Ok(Some(Variant {
        platform,
        image_id: digest.to_owned(),
        size,
        layers: layers.len(),
        labels,
    }))
}

//! Slice E2: the read-only endpoints for images, containers, networks,
//! volumes and disk usage. Each answers from the same store the CLI uses.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat};
use serde_json::{Value, json};

use super::manifests::Manifests;
use super::platform::{self, Platforms};
use super::{ApiError, Query};
use crate::containers::user_namespace::where_permitted;
use crate::image::index::is_for;
use crate::image::list;
use crate::image::platform::ImagePlatform;
use crate::image::{created, layer_size};
use crate::store::{Image, Index, ResolvedImage, Store};

pub(super) fn store(root: &Path) -> Store {
    Store {
        root: root.to_path_buf(),
    }
}

/// `filters={"label":["a=b"]}`, also in the older `{"label":{"a=b":true}}`
/// form, checked against the keys an endpoint supports.
pub(super) fn filters(query: &Query, allowed: &[&str]) -> Result<BTreeMap<String, Vec<String>>> {
    let Some(text) = query.get("filters").filter(|text| !text.is_empty()) else {
        return Ok(BTreeMap::new());
    };
    let parsed: BTreeMap<String, Value> = serde_json::from_str(text)
        .map_err(|e| ApiError::new(400, format!("invalid filters: {e}")))?;
    let mut filters = BTreeMap::new();
    for (key, value) in parsed {
        if !allowed.contains(&key.as_str()) {
            return Err(ApiError::new(400, format!("invalid filter '{key}'")).into());
        }
        let values: Vec<String> = match value {
            Value::Array(values) => values
                .into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            Value::Object(values) => values
                .into_iter()
                .filter(|(_, on)| on.as_bool() == Some(true))
                .map(|(v, _)| v)
                .collect(),
            _ => return Err(ApiError::new(400, format!("invalid filter '{key}'")).into()),
        };
        filters.insert(key, values);
    }
    Ok(filters)
}

/// True if any value of the filter accepts the item, or there is no filter.
fn any(filters: &BTreeMap<String, Vec<String>>, key: &str, accepts: impl Fn(&str) -> bool) -> bool {
    filters
        .get(key)
        .is_none_or(|values| values.iter().any(|value| accepts(value)))
}

/// Whether an object has all the labels of the filters, as in Docker.
fn has_labels(filters: &BTreeMap<String, Vec<String>>, labels: &Value) -> bool {
    let mut wanted = filters.get("label").into_iter().flatten();
    wanted.all(|label| label_matches(labels, label))
}

/// `label=key` or `label=key=value` against a label map.
fn label_matches(labels: &Value, filter: &str) -> bool {
    match filter.split_once('=') {
        Some((key, value)) => labels[key].as_str() == Some(value),
        None => labels.get(filter).is_some(),
    }
}

fn truthy(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "True"))
}

/// The bytes of regular files under a path, also in folders that are closed to
/// this user. What nobody can read counts as empty.
pub(crate) fn tree_size(path: &Path) -> u64 {
    fn sum(path: &Path) -> Result<u64> {
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.is_dir() {
            return Ok(if metadata.is_file() {
                metadata.len()
            } else {
                0
            });
        }
        let entries = std::fs::read_dir(path)?;
        entries.map(|entry| sum(&entry?.path())).sum()
    }
    where_permitted(|| sum(path)).unwrap_or_else(|_| readable_size(path))
}

fn readable_size(path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !metadata.is_dir() {
        return if metadata.is_file() {
            metadata.len()
        } else {
            0
        };
    }
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| readable_size(&entry.path()))
                .sum()
        })
        .unwrap_or(0)
}

struct Sizes<'a> {
    store: &'a Store,
    layers: HashMap<String, u64>,
}

impl<'a> Sizes<'a> {
    fn new(store: &'a Store) -> Self {
        Self {
            store,
            layers: HashMap::new(),
        }
    }

    fn layer(&mut self, layer: &str) -> Result<u64> {
        if let Some(size) = self.layers.get(layer) {
            return Ok(*size);
        }
        let size = layer_size(&self.store.layer(layer))?;
        self.layers.insert(layer.to_owned(), size);
        Ok(size)
    }

    fn image(&mut self, image: &Image) -> Result<u64> {
        let mut total = 0_u64;
        for layer in &image.layers {
            total = total
                .checked_add(self.layer(layer)?)
                .context("image size overflow")?;
        }
        Ok(total)
    }

    fn images(&mut self, images: &[&Image]) -> Result<u64> {
        images.iter().map(|image| self.image(image)).sum()
    }
}

fn unix_time(image: &Image) -> i64 {
    created(image).map_or(0, |at| at.timestamp())
}

fn image_summary(
    image: &Image,
    tags: &[&str],
    digests: &[&str],
    size: u64,
    containers: i64,
) -> Value {
    json!({
        "Id": image.id,
        "ParentId": "",
        "RepoTags": tags,
        "RepoDigests": digests,
        "Created": unix_time(image),
        "Size": size,
        "SharedSize": -1,
        "Labels": image.config["config"]["Labels"].as_object().cloned().unwrap_or_default(),
        "Containers": containers,
    })
}

/// `GET /images/json`
pub(super) fn images(root: &Path, query: &Query) -> Result<Value> {
    let filters = filters(
        query,
        &["dangling", "label", "reference", "before", "since", "until"],
    )?;
    let store = store(root);
    let _lock = store.lock()?;
    let index = store.index()?;
    let flat: Vec<String> = filters
        .iter()
        .flat_map(|(key, values)| values.iter().map(move |value| format!("{key}={value}")))
        .collect();
    let selected = list::select(&index, &flat).map_err(|e| ApiError::new(400, format!("{e:#}")))?;
    let mut manifests = truthy(query.get("manifests"))
        .then(|| Manifests::new(&store, &index))
        .transpose()?;
    let mut sizes = Sizes::new(&store);
    let mut summaries = Vec::new();
    for found in selected {
        let digests = index.repo_digests(&found.image.id);
        let size = sizes.images(&found.platforms)?;
        let mut summary = image_summary(found.image, &found.names, &digests, size, -1);
        if let Some(manifests) = &mut manifests {
            summary["Manifests"] = manifests.of(&found)?;
        }
        summaries.push(summary);
    }
    Ok(Value::Array(summaries))
}

/// Docker's not-found name: a bare repository means its `latest` tag.
pub(super) fn image_not_found(name: &str) -> anyhow::Error {
    let last = name.rsplit('/').next().unwrap_or(name);
    let id_like = name.starts_with("sha256:")
        || (name.len() >= 12 && name.bytes().all(|b| b.is_ascii_hexdigit()));
    let shown = if last.contains(':') || name.contains('@') || id_like {
        name.to_owned()
    } else {
        format!("{name}:latest")
    };
    ApiError::new(404, format!("No such image: {shown}")).into()
}

fn find_image<'a>(index: &'a Index, name: &str) -> Result<ResolvedImage<'a>> {
    // `repository@sha256:...` as a registry named the image.
    let by_digest = || {
        index
            .digests
            .iter()
            .find(|(_, names)| names.contains(name))
            .and_then(|(id, _)| index.images.get(id))
            .map(|image| ResolvedImage {
                image,
                reference: None,
            })
    };
    match index.lookup(name) {
        Ok(Some(resolved)) => Ok(resolved),
        _ if name.contains('@') && by_digest().is_some() => Ok(by_digest().expect("found")),
        Ok(None) => Err(image_not_found(name)),
        Err(error) if format!("{error:#}").contains("ambiguous") => {
            Err(ApiError::new(400, format!("{error:#}")).into())
        }
        Err(_) => Err(image_not_found(name)),
    }
}

/// The image for the platform that a request names, or else the one that the
/// name stands for.
fn for_platform<'a>(
    index: &'a Index,
    found: ResolvedImage<'a>,
    name: &str,
    platform: Option<&ImagePlatform<'_>>,
) -> Result<&'a Image> {
    let image = index.for_platform(found, platform).image;
    match platform {
        Some(wanted) if !is_for(image, wanted) => {
            Err(platform::missing(name, std::slice::from_ref(wanted)))
        }
        _ => Ok(image),
    }
}

fn tags<'a>(index: &'a Index, image: &Image) -> Vec<&'a str> {
    index
        .tags
        .iter()
        .filter(|(_, id)| **id == image.id)
        .map(|(name, _)| name.as_str())
        .collect()
}

/// `GET /images/{name}/json`, for one of the image's platforms if it has
/// `platform`.
pub(super) fn image(
    root: &Path,
    name: &str,
    platform: Option<&ImagePlatform<'_>>,
) -> Result<Value> {
    let store = store(root);
    let _lock = store.lock()?;
    let index = store.index()?;
    let found = find_image(&index, name)?;
    let named = found.image;
    let platforms = index.platforms(&found);
    let image = for_platform(&index, found, name, platform)?;
    let size = match platform {
        Some(_) => Sizes::new(&store).image(image)?,
        None => Sizes::new(&store).images(&platforms)?,
    };
    let config = &image.config;
    let mut document = json!({
        "Id": image.id,
        "RepoTags": tags(&index, named),
        "RepoDigests": index.repo_digests(&named.id),
        "Parent": "",
        // As Docker does: the last history entry's comment, unless the
        // config has its own.
        "Comment": config["comment"]
            .as_str()
            .filter(|text| !text.is_empty())
            .or_else(|| config["history"].as_array()?.last()?["comment"].as_str())
            .unwrap_or_default(),
        "Created": created(image)
            .map(|at| at.to_rfc3339_opts(SecondsFormat::Nanos, true))
            .unwrap_or_default(),
        "DockerVersion": "",
        "Author": config["author"].as_str().unwrap_or_default(),
        "Config": config["config"],
        "Architecture": config["architecture"],
        "Os": config["os"],
        "Size": size,
        "GraphDriver": { "Name": "bocker", "Data": null },
        "RootFS": {
            "Type": "layers",
            "Layers": config["rootfs"]["diff_ids"].as_array().cloned().unwrap_or_default(),
        },
        "Metadata": { "LastTagTime": "0001-01-01T00:00:00Z" },
    });
    if let Some(variant) = config["variant"].as_str() {
        document["Variant"] = json!(variant);
    }
    Ok(document)
}

/// `GET /images/{name}/history`, newest first, as `docker history` shows it.
fn history(root: &Path, name: &str, platform: Option<&ImagePlatform<'_>>) -> Result<Value> {
    let store = store(root);
    let _lock = store.lock()?;
    let index = store.index()?;
    let found = find_image(&index, name)?;
    let tags = tags(&index, found.image);
    let image = for_platform(&index, found, name, platform)?;
    let mut sizes = Sizes::new(&store);
    let entries = image.config["history"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let empty = |entry: &Value| entry["empty_layer"] == true;
    let mapped = entries.iter().filter(|entry| !empty(entry)).count() == image.layers.len();
    let mut layers = image.layers.iter().rev();
    let mut rows = Vec::new();
    for (position, entry) in entries.iter().rev().enumerate() {
        let size = if empty(entry) || !mapped {
            0
        } else {
            match layers.next() {
                Some(layer) => sizes.layer(layer)?,
                None => 0,
            }
        };
        rows.push(json!({
            "Id": if position == 0 { image.id.as_str() } else { "<missing>" },
            "Created": entry["created"]
                .as_str()
                .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
                .map_or(0, |at| at.timestamp()),
            "CreatedBy": entry["created_by"].as_str().unwrap_or_default(),
            "Tags": if position == 0 { json!(tags) } else { Value::Null },
            "Size": size,
            "Comment": entry["comment"].as_str().unwrap_or_default(),
        }));
    }
    if rows.is_empty() {
        // An image without history still has its layers.
        rows.push(json!({
            "Id": image.id,
            "Created": unix_time(image),
            "CreatedBy": "",
            "Tags": tags,
            "Size": sizes.image(image)?,
            "Comment": "",
        }));
    }
    Ok(Value::Array(rows))
}

/// `GET /containers/json`
pub(super) fn containers(root: &Path, query: &Query) -> Result<Value> {
    let filters = filters(query, &crate::containers::engine::FILTER_KEYS)?;
    let all = truthy(query.get("all"));
    let limit = match query.get("limit").filter(|limit| !limit.is_empty()) {
        Some(limit) => limit
            .parse::<i64>()
            .map_err(|_| ApiError::new(400, format!("invalid limit {limit:?}")))?,
        None => 0,
    };
    // Zero and negative limits mean none.
    let limit = usize::try_from(limit).ok().filter(|limit| *limit > 0);
    let store = store(root);
    let mut containers = store.engine_containers(&filters, all, limit)?;
    if query.flag("size", false) {
        let mut sized = Vec::new();
        for mut container in containers {
            match add_sizes(&store, &mut container) {
                Ok(()) => sized.push(container),
                // A container can be removed after it was listed.
                Err(_)
                    if container["Id"]
                        .as_str()
                        .is_none_or(|id| store.resolve_container(id).is_err()) => {}
                Err(error) => return Err(error),
            }
        }
        containers = sized;
    }
    Ok(Value::Array(containers))
}

/// Adds the sizes of a container's own files and of all its files.
fn add_sizes(store: &Store, container: &mut Value) -> Result<()> {
    let _lock = store.lock()?;
    let id = container["Id"].as_str().context("a container has an ID")?;
    let (own, image) = store.container_sizes(id)?;
    container["SizeRw"] = json!(own);
    container["SizeRootFs"] = json!(own + image.unwrap_or(0));
    Ok(())
}

/// `GET /containers/{id}/json`
pub(super) fn container(root: &Path, reference: &str, size: bool) -> Result<Value> {
    let store = store(root);
    let mut document = store
        .engine_container(reference)?
        .ok_or_else(|| ApiError::new(404, format!("No such container: {reference}")))?;
    if size {
        add_sizes(&store, &mut document)?;
    }
    Ok(document)
}

/// A network as JSON. Predefined networks have no creation time, which the
/// Docker CLI can't parse, so they get Docker's zero time.
fn network_value(network: &crate::networks::Network) -> Result<Value> {
    let mut value = serde_json::to_value(network)?;
    if network.created.is_empty() {
        value["Created"] = json!("0001-01-01T00:00:00Z");
    }
    Ok(value)
}

/// `GET /networks`
pub(super) fn networks(root: &Path, query: &Query) -> Result<Value> {
    let filters = filters(
        query,
        &["name", "id", "driver", "label", "type", "scope", "dangling"],
    )?;
    for value in filters.get("dangling").into_iter().flatten() {
        if !matches!(value.as_str(), "true" | "1" | "false" | "0") {
            return Err(ApiError::new(400, format!("invalid filter 'dangling={value}'")).into());
        }
    }
    let mut listed = Vec::new();
    for network in store(root).networks()? {
        let builtin = crate::networks::is_predefined(&network.name);
        let value = network_value(&network)?;
        if any(&filters, "name", |v| network.name.contains(v))
            && any(&filters, "id", |v| network.id.starts_with(v))
            && any(&filters, "driver", |v| network.driver == v)
            && any(&filters, "scope", |v| network.scope == v)
            && has_labels(&filters, &value["Labels"])
            && any(&filters, "type", |v| {
                (v == "builtin" && builtin) || (v == "custom" && !builtin)
            })
            // Dangling: a user-defined network no container uses.
            && any(&filters, "dangling", |v| {
                let dangling = !builtin && network.containers.is_empty();
                dangling == matches!(v, "true" | "1")
            })
        {
            listed.push(value);
        }
    }
    Ok(Value::Array(listed))
}

/// `GET /networks/{id}`
pub(super) fn network(root: &Path, reference: &str) -> Result<Value> {
    match store(root).find_network(reference) {
        Ok(network) => network_value(&network),
        Err(error) if format!("{error:#}").contains("ambiguous") => {
            Err(ApiError::new(400, format!("{error:#}")).into())
        }
        Err(_) => Err(ApiError::new(404, format!("network {reference} not found")).into()),
    }
}

/// `GET /volumes`
pub(super) fn volumes(root: &Path, query: &Query) -> Result<Value> {
    let filters = filters(query, &["name", "driver", "label", "dangling"])?;
    let store = store(root);
    let users = store.volume_users()?;
    let mut listed = Vec::new();
    for volume in store.volumes()? {
        let used = users.get(&volume.name).is_some_and(|u| !u.is_empty());
        let value = serde_json::to_value(&volume)?;
        if any(&filters, "name", |v| volume.name.contains(v))
            && any(&filters, "driver", |v| volume.driver == v)
            && has_labels(&filters, &value["Labels"])
            && any(&filters, "dangling", |v| match v {
                "true" | "1" => !used,
                "false" | "0" => used,
                _ => false,
            })
        {
            listed.push(value);
        }
    }
    Ok(json!({ "Volumes": listed, "Warnings": [] }))
}

/// `GET /volumes/{name}`
pub(super) fn volume(root: &Path, name: &str) -> Result<Value> {
    let found = crate::volumes::validate_name(name)
        .ok()
        .and_then(|()| store(root).volume(name).transpose())
        .transpose()?;
    match found {
        Some(volume) => Ok(serde_json::to_value(volume)?),
        None => Err(ApiError::new(404, format!("get {name}: no such volume")).into()),
    }
}

/// What a store holds on disk.
pub(crate) struct DiskUsage {
    /// The `GET /system/df` document.
    pub document: Value,
    /// Bytes of the layers that only images without containers use.
    pub unused_layers: u64,
}

/// `GET /system/df`
pub(crate) fn disk_usage(root: &Path) -> Result<DiskUsage> {
    let store = store(root);
    let records = store.container_records()?;
    let mut per_image: HashMap<&str, i64> = HashMap::new();
    for record in &records {
        *per_image.entry(record.image_id.as_str()).or_default() += 1;
    }
    let _lock = store.lock()?;
    let mut images = Vec::new();
    let (mut layers_size, mut unused_layers) = (0_u64, 0_u64);
    {
        let index = store.index()?;
        let mut sizes = Sizes::new(&store);
        let selected = list::select(&index, &[])?;
        // For each layer, how many images have it, and whether one of them
        // has a container.
        let mut layers: HashMap<&str, (usize, bool)> = HashMap::new();
        let containers = |found: &list::SelectedImage<'_>| -> i64 {
            let images = found.platforms.iter();
            images
                .filter_map(|image| per_image.get(image.id.as_str()))
                .sum()
        };
        for found in &selected {
            let used = containers(found) > 0;
            let own = found.platforms.iter().flat_map(|image| &image.layers);
            for layer in own.collect::<BTreeSet<_>>() {
                let entry = layers.entry(layer).or_default();
                entry.0 += 1;
                entry.1 |= used;
            }
        }
        for found in &selected {
            let size = sizes.images(&found.platforms)?;
            let digests = index.repo_digests(&found.image.id);
            let mut summary =
                image_summary(found.image, &found.names, &digests, size, containers(found));
            let mut shared = 0_u64;
            for layer in found.platforms.iter().flat_map(|image| &image.layers) {
                if layers[layer.as_str()].0 > 1 {
                    shared += sizes.layer(layer)?;
                }
            }
            summary["SharedSize"] = json!(shared);
            images.push(summary);
        }
        for (layer, size) in &sizes.layers {
            layers_size += size;
            if !layers[layer.as_str()].1 {
                unused_layers += size;
            }
        }
    }
    let mut containers = Vec::new();
    for mut summary in store.engine_containers(&BTreeMap::new(), true, None)? {
        let id = summary["Id"].as_str().unwrap_or_default().to_owned();
        let (own, image) = store.container_sizes(&id)?;
        summary["SizeRw"] = json!(own);
        summary["SizeRootFs"] = json!(own + image.unwrap_or(0));
        containers.push(summary);
    }
    let users = store.volume_users()?;
    let mut volumes = Vec::new();
    for volume in store.volumes()? {
        let mut value = serde_json::to_value(&volume)?;
        value["UsageData"] = json!({
            "Size": tree_size(&volume.mountpoint),
            "RefCount": users.get(&volume.name).map_or(0, Vec::len),
        });
        volumes.push(value);
    }
    let document = json!({
        "LayersSize": layers_size,
        "Images": images,
        "Containers": containers,
        "Volumes": volumes,
        "BuildCache": crate::builder::cache::list(root)?
            .iter()
            .map(crate::builder::cache::Entry::to_json)
            .collect::<Vec<_>>(),
    });
    Ok(DiskUsage {
        document,
        unused_layers,
    })
}

/// Routes `GET` requests for one object by name, or `None` for other paths.
pub(super) fn object(root: &Path, path: &str, query: &Query) -> Option<Result<Value>> {
    let decoded = |text: &str| super::percent_decode(text);
    if let Some(rest) = path.strip_prefix("/images/") {
        if let Some(name) = rest.strip_suffix("/json") {
            let platforms = Platforms::parse(query, "platform");
            return Some(
                platforms
                    .and_then(|platforms| image(root, &decoded(name), platforms.list().first())),
            );
        }
        if let Some(name) = rest.strip_suffix("/history") {
            let platforms = Platforms::parse(query, "platform");
            return Some(
                platforms
                    .and_then(|platforms| history(root, &decoded(name), platforms.list().first())),
            );
        }
        return None;
    }
    if let Some(rest) = path.strip_prefix("/containers/") {
        let name = rest.strip_suffix("/json")?;
        return (!name.contains('/') || name.starts_with('/'))
            .then(|| container(root, &decoded(name), query.flag("size", false)));
    }
    if let Some(name) = path.strip_prefix("/networks/") {
        return (!name.is_empty() && !name.contains('/')).then(|| network(root, &decoded(name)));
    }
    if let Some(name) = path.strip_prefix("/volumes/") {
        return (!name.is_empty() && !name.contains('/')).then(|| volume(root, &decoded(name)));
    }
    None
}

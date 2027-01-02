//! The `Manifests` of `GET /images/json?manifests=1`, from which Docker's
//! client draws `docker images --tree`.

use std::collections::HashMap;

use anyhow::Result;
use serde_json::{Value, json};

use crate::image::list::{ContentSizes, Manifest, SelectedImage};
use crate::store::{Index, Store};

pub(super) struct Manifests<'a> {
    sizes: ContentSizes<'a>,
    /// The containers of each image, by their IDs.
    containers: HashMap<String, Vec<String>>,
}

impl<'a> Manifests<'a> {
    pub fn new(store: &'a Store, index: &'a Index) -> Result<Self> {
        let mut containers: HashMap<String, Vec<String>> = HashMap::new();
        for record in store.container_records()? {
            let ids = containers.entry(record.image_id).or_default();
            ids.push(record.id);
        }
        Ok(Self {
            sizes: ContentSizes::new(store, index),
            containers,
        })
    }

    pub fn of(&mut self, found: &SelectedImage<'a>) -> Result<Value> {
        let manifests = self.sizes.manifests(found.image, found.whole)?;
        let documents = manifests.iter().map(|manifest| self.document(manifest));
        Ok(documents.collect())
    }

    fn document(&self, manifest: &Manifest<'a>) -> Value {
        let attests = manifest.part.and_then(|part| part.attests());
        // As in `bocker images --tree`, the compressed layers are not counted
        // again with the unpacked files.
        let total = match attests {
            Some(_) => manifest.content,
            None => manifest.unpacked,
        };
        let mut document = json!({
            "ID": manifest.digest(),
            "Descriptor": manifest.part.map_or_else(
                || json!({
                    "mediaType": "application/vnd.oci.image.manifest.v1+json",
                    "digest": manifest.digest(),
                    "size": 0,
                }),
                |part| part.descriptor.clone(),
            ),
            "Available": manifest.is_stored(),
            "Size": { "Content": manifest.content, "Total": total },
            "Kind": if attests.is_some() { "attestation" } else { "image" },
        });
        if let Some(subject) = attests {
            document["AttestationData"] = json!({ "For": subject });
            return document;
        }
        let mut platform = serde_json::Map::new();
        for key in ["architecture", "os", "os.version", "os.features", "variant"] {
            let value = manifest.platform().and_then(|platform| platform.get(key));
            if let Some(value) = value.filter(|value| !value.is_null() && *value != "") {
                platform.insert(key.to_owned(), value.clone());
            }
        }
        let containers = manifest
            .image
            .and_then(|image| self.containers.get(&image.id));
        document["ImageData"] = json!({
            "Platform": platform,
            "Size": { "Unpacked": manifest.unpacked },
            "Containers": containers,
        });
        document
    }
}

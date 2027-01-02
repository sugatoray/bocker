//! Multi-platform images: the index that a registry or an archive gave, kept
//! as it was, with the platforms of it that are in the store.
//!
//! A tag still names one image in `Index::tags`, the one for this computer if
//! it is there. `Index::index_tags` adds the whole index to the tag. An older
//! Bocker reads the same file, and sees only the one image.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    image::platform::ImagePlatform,
    image::reference::id_prefix,
    store::{Image, Index, ResolvedImage},
};

/// The digest of bytes, as registries write it.
pub fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Deserialize, Serialize)]
pub struct MultiImage {
    pub media_type: String,
    pub parts: Vec<Part>,
}

/// One manifest of an index.
#[derive(Clone, Deserialize, Serialize)]
pub struct Part {
    /// What the index says about the manifest, unchanged.
    pub descriptor: Value,
    /// The image's ID, if this platform is in the store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The layers that the manifest names, as files in `layers/`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<String>,
    /// The manifest, and for an attestation all that belongs to it, as
    /// digests in `blobs/`. Empty if the store doesn't have them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blobs: Vec<String>,
}

impl Part {
    pub fn digest(&self) -> &str {
        self.descriptor["digest"].as_str().unwrap_or_default()
    }

    pub fn media_type(&self) -> &str {
        self.descriptor["mediaType"].as_str().unwrap_or_default()
    }

    pub fn is_stored(&self) -> bool {
        !self.blobs.is_empty()
    }

    /// The manifest that this one describes, if it is an attestation and no
    /// image.
    pub fn attests(&self) -> Option<&str> {
        attests(&self.descriptor)
    }
}

/// The annotations that make a manifest say something about another one.
pub const REFERENCE: &str = "vnd.docker.reference.type";
pub const SUBJECT: &str = "vnd.docker.reference.digest";

pub fn attests(descriptor: &Value) -> Option<&str> {
    let annotations = &descriptor["annotations"];
    (annotations[REFERENCE] == "attestation-manifest").then(|| annotations[SUBJECT].as_str())?
}

/// The platform in a descriptor or an image config, as it is written there.
pub fn platform_name(platform: &Value) -> Option<String> {
    let mut name = format!(
        "{}/{}",
        platform["os"].as_str()?,
        platform["architecture"].as_str()?
    );
    if let Some(variant) = platform["variant"].as_str().filter(|text| !text.is_empty()) {
        name = format!("{name}/{variant}");
    }
    Some(name)
}

/// An index to register, with the parts of it that came along.
pub struct StagedIndex {
    pub bytes: Vec<u8>,
    pub media_type: String,
    pub tags: Vec<String>,
    pub parts: Vec<StagedPart>,
    /// The image that the tags name if none is for this computer.
    pub fallback: String,
}

pub struct StagedPart {
    /// The manifest's digest.
    pub digest: String,
    pub image: Option<String>,
    /// The manifest first.
    pub blobs: Vec<Vec<u8>>,
}

impl MultiImage {
    pub fn parse(bytes: &[u8], media_type: &str) -> Result<Self> {
        let document: Value = serde_json::from_slice(bytes)?;
        let parts = document["manifests"]
            .as_array()
            .context("image index has no manifests")?
            .iter()
            .map(|descriptor| Part {
                descriptor: descriptor.clone(),
                image: None,
                layers: Vec::new(),
                blobs: Vec::new(),
            });
        Ok(Self {
            media_type: media_type.to_owned(),
            parts: parts.collect(),
        })
    }

    /// Whether every manifest of the index is in the store.
    pub fn is_complete(&self) -> bool {
        self.parts.iter().all(Part::is_stored)
    }

    fn has(&self, id: &str) -> bool {
        self.parts.iter().any(|part| part.is(id))
    }
}

impl Part {
    pub fn is(&self, id: &str) -> bool {
        self.image.as_deref() == Some(id)
    }
}

impl Index {
    /// The whole image of which a name or ID gave one platform. The ID that
    /// `images` shows stands for the whole image.
    pub fn whole(&self, found: &ResolvedImage<'_>) -> Option<(&str, &MultiImage)> {
        let tag = match found.reference {
            Some(tag) => tag,
            None => self
                .index_tags
                .keys()
                .find(|tag| self.tags.get(*tag) == Some(&found.image.id))?,
        };
        self.tagged(tag)
    }

    /// The whole image that a stored tag names.
    pub fn tagged(&self, tag: &str) -> Option<(&str, &MultiImage)> {
        let digest = self.index_tags.get(tag)?;
        Some((digest, self.indexes.get(digest)?))
    }

    /// The images of all stored platforms of `found`, in the index's order.
    pub fn platforms(&self, found: &ResolvedImage<'_>) -> Vec<&Image> {
        match self.whole(found) {
            Some((_, whole)) => self.images_of(whole),
            None => vec![&self.images[&found.image.id]],
        }
    }

    pub fn images_of(&self, whole: &MultiImage) -> Vec<&Image> {
        let ids = whole.parts.iter().filter_map(|part| part.image.as_ref());
        ids.filter_map(|id| self.images.get(id)).collect()
    }

    /// Looks up a name, and chooses the image for `platform` if the name is of
    /// a multi-platform image that has one. Otherwise the image is the one that
    /// the name stands for, whatever its platform is.
    pub fn lookup_for(
        &self,
        name: &str,
        platform: Option<&ImagePlatform<'_>>,
    ) -> Result<Option<ResolvedImage<'_>>> {
        let found = self.lookup(name)?;
        Ok(found.map(|found| self.for_platform(found, platform)))
    }

    /// The image for `platform` of a name that was looked up.
    pub fn for_platform<'a>(
        &'a self,
        mut found: ResolvedImage<'a>,
        platform: Option<&ImagePlatform<'_>>,
    ) -> ResolvedImage<'a> {
        if let Some(platform) = platform
            && !is_for(found.image, platform)
            && let Some(image) = self
                .platforms(&found)
                .into_iter()
                .find(|image| is_for(image, platform))
        {
            found.image = image;
        }
        found
    }

    /// The image with this digest of an index or of one of its manifests, or
    /// the start of it, as Docker names images.
    pub(crate) fn lookup_digest(&self, name: &str) -> Result<Option<&Image>> {
        // Short hexadecimal words are more likely meant as names.
        let Some(prefix) = id_prefix(name).filter(|prefix| !prefix.is_empty()) else {
            return Ok(None);
        };
        let start = format!("sha256:{prefix}");
        let mut found: BTreeMap<&str, &str> = BTreeMap::new();
        for (tag, digest) in &self.index_tags {
            if digest.starts_with(&start)
                && let Some(id) = self.tags.get(tag)
            {
                found.insert(digest, id);
            }
        }
        for part in self.indexes.values().flat_map(|whole| &whole.parts) {
            if let Some(id) = part.image.as_deref()
                && part.digest().starts_with(&start)
            {
                found.insert(part.digest(), id);
            }
        }
        ensure!(found.len() < 2, "image ID prefix {name} is ambiguous");
        Ok(found.values().next().and_then(|id| self.images.get(*id)))
    }

    /// The IDs of all images that belong to a tagged index.
    pub fn members(&self) -> BTreeSet<&str> {
        let tagged = self
            .index_tags
            .iter()
            .filter(|(tag, _)| self.tags.contains_key(*tag))
            .filter_map(|(_, digest)| self.indexes.get(digest));
        tagged
            .flat_map(|whole| &whole.parts)
            .filter_map(|part| part.image.as_deref())
            .collect()
    }

    /// The indexes and their tags, without what the tags and images no longer
    /// support.
    pub(crate) fn current_indexes(
        &self,
    ) -> (BTreeMap<String, MultiImage>, BTreeMap<String, String>) {
        let mut tags = self.index_tags.clone();
        tags.retain(|tag, digest| {
            self.tags.get(tag).is_some_and(|id| {
                self.images.contains_key(id)
                    && self.indexes.get(digest).is_some_and(|whole| whole.has(id))
            })
        });
        let used: BTreeSet<&String> = tags.values().collect();
        let mut indexes = self.indexes.clone();
        indexes.retain(|digest, _| used.contains(digest));
        for part in indexes.values_mut().flat_map(|whole| &mut whole.parts) {
            if let Some(id) = &part.image
                && !self.images.contains_key(id)
            {
                part.image = None;
                part.layers.clear();
                part.blobs.clear();
            }
        }
        (indexes, tags)
    }

    /// Adds the parts of `staged` to its index, and gives the index its tags.
    /// Their images are in `self` already. Returns the image that the tags
    /// name.
    pub(crate) fn register(&mut self, staged: &StagedIndex) -> Result<String> {
        let digest = digest_of(&staged.bytes);
        let mut whole = match self.indexes.remove(&digest) {
            Some(whole) => whole,
            None => MultiImage::parse(&staged.bytes, &staged.media_type)?,
        };
        for new in &staged.parts {
            for part in &mut whole.parts {
                if part.digest() != new.digest {
                    continue;
                }
                part.image.clone_from(&new.image);
                part.blobs = new.blobs.iter().map(|blob| digest_of(blob)).collect();
                if let Some(image) = new.image.as_ref().and_then(|id| self.images.get(id)) {
                    part.layers.clone_from(&image.layers);
                }
            }
        }
        let host = ImagePlatform::host();
        let id = self
            .images_of(&whole)
            .into_iter()
            .find(|image| is_for(image, &host))
            .map_or_else(|| staged.fallback.clone(), |image| image.id.clone());
        // Other tags of the index can now have the image for this computer.
        let tags = self.index_tags.iter().filter(|(_, of)| **of == digest);
        for tag in tags.map(|(tag, _)| tag.clone()).collect::<Vec<_>>() {
            if let Some(before) = self.tags.insert(tag, id.clone()) {
                self.move_digests(&digest, &before, &id);
            }
        }
        for tag in &staged.tags {
            let tag = self.set_reference(tag, &id);
            self.index_tags.insert(tag, digest.clone());
        }
        self.indexes.insert(digest, whole);
        Ok(id)
    }
}

impl Index {
    /// Removes one image. Names of a multi-platform image stand for the next
    /// platform of it that is stored. Returns the names that are gone, because
    /// nothing is left of their image.
    pub(crate) fn remove_image(&mut self, id: &str) -> Vec<String> {
        let tags = self.tags.iter().filter(|(_, value)| *value == id);
        let mut gone = Vec::new();
        for tag in tags.map(|(tag, _)| tag.clone()).collect::<Vec<_>>() {
            let next = self.tagged(&tag).and_then(|(digest, whole)| {
                let mut images = self.images_of(whole).into_iter();
                let next = images.find(|image| image.id != id)?;
                Some((digest.to_owned(), next.id.clone()))
            });
            if let Some((digest, next)) = next {
                self.move_digests(&digest, id, &next);
                self.tags.insert(tag, next);
            } else {
                self.tags.remove(&tag);
                gone.push(tag);
            }
        }
        self.images.remove(id);
        gone
    }

    /// The names that registries gave an index go to the image that now stands
    /// for it.
    fn move_digests(&mut self, index: &str, from: &str, to: &str) {
        if from == to {
            return;
        }
        let Some(names) = self.digests.get_mut(from) else {
            return;
        };
        let of_index = |name: &String| name.split_once('@').is_some_and(|(_, of)| of == index);
        let moved: Vec<String> = names
            .iter()
            .filter(|name| of_index(name))
            .cloned()
            .collect();
        names.retain(|name| !of_index(name));
        self.digests.entry(to.to_owned()).or_default().extend(moved);
    }
}

pub fn is_for(image: &Image, platform: &ImagePlatform<'_>) -> bool {
    ImagePlatform::from_config(&image.config).is_ok_and(|actual| actual.matches(platform))
}

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    image::index::{Part, REFERENCE, SUBJECT, StagedIndex, StagedPart},
    image::layers::Compression,
    image::platform::{ImagePlatform, names},
    image::reference::{Reference, parse_tag, validate_digest},
    image::save::{Content, Entry, SelectedImages, append_bytes},
    store::{ArchiveFiles, Image, Index, StagedImage, Store, archive_file, digest, read_json},
};

const LAYOUT: &[u8] = br#"{"imageLayoutVersion":"1.0.0"}"#;
pub const INDEX: &str = "application/vnd.oci.image.index.v1+json";
pub const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const CONFIG: &str = "application/vnd.oci.image.config.v1+json";
const TAR: &str = "application/vnd.oci.image.layer.v1.tar";
const GZIP: &str = "application/vnd.oci.image.layer.v1.tar+gzip";
const ZSTD: &str = "application/vnd.oci.image.layer.v1.tar+zstd";
const REF: &str = "org.opencontainers.image.ref.name";
/// The full name of an image, as Docker 29 writes it. Its `REF` has the tag
/// alone.
const NAME: &str = "io.containerd.image.name";
/// Attestations are kept as they are, but not if they are larger than this.
pub const RAW_LIMIT: u64 = 16 * 1024 * 1024;
pub const DOCKER_INDEX: &str = "application/vnd.docker.distribution.manifest.list.v2+json";
pub const DOCKER_MANIFEST: &str = "application/vnd.docker.distribution.manifest.v2+json";
const DOCKER_CONFIG: &str = "application/vnd.docker.container.image.v1+json";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    media_type: String,
    digest: String,
    size: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    annotations: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    platform: Option<Platform>,
}

impl Descriptor {
    fn new(media_type: &str, digest: String, size: u64) -> Self {
        Self {
            media_type: media_type.to_owned(),
            digest,
            size,
            annotations: BTreeMap::new(),
            platform: None,
        }
    }

    fn is_index(&self) -> bool {
        matches!(self.media_type.as_str(), INDEX | DOCKER_INDEX)
    }

    fn tag(&self) -> Option<String> {
        [NAME, REF]
            .iter()
            .find_map(|key| parse_tag(self.annotations.get(*key)?).ok())
    }

    /// The digest of the manifest that this one attests, if it does.
    fn attests(&self) -> Option<&String> {
        (self.annotations.get(REFERENCE)? == "attestation-manifest")
            .then(|| self.annotations.get(SUBJECT))?
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Platform {
    os: String,
    architecture: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant: Option<String>,
}

impl Platform {
    fn matches(&self, requested: &ImagePlatform<'_>) -> bool {
        ImagePlatform::normalized(&self.os, &self.architecture, self.variant.as_deref())
            .matches(requested)
    }
}

impl From<ImagePlatform<'_>> for Platform {
    fn from(platform: ImagePlatform<'_>) -> Self {
        Self {
            os: platform.os.to_owned(),
            architecture: platform.architecture.to_owned(),
            variant: platform.variant.map(str::to_owned),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImageIndex {
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
    manifests: Vec<Descriptor>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact_type: Option<String>,
    config: Descriptor,
    layers: Vec<Descriptor>,
}

fn blob_path(digest: &str) -> Result<String> {
    validate_digest(digest).context("invalid OCI blob digest")?;
    Ok(format!("blobs/sha256/{}", &digest["sha256:".len()..]))
}

fn verified_blob<'a>(files: &'a ArchiveFiles, descriptor: &Descriptor) -> Result<&'a Path> {
    let name = blob_path(&descriptor.digest)?;
    let path = archive_file(files, Path::new(&name))?.path();
    ensure!(
        path.metadata()?.len() == descriptor.size,
        "OCI blob size mismatch for {}",
        descriptor.digest
    );
    ensure!(
        format!("sha256:{}", digest(File::open(path)?)?) == descriptor.digest,
        "OCI blob digest mismatch for {}",
        descriptor.digest
    );
    Ok(path)
}

fn read_index(path: &Path) -> Result<ImageIndex> {
    let index: ImageIndex = read_json(path).context("read OCI image index")?;
    ensure!(
        index.schema_version == 2,
        "unsupported OCI image index schema"
    );
    Ok(index)
}

fn expected_compression(media_type: &str) -> Result<Compression> {
    match media_type {
        TAR
        | "application/vnd.oci.image.layer.nondistributable.v1.tar"
        | "application/vnd.docker.image.rootfs.diff.tar" => Ok(Compression::Plain),
        GZIP
        | "application/vnd.oci.image.layer.nondistributable.v1.tar+gzip"
        | "application/vnd.docker.image.rootfs.diff.tar.gzip"
        | "application/vnd.docker.image.rootfs.foreign.diff.tar.gzip" => Ok(Compression::Gzip),
        ZSTD | "application/vnd.oci.image.layer.nondistributable.v1.tar+zstd" => {
            Ok(Compression::Zstd)
        }
        _ => bail!("unsupported OCI layer media type {media_type}"),
    }
}

/// Loads an image if it is for one of the `wanted` platforms, or for any if
/// there are none.
fn load_manifest(
    files: &ArchiveFiles,
    descriptor: &Descriptor,
    wanted: &[ImagePlatform<'_>],
    tag: Option<String>,
) -> Result<Option<StagedImage>> {
    if let Some(platform) = &descriptor.platform
        && !wanted.is_empty()
        && !wanted.iter().any(|wanted| platform.matches(wanted))
    {
        return Ok(None);
    }
    let manifest = read_manifest(files, descriptor)?;
    if manifest.artifact_type.is_some()
        || !matches!(manifest.config.media_type.as_str(), CONFIG | DOCKER_CONFIG)
    {
        return Ok(None);
    }
    let config_bytes = fs::read(verified_blob(files, &manifest.config)?)?;
    let config: Value = serde_json::from_slice(&config_bytes).context("read OCI image config")?;
    let platform = ImagePlatform::from_config(&config)?;
    if platform.os == "unknown"
        || !wanted.is_empty() && !wanted.iter().any(|wanted| platform.matches(wanted))
    {
        return Ok(None);
    }
    ensure!(
        config.pointer("/rootfs/type").and_then(Value::as_str) == Some("layers"),
        "OCI image config must describe a layered root filesystem"
    );
    let paths = manifest
        .layers
        .iter()
        .map(|layer| {
            let path = verified_blob(files, layer)?;
            ensure!(
                Compression::detect(path)? == expected_compression(&layer.media_type)?,
                "OCI layer media type does not match blob {}",
                layer.digest
            );
            Ok(path.to_owned())
        })
        .collect::<Result<Vec<_>>>()?;
    StagedImage::new(config_bytes, paths, tag.into_iter().collect(), true).map(Some)
}

fn read_manifest(files: &ArchiveFiles, descriptor: &Descriptor) -> Result<Manifest> {
    let manifest: Manifest =
        read_json(verified_blob(files, descriptor)?).context("read OCI image manifest")?;
    ensure!(
        manifest.schema_version == 2,
        "unsupported OCI image manifest schema"
    );
    Ok(manifest)
}

fn is_present(files: &ArchiveFiles, descriptor: &Descriptor) -> Result<bool> {
    Ok(files.contains_key(Path::new(&blob_path(&descriptor.digest)?)))
}

/// A manifest that is no image, such as an attestation, with its blobs as
/// they are. None if the archive doesn't have all of them.
fn raw_part(files: &ArchiveFiles, descriptor: &Descriptor) -> Result<Option<StagedPart>> {
    if !is_present(files, descriptor)? {
        return Ok(None);
    }
    let manifest = read_manifest(files, descriptor)?;
    let mut blobs = vec![fs::read(verified_blob(files, descriptor)?)?];
    for blob in [&manifest.config].into_iter().chain(&manifest.layers) {
        if blob.size > RAW_LIMIT || !is_present(files, blob)? {
            return Ok(None);
        }
        blobs.push(fs::read(verified_blob(files, blob)?)?);
    }
    Ok(Some(StagedPart {
        digest: descriptor.digest.clone(),
        image: None,
        blobs,
    }))
}

/// Loads the images of an index that are in the archive and `wanted`, all if
/// that is empty. Returns None for the index if there are none.
fn load_index(
    files: &ArchiveFiles,
    descriptor: &Descriptor,
    manifests: &[Descriptor],
    tag: Option<String>,
    wanted: &[ImagePlatform<'_>],
) -> Result<(Vec<StagedImage>, Option<StagedIndex>)> {
    let mut images = Vec::new();
    let mut parts: Vec<StagedPart> = Vec::new();
    let (attestations, others): (Vec<_>, Vec<_>) = manifests
        .iter()
        .partition(|child| child.attests().is_some());
    for child in others {
        if !is_present(files, child)? {
            continue;
        }
        if let Some(image) = load_manifest(files, child, wanted, None)? {
            parts.push(StagedPart {
                digest: child.digest.clone(),
                image: Some(image.id.clone()),
                blobs: vec![fs::read(verified_blob(files, child)?)?],
            });
            images.push(image);
        } else if wanted.is_empty() {
            parts.extend(raw_part(files, child)?);
        }
    }
    let Some(first) = images.first() else {
        return Ok((images, None));
    };
    for child in attestations {
        if parts
            .iter()
            .any(|part| child.attests() == Some(&part.digest))
        {
            parts.extend(raw_part(files, child)?);
        }
    }
    let index = StagedIndex {
        bytes: fs::read(verified_blob(files, descriptor)?)?,
        media_type: descriptor.media_type.clone(),
        tags: tag.into_iter().collect(),
        fallback: first.id.clone(),
        parts,
    };
    Ok((images, Some(index)))
}

/// Single images with the same name, which can be for different platforms.
struct Group {
    tag: Option<String>,
    manifests: Vec<Descriptor>,
}

impl Group {
    /// The images for the `wanted` platforms. Without any, those for this
    /// computer, or all if there are none.
    fn load(&self, files: &ArchiveFiles, wanted: &[ImagePlatform<'_>]) -> Result<Vec<StagedImage>> {
        let matching = |wanted: &[ImagePlatform<'_>]| {
            let images = self
                .manifests
                .iter()
                .map(|descriptor| load_manifest(files, descriptor, wanted, self.tag.clone()));
            images.filter_map(Result::transpose).collect()
        };
        if !wanted.is_empty() {
            return matching(wanted);
        }
        let images: Vec<_> = matching(&[ImagePlatform::host()])?;
        if images.is_empty() {
            matching(&[])
        } else {
            Ok(images)
        }
    }
}

/// The image manifests below an index that has other indexes in it.
fn nested_manifests(files: &ArchiveFiles, index: Vec<Descriptor>) -> Result<Vec<Descriptor>> {
    let mut found = Vec::new();
    let mut pending = index;
    pending.reverse();
    while let Some(descriptor) = pending.pop() {
        if descriptor.is_index() {
            let index = read_index(verified_blob(files, &descriptor)?)?;
            pending.extend(index.manifests.into_iter().rev());
        } else if is_manifest(&descriptor) {
            found.push(descriptor);
        }
    }
    Ok(found)
}

fn is_manifest(descriptor: &Descriptor) -> bool {
    matches!(descriptor.media_type.as_str(), MANIFEST | DOCKER_MANIFEST)
}

/// Whether the archive has a named multi-platform image.
pub fn has_index(files: &ArchiveFiles) -> Result<bool> {
    let Ok(path) = archive_file(files, Path::new("index.json")) else {
        return Ok(false);
    };
    let index = read_index(path.path())?;
    Ok(index
        .manifests
        .iter()
        .any(|entry| entry.is_index() && entry.annotations.contains_key(NAME)))
}

/// Loads the images of an OCI layout for these platforms. Without any, all
/// platforms of the multi-platform images.
pub fn load(
    files: &ArchiveFiles,
    wanted: &[ImagePlatform<'_>],
) -> Result<(Vec<StagedImage>, Vec<StagedIndex>)> {
    let layout: Value = read_json(archive_file(files, Path::new("oci-layout"))?.path())?;
    ensure!(
        layout["imageLayoutVersion"] == "1.0.0",
        "unsupported OCI image layout version"
    );
    let index = read_index(archive_file(files, Path::new("index.json"))?.path())?;
    let (mut images, mut indexes) = (Vec::new(), Vec::new());
    let mut groups: Vec<Group> = Vec::new();
    for descriptor in index.manifests {
        let tag = descriptor.tag();
        if descriptor.is_index() {
            let manifests = read_index(verified_blob(files, &descriptor)?)?.manifests;
            if manifests.iter().any(Descriptor::is_index) {
                let manifests = nested_manifests(files, manifests)?;
                // The first one that fits stands for the whole.
                let mut found = Group { tag, manifests }.load(files, wanted)?;
                found.truncate(1);
                images.extend(found);
            } else {
                let (found, index) = load_index(files, &descriptor, &manifests, tag, wanted)?;
                images.extend(found);
                indexes.extend(index);
            }
        } else if is_manifest(&descriptor) {
            match groups.iter_mut().find(|group| group.tag == tag) {
                Some(group) => group.manifests.push(descriptor),
                None => groups.push(Group {
                    tag,
                    manifests: vec![descriptor],
                }),
            }
        }
    }
    for group in groups {
        images.extend(group.load(files, wanted)?);
    }

    let mut tags = BTreeMap::new();
    let singles = images.iter().map(|image| (&image.tags, image.id.clone()));
    let wholes = indexes
        .iter()
        .map(|index| (&index.tags, crate::image::index::digest_of(&index.bytes)));
    for (tag, id) in singles
        .chain(wholes)
        .flat_map(|(tags, id)| tags.iter().map(move |tag| (tag, id.clone())))
    {
        if let Some(previous) = tags.insert(tag, id.clone()) {
            ensure!(
                previous == id,
                "OCI archive has conflicting images for {tag}"
            );
        }
    }
    require_platforms("OCI", &images, wanted)?;
    Ok((images, indexes))
}

/// Checks that an archive had images, and one for each platform asked for.
pub fn require_platforms(
    archive: &str,
    images: &[StagedImage],
    wanted: &[ImagePlatform<'_>],
) -> Result<()> {
    let mut missing: Vec<_> = wanted.iter().collect();
    missing.retain(|wanted| !images.iter().any(|image| image.is_for(wanted)));
    let host = ImagePlatform::host();
    if wanted.is_empty() && images.is_empty() {
        missing.push(&host);
    }
    ensure!(
        missing.is_empty(),
        "{archive} archive contains no image for platform {}",
        names(missing)
    );
    Ok(())
}

pub enum Blob {
    Bytes(Vec<u8>),
    File {
        file: File,
        size: u64,
        media_type: &'static str,
    },
}

fn add_bytes(blobs: &mut BTreeMap<String, Blob>, media_type: &str, bytes: Vec<u8>) -> Descriptor {
    let descriptor = Descriptor::new(
        media_type,
        format!("sha256:{:x}", Sha256::digest(&bytes)),
        bytes.len() as u64,
    );
    blobs
        .entry(descriptor.digest.clone())
        .or_insert(Blob::Bytes(bytes));
    descriptor
}

fn add_layer(blobs: &mut BTreeMap<String, Blob>, store: &Store, hash: &str) -> Result<Descriptor> {
    let full_digest = format!("sha256:{hash}");
    validate_digest(&full_digest)?;
    if let Some(Blob::File {
        size, media_type, ..
    }) = blobs.get(&full_digest)
    {
        return Ok(Descriptor::new(media_type, full_digest, *size));
    }
    let path = store.layer(hash);
    let mut file = File::open(&path).with_context(|| format!("open image layer {hash}"))?;
    let size = file.metadata()?.len();
    ensure!(
        digest(&mut file)? == hash,
        "stored image layer digest mismatch for {full_digest}"
    );
    file.seek(SeekFrom::Start(0))?;
    let media_type = match Compression::detect(&path)? {
        Compression::Plain => TAR,
        Compression::Gzip => GZIP,
        Compression::Zstd => ZSTD,
    };
    blobs.insert(
        full_digest.clone(),
        Blob::File {
            file,
            size,
            media_type,
        },
    );
    Ok(Descriptor::new(media_type, full_digest, size))
}

pub fn prepare_manifest(
    store: &Store,
    image: &Image,
    blobs: &mut BTreeMap<String, Blob>,
) -> Result<(Vec<u8>, Platform)> {
    let bytes = store.image_config(image)?;
    let config: Value = serde_json::from_slice(&bytes)?;
    let platform = Platform::from(ImagePlatform::from_config(&config)?);
    ensure!(
        config.pointer("/rootfs/type").and_then(Value::as_str) == Some("layers")
            && config
                .pointer("/rootfs/diff_ids")
                .and_then(Value::as_array)
                .is_some_and(|diff_ids| diff_ids.len() == image.layers.len()),
        "image {} lacks the layer metadata needed for OCI export",
        image.id
    );
    let config = add_bytes(blobs, CONFIG, bytes);
    ensure!(
        config.digest == image.id,
        "OCI export of {} requires its original image config bytes",
        image.id
    );
    let layers = image
        .layers
        .iter()
        .map(|layer| add_layer(blobs, store, layer))
        .collect::<Result<Vec<_>>>()?;
    let manifest = Manifest {
        schema_version: 2,
        media_type: Some(MANIFEST.to_owned()),
        artifact_type: None,
        config,
        layers,
    };
    Ok((serde_json::to_vec(&manifest)?, platform))
}

/// Adds what a part of an index needs besides its manifest, and returns the
/// manifest as it was received.
pub fn prepare_part(
    store: &Store,
    index: &Index,
    part: &Part,
    blobs: &mut BTreeMap<String, Blob>,
) -> Result<Vec<u8>> {
    let (manifest, rest) = part
        .blobs
        .split_first()
        .with_context(|| format!("manifest {} is not in the store", part.digest()))?;
    for digest in rest {
        add_bytes(blobs, "application/octet-stream", store.read_blob(digest)?);
    }
    if let Some(id) = &part.image {
        let image = &index.images[id];
        add_bytes(blobs, CONFIG, store.image_config(image)?);
        for layer in &part.layers {
            add_layer(blobs, store, layer)?;
        }
    }
    store.read_blob(manifest)
}

/// Writes an OCI layout. With `docker`, it also has the `manifest.json` of a
/// Docker archive, which gives each name one image.
pub fn write(
    store: &Store,
    index: &Index,
    selected: SelectedImages<'_>,
    docker: bool,
    output: impl Write,
) -> Result<()> {
    let mut blobs = BTreeMap::new();
    let mut manifests = Vec::new();
    let mut entries = Vec::new();
    for (_, selected) in selected {
        let descriptor = match &selected.content {
            Content::Image => {
                let (manifest, platform) = prepare_manifest(store, selected.image, &mut blobs)?;
                Descriptor {
                    platform: Some(platform),
                    ..add_bytes(&mut blobs, MANIFEST, manifest)
                }
            }
            Content::Part(part) => {
                let manifest = prepare_part(store, index, part, &mut blobs)?;
                add_bytes(&mut blobs, part.media_type(), manifest);
                serde_json::from_value(part.descriptor.clone())?
            }
            Content::Index(digest, parts) => {
                for part in parts {
                    let manifest = prepare_part(store, index, part, &mut blobs)?;
                    add_bytes(&mut blobs, part.media_type(), manifest);
                }
                let media_type = &index.indexes[*digest].media_type;
                add_bytes(&mut blobs, media_type, store.read_blob(digest)?)
            }
        };
        if docker {
            entries.push(Entry {
                config: blob_path(&selected.image.id)?,
                layers: selected
                    .layers()
                    .iter()
                    .map(|layer| blob_path(&format!("sha256:{layer}")))
                    .collect::<Result<_>>()?,
                repo_tags: selected.tags.clone(),
            });
        }
        let tags: Vec<_> = selected
            .tags
            .iter()
            .filter_map(|tag| parse_tag(tag).ok())
            .collect();
        if tags.is_empty() {
            manifests.push(descriptor);
            continue;
        }
        for tag in tags {
            let mut named = descriptor.clone();
            let full = Reference::parse(&tag)?.canonical();
            named.annotations.insert(NAME.to_owned(), full);
            named.annotations.insert(REF.to_owned(), tag);
            manifests.push(named);
        }
    }
    let index = ImageIndex {
        schema_version: 2,
        media_type: Some(INDEX.to_owned()),
        manifests,
    };

    let mut archive = tar::Builder::new(output);
    append_bytes(&mut archive, "oci-layout", LAYOUT)?;
    append_bytes(&mut archive, "index.json", &serde_json::to_vec(&index)?)?;
    if docker {
        let entries = serde_json::to_vec(&entries)?;
        append_bytes(&mut archive, "manifest.json", &entries)?;
    }
    for (digest, blob) in blobs {
        let name = blob_path(&digest)?;
        match blob {
            Blob::Bytes(bytes) => append_bytes(&mut archive, &name, &bytes)?,
            Blob::File { mut file, .. } => archive.append_file(&name, &mut file)?,
        }
    }
    archive.into_inner()?.flush()?;
    Ok(())
}

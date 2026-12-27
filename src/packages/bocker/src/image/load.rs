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
    image::layers::Compression,
    image::platform::ImagePlatform,
    image::reference::{parse_tag, validate_digest},
    image::save::{SelectedImages, append_bytes},
    store::{ArchiveFiles, Image, StagedImage, Store, archive_file, digest, read_json},
};

const LAYOUT: &[u8] = br#"{"imageLayoutVersion":"1.0.0"}"#;
pub const INDEX: &str = "application/vnd.oci.image.index.v1+json";
pub const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const CONFIG: &str = "application/vnd.oci.image.config.v1+json";
const TAR: &str = "application/vnd.oci.image.layer.v1.tar";
const GZIP: &str = "application/vnd.oci.image.layer.v1.tar+gzip";
const ZSTD: &str = "application/vnd.oci.image.layer.v1.tar+zstd";
const REF: &str = "org.opencontainers.image.ref.name";
pub const DOCKER_INDEX: &str = "application/vnd.docker.distribution.manifest.list.v2+json";
pub const DOCKER_MANIFEST: &str = "application/vnd.docker.distribution.manifest.v2+json";
const DOCKER_CONFIG: &str = "application/vnd.docker.container.image.v1+json";

#[derive(Deserialize, Serialize)]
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

fn load_manifest(
    files: &ArchiveFiles,
    descriptor: &Descriptor,
    requested: &ImagePlatform<'_>,
    tag: Option<String>,
) -> Result<Option<StagedImage>> {
    let manifest: Manifest =
        read_json(verified_blob(files, descriptor)?).context("read OCI image manifest")?;
    ensure!(
        manifest.schema_version == 2,
        "unsupported OCI image manifest schema"
    );
    if manifest.artifact_type.is_some()
        || !matches!(manifest.config.media_type.as_str(), CONFIG | DOCKER_CONFIG)
    {
        return Ok(None);
    }
    let config_bytes = fs::read(verified_blob(files, &manifest.config)?)?;
    let config: Value = serde_json::from_slice(&config_bytes).context("read OCI image config")?;
    if !ImagePlatform::from_config(&config)?.matches(requested) {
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

fn select_image(
    files: &ArchiveFiles,
    descriptor: Descriptor,
    requested: &ImagePlatform<'_>,
) -> Result<Option<StagedImage>> {
    let mut pending = vec![(descriptor, None)];
    while let Some((descriptor, tag)) = pending.pop() {
        if descriptor
            .platform
            .as_ref()
            .is_some_and(|platform| !platform.matches(requested))
        {
            continue;
        }
        let tag = tag.or_else(|| {
            descriptor
                .annotations
                .get(REF)
                .and_then(|name| parse_tag(name).ok())
        });
        match descriptor.media_type.as_str() {
            INDEX | DOCKER_INDEX => {
                let index = read_index(verified_blob(files, &descriptor)?)?;
                pending.extend(
                    index
                        .manifests
                        .into_iter()
                        .rev()
                        .map(|child| (child, tag.clone())),
                );
            }
            MANIFEST | DOCKER_MANIFEST => {
                if let Some(image) = load_manifest(files, &descriptor, requested, tag)? {
                    return Ok(Some(image));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

pub fn load(files: &ArchiveFiles, platform: &ImagePlatform<'_>) -> Result<Vec<StagedImage>> {
    let layout: Value = read_json(archive_file(files, Path::new("oci-layout"))?.path())?;
    ensure!(
        layout["imageLayoutVersion"] == "1.0.0",
        "unsupported OCI image layout version"
    );
    let index = read_index(archive_file(files, Path::new("index.json"))?.path())?;
    let mut images = Vec::new();
    let mut tags = BTreeMap::new();
    for descriptor in index.manifests {
        if let Some(image) = select_image(files, descriptor, platform)? {
            for tag in &image.tags {
                if let Some(previous) = tags.insert(tag.clone(), image.id.clone()) {
                    ensure!(
                        previous == image.id,
                        "OCI archive has conflicting images for {tag}"
                    );
                }
            }
            images.push(image);
        }
    }
    ensure!(
        !images.is_empty(),
        "OCI archive contains no image for platform {platform}"
    );
    Ok(images)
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

pub fn write(store: &Store, selected: SelectedImages<'_>, output: impl Write) -> Result<()> {
    let mut blobs = BTreeMap::new();
    let mut manifests = Vec::new();
    for (_, (image, tags)) in selected {
        let (manifest, platform) = prepare_manifest(store, image, &mut blobs)?;
        let descriptor = add_bytes(&mut blobs, MANIFEST, manifest);
        let tags: Vec<_> = tags
            .into_iter()
            .filter_map(|tag| parse_tag(&tag).ok())
            .collect();
        if tags.is_empty() {
            manifests.push(Descriptor {
                platform: Some(platform),
                ..descriptor
            });
        } else {
            for tag in tags {
                manifests.push(Descriptor {
                    platform: Some(platform.clone()),
                    annotations: BTreeMap::from([(REF.to_owned(), tag)]),
                    media_type: descriptor.media_type.clone(),
                    digest: descriptor.digest.clone(),
                    size: descriptor.size,
                });
            }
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

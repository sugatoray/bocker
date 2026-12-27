use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use anyhow::{Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{ApiResult, Failure};
use crate::{image::config::timestamp, image::reference::validate_digest, store::digest};

mod gc;

pub const OCI_MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
pub const OCI_INDEX: &str = "application/vnd.oci.image.index.v1+json";
const DOCKER_MANIFEST: &str = "application/vnd.docker.distribution.manifest.v2+json";
const DOCKER_INDEX: &str = "application/vnd.docker.distribution.manifest.list.v2+json";

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Catalog {
    pub repositories: BTreeMap<String, Repository>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Repository {
    pub blobs: BTreeSet<String>,
    pub manifests: BTreeMap<String, Manifest>,
    pub tags: BTreeMap<String, Tag>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub media_type: String,
    pub size: u64,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Tag {
    pub digest: String,
    pub updated: String,
}

pub struct Data {
    pub root: PathBuf,
    index: Mutex<Catalog>,
    _lease: File,
}

pub fn load_json<T: Default + DeserializeOwned>(path: &Path) -> Result<T> {
    match File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

pub fn save_json(path: &Path, content: &impl Serialize) -> Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("missing registry directory")?)?;
    serde_json::to_writer(file.as_file_mut(), content)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

impl Data {
    pub fn open(root: PathBuf) -> Result<Self> {
        let lease = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("serve.lock"))?;
        FileExt::try_lock_exclusive(&lease)
            .context("this Bocker registry store is already in use")?;
        fs::create_dir_all(root.join("blobs/sha256"))?;
        fs::create_dir_all(root.join("uploads"))?;
        let index = load_json(&root.join("index.json"))?;
        Ok(Self {
            root,
            index: Mutex::new(index),
            _lease: lease,
        })
    }

    pub fn index(&self) -> Result<MutexGuard<'_, Catalog>> {
        self.index
            .lock()
            .map_err(|_| anyhow::anyhow!("registry catalog lock failed"))
    }

    fn update_index(&self, current: &mut Catalog, updated: Catalog) -> Result<()> {
        save_json(&self.root.join("index.json"), &updated)?;
        *current = updated;
        Ok(())
    }

    pub fn blob_path(&self, digest: &str) -> Result<PathBuf> {
        validate_digest(digest)?;
        Ok(self.root.join("blobs/sha256").join(&digest[7..]))
    }

    pub fn open_blob(&self, repo: &str, digest: &str) -> ApiResult<File> {
        let path = self
            .blob_path(digest)
            .map_err(|_| Failure::new(400, "DIGEST_INVALID", "invalid blob digest"))?;
        if !self
            .index()?
            .repositories
            .get(repo)
            .is_some_and(|repo| repo.blobs.contains(digest))
        {
            return Err(Failure::new(
                404,
                "BLOB_UNKNOWN",
                "blob is absent from this repository",
            ));
        }
        Ok(File::open(path)?)
    }

    pub fn open_manifest(
        &self,
        repo: &str,
        reference: &str,
    ) -> ApiResult<(String, Manifest, File)> {
        let catalog = self.index()?;
        let repo = catalog.repositories.get(repo).ok_or_else(|| {
            Failure::new(404, "MANIFEST_UNKNOWN", "repository has no such manifest")
        })?;
        let digest = repo
            .tags
            .get(reference)
            .map_or(reference, |tag| tag.digest.as_str());
        let manifest = repo.manifests.get(digest).ok_or_else(|| {
            Failure::new(
                404,
                "MANIFEST_UNKNOWN",
                "manifest is absent from this repository",
            )
        })?;
        Ok((
            digest.to_owned(),
            manifest.clone(),
            File::open(self.blob_path(digest)?)?,
        ))
    }

    pub fn delete_tag(&self, repo: &str, tag: &str, expected: Option<&str>) -> ApiResult<()> {
        let mut index = self.index()?;
        let mut updated = index.clone();
        let removed = updated
            .repositories
            .get_mut(repo)
            .and_then(|repository| repository.tags.remove(tag))
            .ok_or_else(|| Failure::new(404, "MANIFEST_UNKNOWN", "tag is absent"))?;
        if expected.is_some_and(|digest| digest != removed.digest) {
            return Err(Failure::new(
                412,
                "TAG_CHANGED",
                "tag points to a different manifest",
            ));
        }
        self.update_index(&mut index, updated)?;
        Ok(())
    }

    pub fn begin_upload(&self, repository: &str) -> Result<String> {
        let mut id = [0_u8; 16];
        getrandom::fill(&mut id).map_err(|error| anyhow::anyhow!("create upload ID: {error}"))?;
        let id: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = self.upload_path(repository, &id);
        OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(id)
    }

    fn upload_path(&self, repository: &str, id: &str) -> PathBuf {
        self.root
            .join("uploads")
            .join(format!("{:x}-{id}", Sha256::digest(repository.as_bytes())))
    }

    pub fn upload(&self, repository: &str, id: &str) -> ApiResult<Upload> {
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(unknown_upload());
        }
        let path = self.upload_path(repository, id);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    unknown_upload()
                } else {
                    error.into()
                }
            })?;
        FileExt::try_lock_exclusive(&file)
            .map_err(|_| Failure::new(409, "BLOB_UPLOAD_INVALID", "upload is busy"))?;
        // An open descriptor may outlive a request which just finalized the session.
        if !path.exists() {
            return Err(unknown_upload());
        }
        Ok(Upload { file, path })
    }

    pub fn finish_upload(
        &self,
        repo: &str,
        mut upload: Upload,
        expected: &str,
        original: u64,
    ) -> ApiResult<()> {
        let path = self
            .blob_path(expected)
            .map_err(|_| Failure::new(400, "DIGEST_INVALID", "invalid blob digest"))?;
        upload.file.seek(SeekFrom::Start(0))?;
        let actual = format!("sha256:{}", digest(&mut upload.file)?);
        if actual != expected {
            upload.file.set_len(original)?;
            return Err(Failure::new(
                400,
                "DIGEST_INVALID",
                "uploaded bytes do not match the requested digest",
            ));
        }
        upload.file.sync_all()?;
        let mut index = self.index()?;
        match fs::hard_link(&upload.path, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        // Close the session before exposing the blob. The verified inode can no
        // longer be opened through the upload API once the link is removed.
        fs::remove_file(upload.path)?;
        let mut updated = index.clone();
        updated
            .repositories
            .entry(repo.to_owned())
            .or_default()
            .blobs
            .insert(expected.to_owned());
        self.update_index(&mut index, updated)?;
        Ok(())
    }

    pub fn publish(
        &self,
        repo: &str,
        reference: &str,
        media_type: &str,
        bytes: &[u8],
    ) -> ApiResult<String> {
        let document: Value =
            serde_json::from_slice(bytes).map_err(|_| invalid_manifest("invalid manifest JSON"))?;
        if document["schemaVersion"] != 2 {
            return Err(invalid_manifest("expected manifest schema version 2"));
        }
        if let Some(declared) = document["mediaType"].as_str()
            && declared != media_type
        {
            return Err(invalid_manifest(
                "manifest media type differs from Content-Type",
            ));
        }
        let dependencies = manifest_dependencies(&document, media_type)
            .map_err(|error| invalid_manifest(&error.to_string()))?;
        let digest = format!("sha256:{:x}", Sha256::digest(bytes));
        let addressed_by_digest = reference.contains(':');
        if addressed_by_digest && reference != digest {
            return Err(Failure::new(
                400,
                "DIGEST_INVALID",
                "manifest digest mismatch",
            ));
        }

        let mut index = self.index()?;
        let existing = index.repositories.get(repo);
        for (digest, size) in dependencies {
            let path = self.blob_path(digest)?;
            let present = existing.is_some_and(|repo| {
                if matches!(media_type, OCI_INDEX | DOCKER_INDEX) {
                    repo.manifests.contains_key(digest)
                } else {
                    repo.blobs.contains(digest)
                }
            });
            if !present || path.metadata().map(|file| file.len()).ok() != Some(size) {
                return Err(Failure::new(
                    400,
                    "MANIFEST_BLOB_UNKNOWN",
                    format!("missing or invalid blob {digest}"),
                ));
            }
        }
        let path = self.blob_path(&digest)?;
        if !path.is_file() {
            let mut file = tempfile::NamedTempFile::new_in(path.parent().expect("blob parent"))?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(anyhow::Error::from)?;
        }
        let mut updated = index.clone();
        let repo = updated.repositories.entry(repo.to_owned()).or_default();
        repo.manifests.insert(
            digest.clone(),
            Manifest {
                media_type: media_type.to_owned(),
                size: bytes.len() as u64,
            },
        );
        if !addressed_by_digest {
            repo.tags.insert(
                reference.to_owned(),
                Tag {
                    digest: digest.clone(),
                    updated: timestamp(),
                },
            );
        }
        self.update_index(&mut index, updated)?;
        Ok(digest)
    }
}

fn manifest_dependencies<'a>(document: &'a Value, media_type: &str) -> Result<Vec<(&'a str, u64)>> {
    let descriptors: Vec<_> = match media_type {
        OCI_MANIFEST | DOCKER_MANIFEST => {
            let layers = document["layers"]
                .as_array()
                .context("manifest has no layers array")?;
            std::iter::once(&document["config"]).chain(layers).collect()
        }
        OCI_INDEX | DOCKER_INDEX => document["manifests"]
            .as_array()
            .context("index has no manifests array")?
            .iter()
            .collect(),
        _ => anyhow::bail!("unsupported manifest media type"),
    };
    descriptors
        .into_iter()
        .map(|descriptor| {
            let digest = descriptor["digest"]
                .as_str()
                .context("descriptor is missing a digest")?;
            validate_digest(digest).context("invalid descriptor digest")?;
            let size = descriptor["size"]
                .as_u64()
                .context("descriptor is missing a size")?;
            Ok((digest, size))
        })
        .collect()
}

pub struct Upload {
    file: File,
    path: PathBuf,
}

impl Upload {
    pub fn size(&self) -> Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    pub fn append(&mut self, body: &mut dyn Read, range: Option<(u64, u64)>) -> ApiResult<u64> {
        let offset = self.file.seek(SeekFrom::End(0))?;
        if range.is_some_and(|(start, end)| start != offset || start > end || end == u64::MAX) {
            return Err(bad_range(offset));
        }
        match io::copy(body, &mut self.file) {
            Ok(size) if range.is_none_or(|(start, end)| end - start + 1 == size) => Ok(offset),
            Ok(_) => {
                self.file.set_len(offset)?;
                Err(bad_range(offset))
            }
            Err(error) => {
                self.file.set_len(offset)?;
                Err(error.into())
            }
        }
    }

    pub fn cancel(self) -> Result<()> {
        fs::remove_file(self.path)?;
        Ok(())
    }
}

fn bad_range(offset: u64) -> Failure {
    Failure::new(
        416,
        "RANGE_INVALID",
        format!("upload expects bytes at offset {offset}"),
    )
}

fn unknown_upload() -> Failure {
    Failure::new(404, "BLOB_UPLOAD_UNKNOWN", "upload session is absent")
}

fn invalid_manifest(message: &str) -> Failure {
    Failure::new(400, "MANIFEST_INVALID", message)
}

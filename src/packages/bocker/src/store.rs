use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    containers::user_namespace::{Ids, with_all_users},
    image::index::{MultiImage, StagedIndex, digest_of},
    image::layers,
    image::load,
    image::platform::ImagePlatform,
    image::reference::{Reference, id_prefix, normalized_name, validate_digest},
};

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Image {
    pub id: String,
    pub config: Value,
    pub layers: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Index {
    pub tags: BTreeMap<String, String>,
    pub images: BTreeMap<String, Image>,
    /// `repository@sha256:...` names a registry gave each image ID, at pull
    /// or push. Older stores omit it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub digests: BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The multi-platform images, by the digest of their index.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub indexes: BTreeMap<String, MultiImage>,
    /// The tags that name such an image, with its digest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub index_tags: BTreeMap<String, String>,
}

pub struct ResolvedImage<'a> {
    pub image: &'a Image,
    pub reference: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ArchiveImage {
    config: PathBuf,
    repo_tags: Option<Vec<String>>,
    layers: Vec<PathBuf>,
}

pub type ArchiveFiles = BTreeMap<PathBuf, tempfile::NamedTempFile>;

pub struct StagedImage {
    pub id: String,
    config: Value,
    config_bytes: Vec<u8>,
    layers: Vec<PathBuf>,
    pub tags: Vec<String>,
}

impl StagedImage {
    pub fn new(
        config_bytes: Vec<u8>,
        layers: Vec<PathBuf>,
        tags: Vec<String>,
        require_diff_ids: bool,
    ) -> Result<Self> {
        let config: Value = serde_json::from_slice(&config_bytes)?;
        if let Some(diff_ids) = config.pointer("/rootfs/diff_ids").and_then(Value::as_array) {
            ensure!(
                diff_ids.len() == layers.len(),
                "image layer count does not match its config"
            );
            for (expected, path) in diff_ids.iter().zip(&layers) {
                let actual = format!("sha256:{}", digest(layers::open(path)?)?);
                ensure!(
                    expected.as_str() == Some(actual.as_str()),
                    "image layer digest mismatch"
                );
            }
        } else {
            ensure!(!require_diff_ids, "image config is missing rootfs.diff_ids");
        }
        Ok(Self {
            id: format!("sha256:{:x}", Sha256::digest(&config_bytes)),
            config,
            config_bytes,
            layers,
            tags,
        })
    }

    pub fn is_for(&self, platform: &ImagePlatform<'_>) -> bool {
        ImagePlatform::from_config(&self.config).is_ok_and(|actual| actual.matches(platform))
    }
}

impl Store {
    pub fn open() -> Result<Self> {
        let path =
            match std::env::var_os("BOCKER_HOME").or_else(|| std::env::var_os("CRATEPORT_HOME")) {
                Some(path) => PathBuf::from(path),
                None => {
                    let data = std::env::var_os("XDG_DATA_HOME")
                        .map(PathBuf::from)
                        .or_else(|| {
                            std::env::var_os("HOME")
                                .map(|home| PathBuf::from(home).join(".local/share"))
                        })
                        .context("set BOCKER_HOME or HOME")?;
                    let current = data.join("bocker");
                    let legacy = data.join("crateport");
                    // Keep existing stores in place, including paths recorded by the runtime.
                    if !current.exists() && legacy.is_dir() {
                        legacy
                    } else {
                        current
                    }
                }
            };
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)?;
        let root = fs::canonicalize(path)?;
        let owner = unsafe { libc::geteuid() };
        let metadata = root.metadata()?;
        ensure!(
            metadata.uid() == owner && metadata.mode() & 0o077 == 0,
            "the Bocker data directory must be private (chmod 700): {}",
            root.display()
        );
        for name in ["layers", "configs", "blobs", "containers", "runtime"] {
            fs::create_dir_all(root.join(name))?;
        }
        Ok(Self { root })
    }

    pub fn lock(&self) -> Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join("store.lock"))?;
        FileExt::lock_exclusive(&file)?;
        Ok(file)
    }

    pub fn index(&self) -> Result<Index> {
        let file = self.root.join("images.json");
        if !file.exists() {
            return Ok(Index::default());
        }
        read_json(&file)
    }

    pub fn save_index(&self, index: &Index) -> Result<()> {
        // Callers hold the store lock, so this is the index being replaced.
        let before = self.index().unwrap_or_default();
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        // Digests go with their image, however it was removed.
        let mut digests = index.digests.clone();
        digests.retain(|id, names| index.images.contains_key(id) && !names.is_empty());
        let mut saved = serde_json::json!({
            "tags": index.tags,
            "images": index.images,
        });
        if !digests.is_empty() {
            saved["digests"] = serde_json::to_value(&digests)?;
        }
        let (indexes, index_tags) = index.current_indexes();
        if !indexes.is_empty() {
            saved["indexes"] = serde_json::to_value(&indexes)?;
            saved["index_tags"] = serde_json::to_value(&index_tags)?;
        }
        serde_json::to_writer(file.as_file_mut(), &saved)?;
        file.as_file().sync_all()?;
        file.persist(self.root.join("images.json"))?;
        self.record_image_changes(&before, index);
        Ok(())
    }

    /// Records Docker's `untag`, `tag` and `delete` events for the changes
    /// from one index to the next.
    fn record_image_changes(&self, before: &Index, after: &Index) {
        // A name that stands for another platform of the same image is still
        // the same name.
        let same = |name: &String| {
            let index = before.index_tags.get(name);
            index.is_some() && index == after.index_tags.get(name)
        };
        for (name, id) in &before.tags {
            let gone = !after.tags.contains_key(name);
            if gone || after.tags.get(name) != Some(id) && !same(name) {
                self.image_event(before, "untag", id, name);
            }
        }
        for (name, id) in &after.tags {
            let new = !before.tags.contains_key(name);
            if new || before.tags.get(name) != Some(id) && !same(name) {
                self.image_event(after, "tag", id, name);
            }
        }
        for id in before.images.keys() {
            if !after.images.contains_key(id) {
                self.image_event(before, "delete", id, id);
            }
        }
    }

    /// Records an image event with Docker's attributes: the image's labels
    /// and a name.
    pub fn image_event(&self, index: &Index, action: &str, id: &str, name: &str) {
        let mut attributes: BTreeMap<String, String> = index
            .images
            .get(id)
            .and_then(|image| image.config["config"]["Labels"].as_object())
            .map(|labels| {
                labels
                    .iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        attributes.insert("name".into(), name.to_owned());
        self.record_event("image", action, id, attributes);
    }

    /// Records an event for an image just added, as `import`, `load` or
    /// `pull` (whose actor is the reference, as in Docker).
    pub fn image_added(&self, action: &str, id: &str, name: &str) {
        let index = self.index().unwrap_or_default();
        let actor = if action == "pull" { name } else { id };
        self.image_event(&index, action, actor, name);
    }

    /// Records that a registry knows `id` as `repository@digest`.
    pub fn add_digest(&self, id: &str, repository: &str, digest: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        if index.images.contains_key(id) {
            index
                .digests
                .entry(id.to_owned())
                .or_default()
                .insert(format!("{repository}@{digest}"));
            self.save_index(&index)?;
        }
        Ok(())
    }

    pub fn layer(&self, digest: &str) -> PathBuf {
        self.root.join("layers").join(digest)
    }

    /// Unpacks an image. Its files get the owners that the layers store if
    /// `owners` is set, and belong to root otherwise. Returns whether they
    /// have owners: this needs the user's subordinate IDs.
    pub fn apply_image_layers(&self, image: &Image, root: &Path, owners: bool) -> Result<bool> {
        let apply = |ids: &Ids| {
            for digest in &image.layers {
                layers::apply(&self.layer(digest), root, ids)
                    .with_context(|| format!("apply layer {digest}"))?;
            }
            Ok(ids.has_others())
        };
        match owners {
            true => with_all_users(apply),
            false => apply(&Ids::only_root()),
        }
    }

    fn config_path(&self, id: &str) -> Result<PathBuf> {
        let digest = id.strip_prefix("sha256:").context("invalid image ID")?;
        ensure!(
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid image ID"
        );
        Ok(self.root.join("configs").join(digest))
    }

    fn store_config(&self, id: &str, bytes: &[u8]) -> Result<()> {
        self.store_bytes("configs", &self.config_path(id)?, bytes)
    }

    fn store_bytes(&self, directory: &str, target: &Path, bytes: &[u8]) -> Result<()> {
        if !target.exists() {
            use std::io::Write;
            let mut file = tempfile::NamedTempFile::new_in(self.root.join(directory))?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(target)?;
        }
        Ok(())
    }

    /// The file of an index, a manifest or a part of an attestation.
    pub fn blob(&self, digest: &str) -> Result<PathBuf> {
        validate_digest(digest)?;
        Ok(self.root.join("blobs").join(&digest["sha256:".len()..]))
    }

    /// The bytes of such a file, which must still have their digest.
    pub fn read_blob(&self, digest: &str) -> Result<Vec<u8>> {
        let bytes = fs::read(self.blob(digest)?)
            .with_context(|| format!("read the stored manifest {digest}"))?;
        ensure!(
            digest_of(&bytes) == digest,
            "stored manifest digest mismatch for {digest}"
        );
        Ok(bytes)
    }

    fn store_blob(&self, bytes: &[u8]) -> Result<()> {
        self.store_bytes("blobs", &self.blob(&digest_of(bytes))?, bytes)
    }

    pub fn image_config(&self, image: &Image) -> Result<Vec<u8>> {
        match fs::read(self.config_path(&image.id)?) {
            Ok(bytes) => Ok(bytes),
            // Older stores have the parsed JSON but did not retain the original bytes.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok(serde_json::to_vec(&image.config)?)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn install_image(
        &self,
        tag: Option<&str>,
        config_bytes: &[u8],
        files: &[PathBuf],
    ) -> Result<String> {
        let image = StagedImage::new(
            config_bytes.to_vec(),
            files.to_vec(),
            tag.into_iter().map(str::to_owned).collect(),
            true,
        )?;
        let id = image.id.clone();
        self.register_images(vec![image], Vec::new())?;
        Ok(id)
    }

    /// Adds images, then the indexes that some of them belong to. Returns their
    /// tags, or the IDs of those without one.
    pub fn register_images(
        &self,
        staged: Vec<StagedImage>,
        indexes: Vec<StagedIndex>,
    ) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let mut loaded = Vec::new();
        let parts: BTreeSet<String> = indexes
            .iter()
            .flat_map(|index| &index.parts)
            .filter_map(|part| part.image.clone())
            .collect();
        for StagedImage {
            id,
            config,
            config_bytes,
            layers,
            tags,
        } in staged
        {
            let layers = layers
                .iter()
                .map(|file| self.store_layer(file))
                .collect::<Result<Vec<_>>>()?;
            if let Some(previous) = index.images.get(&id) {
                ensure!(
                    config
                        .pointer("/rootfs/diff_ids")
                        .is_some_and(Value::is_array)
                        || previous.layers == layers,
                    "conflicting layers for image {id}"
                );
            }
            self.store_config(&id, &config_bytes)?;
            for tag in &tags {
                index.set_reference(tag, &id);
            }
            if !tags.is_empty() {
                loaded.extend(tags);
            } else if !parts.contains(&id) {
                loaded.push(id.clone());
            }
            index
                .images
                .insert(id.clone(), Image { id, config, layers });
        }
        for staged in indexes {
            self.store_blob(&staged.bytes)?;
            for blob in staged.parts.iter().flat_map(|part| &part.blobs) {
                self.store_blob(blob)?;
            }
            let id = index.register(&staged)?;
            loaded.extend(if staged.tags.is_empty() {
                vec![id]
            } else {
                staged.tags
            });
        }
        self.save_index(&index)?;
        Ok(loaded)
    }

    fn load_docker(
        files: &ArchiveFiles,
        platforms: &[ImagePlatform<'_>],
    ) -> Result<Vec<StagedImage>> {
        let manifest_file = archive_file(files, Path::new("manifest.json"))
            .context("expected a Docker archive or OCI image layout")?;
        let manifest: Vec<ArchiveImage> = read_json(manifest_file.path())?;
        ensure!(!manifest.is_empty(), "empty image archive");
        let mut images = Vec::new();
        for item in manifest {
            let config_bytes = fs::read(archive_file(files, &item.config)?.path())?;
            if !platforms.is_empty() {
                let config: Value = serde_json::from_slice(&config_bytes)?;
                let actual = ImagePlatform::from_config(&config)?;
                if !platforms.iter().any(|platform| actual.matches(platform)) {
                    continue;
                }
            }
            let paths = item
                .layers
                .iter()
                .map(|path| archive_file(files, path).map(|file| file.path().to_owned()))
                .collect::<Result<Vec<_>>>()?;
            images.push(StagedImage::new(
                config_bytes,
                paths,
                item.repo_tags.unwrap_or_default(),
                false,
            )?);
        }
        load::require_platforms("Docker", &images, platforms)?;
        Ok(images)
    }

    fn store_layer(&self, path: &Path) -> Result<String> {
        let digest = digest(File::open(path)?)?;
        let target = self.layer(&digest);
        if !target.exists() {
            let mut blob = tempfile::NamedTempFile::new_in(self.root.join("layers"))?;
            io::copy(&mut File::open(path)?, &mut blob)?;
            blob.as_file().sync_all()?;
            blob.persist(target)?;
        }
        Ok(digest)
    }

    pub fn load(&self, input: impl Read, platforms: &[ImagePlatform<'_>]) -> Result<Vec<String>> {
        let temp = tempfile::tempdir_in(&self.root)?;
        let mut source = tar::Archive::new(layers::decoded(input)?);
        let mut files = BTreeMap::new();
        for entry in source.entries()? {
            let mut entry = entry?;
            let path = layers::safe_relative(&entry.path()?)?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            ensure!(
                kind.is_file(),
                "unsupported image archive entry {}",
                path.display()
            );
            // Store by temporary file descriptor, so archive names never address host paths.
            let mut file = tempfile::NamedTempFile::new_in(temp.path())?;
            io::copy(&mut entry, &mut file)?;
            files.insert(path, file);
        }

        // Newer Docker saves can carry both layouts. The Docker manifest names
        // the tags of single images, but only one platform of an index.
        let (images, indexes) = if files.contains_key(Path::new("oci-layout"))
            && (!files.contains_key(Path::new("manifest.json")) || load::has_index(&files)?)
        {
            load::load(&files, platforms)?
        } else {
            (Self::load_docker(&files, platforms)?, Vec::new())
        };
        let loaded = self.register_images(images, indexes)?;
        if let Ok(index) = self.index() {
            for reference in &loaded {
                if let Ok(image) = index.resolve(reference) {
                    self.image_event(&index, "load", &image.id, reference);
                }
            }
        }
        Ok(loaded)
    }

    pub fn tag_image(&self, source: &str, target: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let found = index.resolve_reference(source)?;
        let id = found.image.id.clone();
        let whole = index.whole(&found).map(|(digest, _)| digest.to_owned());
        let tag = index.set_reference(target, &id);
        if let Some(digest) = whole {
            index.index_tags.insert(tag, digest);
        }
        self.save_index(&index)
    }

    pub fn save_after_image_removal(&self, index: &Index) -> Result<u64> {
        let mut configs = BTreeSet::new();
        let mut layers = BTreeSet::new();
        for image in index.images.values() {
            // Validate each remaining ID before making the removals visible.
            let config = self.config_path(&image.id)?;
            configs.insert(config.file_name().expect("config digest").to_owned());
            layers.extend(image.layers.iter().map(std::ffi::OsStr::new));
        }
        let (indexes, _) = index.current_indexes();
        let mut blobs = BTreeSet::new();
        for (digest, whole) in &indexes {
            blobs.insert(self.blob(digest)?);
            for part in &whole.parts {
                // The same image can also be stored with other layer files.
                layers.extend(part.layers.iter().map(std::ffi::OsStr::new));
                for digest in &part.blobs {
                    blobs.insert(self.blob(digest)?);
                }
            }
        }

        self.save_index(index)?;
        // Persist the new index before unlinking any image data. An interrupted
        // sweep can leave extra bytes, but the saved index stays usable.
        File::open(&self.root)?.sync_all()?;
        let paths = [
            (
                "configs",
                configs.iter().map(std::ffi::OsString::as_os_str).collect(),
            ),
            ("layers", layers),
            (
                "blobs",
                blobs.iter().filter_map(|path| path.file_name()).collect(),
            ),
        ];
        let mut reclaimed = 0_u64;
        for (name, retained) in paths {
            let directory = self.root.join(name);
            for entry in fs::read_dir(&directory)? {
                let entry = entry?;
                let name = entry.file_name();
                if !retained.contains(name.as_os_str())
                    && name.to_str().is_some_and(|name| {
                        name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                    && entry.file_type()?.is_file()
                {
                    reclaimed = reclaimed
                        .checked_add(entry.metadata()?.len())
                        .context("image reclaim size overflow")?;
                    fs::remove_file(entry.path())?;
                }
            }
            File::open(directory)?.sync_all()?;
        }
        Ok(reclaimed)
    }
}

impl Index {
    /// The `repository@sha256:...` names registries gave the image.
    pub fn repo_digests(&self, id: &str) -> Vec<&str> {
        self.digests
            .get(id)
            .map(|names| names.iter().map(String::as_str).collect())
            .unwrap_or_default()
    }

    pub fn resolve(&self, name: &str) -> Result<&Image> {
        Ok(self.resolve_reference(name)?.image)
    }

    pub fn resolve_reference(&self, name: &str) -> Result<ResolvedImage<'_>> {
        self.lookup(name)?
            .with_context(|| format!("image {name} is not loaded"))
    }

    pub fn lookup(&self, name: &str) -> Result<Option<ResolvedImage<'_>>> {
        // On old stores, an exact reference still selects its original image.
        // Otherwise resolve equivalent spellings without choosing between IDs.
        let mut tagged = self
            .tags
            .get_key_value(name)
            .or_else(|| self.tags.get_key_value(&format!("{name}:latest")));
        if tagged.is_none()
            && let Ok(reference) = Reference::parse(name)
        {
            for (tag, id) in &self.tags {
                if normalized_name(tag) == reference.name {
                    ensure!(
                        tagged.is_none_or(|(_, previous)| previous == id),
                        "image reference {name} is ambiguous"
                    );
                    tagged = Some((tag, id));
                }
            }
        }
        if let Some((tag, id)) = tagged {
            let image = self
                .images
                .get(id)
                .with_context(|| format!("image {name} is not loaded"))?;
            return Ok(Some(ResolvedImage {
                image,
                reference: Some(tag),
            }));
        }

        let Some(prefix) = id_prefix(name) else {
            return Ok(None);
        };
        let start = format!("sha256:{prefix}");
        let mut matches = self
            .images
            .range(start.clone()..)
            .take_while(|(id, _)| id.starts_with(&start));
        let Some((_, image)) = matches.next() else {
            return Ok(self.lookup_digest(name)?.map(|image| ResolvedImage {
                image,
                reference: None,
            }));
        };
        ensure!(
            matches.next().is_none(),
            "image ID prefix {name} is ambiguous"
        );
        Ok(Some(ResolvedImage {
            image,
            reference: None,
        }))
    }

    /// Gives a tag to one image, and returns the tag as it is stored.
    pub(crate) fn set_reference(&mut self, name: &str, id: &str) -> String {
        let normalized = normalized_name(name).into_owned();
        self.tags
            .retain(|tag, _| normalized_name(tag) != normalized);
        self.index_tags
            .retain(|tag, _| normalized_name(tag) != normalized);
        self.tags.insert(normalized.clone(), id.to_owned());
        normalized
    }
}

pub fn archive_file<'a>(
    files: &'a ArchiveFiles,
    name: &Path,
) -> Result<&'a tempfile::NamedTempFile> {
    let path = layers::safe_relative(name)?;
    files
        .get(&path)
        .with_context(|| format!("image archive is missing {}", path.display()))
}

pub fn digest(mut input: impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_reader(
        File::open(path).with_context(|| format!("open {}", path.display()))?,
    )?)
}

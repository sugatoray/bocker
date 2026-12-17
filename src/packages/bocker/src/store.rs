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
    image::layers,
    image::load,
    image::platform::ImagePlatform,
    image::reference::{Reference, id_prefix, normalized_name},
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
        for name in ["layers", "configs", "containers", "runtime"] {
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
        serde_json::to_writer(file.as_file_mut(), &saved)?;
        file.as_file().sync_all()?;
        file.persist(self.root.join("images.json"))?;
        self.record_image_changes(&before, index);
        Ok(())
    }

    /// Records Docker's `untag`, `tag` and `delete` events for the changes
    /// from one index to the next.
    fn record_image_changes(&self, before: &Index, after: &Index) {
        for (name, id) in &before.tags {
            if after.tags.get(name) != Some(id) {
                self.image_event(before, "untag", id, name);
            }
        }
        for (name, id) in &after.tags {
            if before.tags.get(name) != Some(id) {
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

    pub fn apply_image_layers(&self, image: &Image, root: &Path) -> Result<()> {
        for digest in &image.layers {
            layers::apply(&self.layer(digest), root)
                .with_context(|| format!("apply layer {digest}"))?;
        }
        Ok(())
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
        let target = self.config_path(id)?;
        if !target.exists() {
            use std::io::Write;
            let mut file = tempfile::NamedTempFile::new_in(self.root.join("configs"))?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(target)?;
        }
        Ok(())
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
        self.register_images(vec![image])?;
        Ok(id)
    }

    fn register_images(&self, staged: Vec<StagedImage>) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let mut loaded = Vec::new();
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
            loaded.extend(if tags.is_empty() {
                vec![id.clone()]
            } else {
                tags
            });
            index
                .images
                .insert(id.clone(), Image { id, config, layers });
        }
        self.save_index(&index)?;
        Ok(loaded)
    }

    fn load_docker(
        files: &ArchiveFiles,
        platform: Option<&ImagePlatform<'_>>,
    ) -> Result<Vec<StagedImage>> {
        let manifest_file = archive_file(files, Path::new("manifest.json"))
            .context("expected a Docker archive or OCI image layout")?;
        let manifest: Vec<ArchiveImage> = read_json(manifest_file.path())?;
        ensure!(!manifest.is_empty(), "empty image archive");
        let mut images = Vec::new();
        for item in manifest {
            let config_bytes = fs::read(archive_file(files, &item.config)?.path())?;
            if let Some(platform) = platform {
                let config: Value = serde_json::from_slice(&config_bytes)?;
                if !ImagePlatform::from_config(&config)?.matches(platform) {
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
        ensure!(
            !images.is_empty(),
            "Docker archive contains no image for platform {}",
            platform.map(ToString::to_string).unwrap_or_default()
        );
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

    pub fn load(
        &self,
        input: impl Read,
        platform: Option<&ImagePlatform<'_>>,
    ) -> Result<Vec<String>> {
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

        // Newer Docker saves can carry both layouts. Preserve their Docker tags
        // and platform defaults whenever the Docker manifest is present.
        let images = if files.contains_key(Path::new("oci-layout"))
            && !files.contains_key(Path::new("manifest.json"))
        {
            load::load(&files, platform.unwrap_or(&ImagePlatform::host()))?
        } else {
            Self::load_docker(&files, platform)?
        };
        let loaded = self.register_images(images)?;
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
        let id = index.resolve(source)?.id.clone();
        index.set_reference(target, &id);
        self.save_index(&index)
    }

    pub fn remove_images(&self, names: &[String]) -> Result<()> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let errors: Vec<_> = names
            .iter()
            .filter_map(|name| index.remove_image(name).err())
            .map(|error| format!("{error:#}"))
            .collect();
        if errors.len() < names.len() {
            self.save_after_image_removal(&index)?;
        }
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        Ok(())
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
    fn remove_image(&mut self, name: &str) -> Result<()> {
        self.remove_reference(name).map(drop)
    }

    /// Removes a tag, or every tag of an image named by ID, and the image
    /// when no tag is left. Returns the tags removed and the deleted image ID.
    pub(crate) fn remove_reference(&mut self, name: &str) -> Result<(Vec<String>, Option<String>)> {
        let resolved = self.resolve_reference(name)?;
        let id = resolved.image.id.clone();
        let before = self.tags.clone();
        if let Some(reference) = resolved.reference {
            let normalized = normalized_name(reference).into_owned();
            self.tags
                .retain(|tag, value| *value != id || normalized_name(tag) != normalized);
        } else {
            self.tags.retain(|_, value| *value != id);
        }
        let untagged = before
            .into_keys()
            .filter(|tag| !self.tags.contains_key(tag))
            .collect();
        let deleted = if self.tags.values().any(|value| *value == id) {
            None
        } else {
            self.images.remove(&id);
            Some(id)
        };
        Ok((untagged, deleted))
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
            return Ok(None);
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

    fn set_reference(&mut self, name: &str, id: &str) {
        let normalized = normalized_name(name);
        self.tags
            .retain(|tag, _| normalized_name(tag) != normalized);
        self.tags.insert(normalized.into_owned(), id.to_owned());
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

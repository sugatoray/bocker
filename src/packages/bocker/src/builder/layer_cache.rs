//! The layer cache: what each step of a build changed in the root
//! filesystem, kept under `<store>/build-cache/layers` for later builds.
//!
//! The state of a stage's files has a key: the image ID after `FROM`, and
//! after each step the hash of the step's own key and of the changes it
//! made. A step's key hashes the state before it and all the step reads. So
//! the same step on the same files is found again, and a step that gave
//! another result the last time it ran makes the later steps run too.
//!
//! `<key>.json` records a step and names its changes, `<digest>.tar`, a
//! layer with whiteouts. `image-<key>.json` names the image a whole build
//! gave. Builds hard-link the changes they use into their own directory, so
//! removing them here never hurts a running build. `lock` is held only for
//! moments, never while a step runs.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsString,
    fs::{self, File, Metadata, Permissions},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Owners, cache::now, patterns::Patterns};
use crate::{
    image::layers::whiteout,
    store::{digest, read_json},
};

/// Part of every key: change it when a step's result or its key changes.
const VERSION: u32 = 5;

/// The size past which the changes used least recently are removed.
const LIMIT: u64 = 10 << 30;

const IMAGE: &str = "image-";

/// A step's record.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    pub description: String,
    pub digest: String,
    pub size: u64,
    pub created_at: String,
    pub last_used_at: String,
    pub usage_count: u64,
}

/// A hash of `parts`, whose JSON keeps them apart.
pub(super) fn key(parts: &Value) -> String {
    let text = json!([VERSION, parts]).to_string();
    format!("{:x}", Sha256::digest(text))
}

fn directory(root: &Path) -> PathBuf {
    root.join("build-cache").join("layers")
}

/// The cache as one build sees it.
pub(super) struct LayerCache {
    directory: PathBuf,
    /// Whether to use what earlier builds left (not with `--no-cache`).
    pub lookup: bool,
}

impl LayerCache {
    pub fn open(root: &Path, lookup: bool) -> Result<Self> {
        let directory = directory(root);
        fs::create_dir_all(&directory)?;
        Ok(Self { directory, lookup })
    }

    fn lock(&self) -> Result<File> {
        let lock = File::create(self.directory.join("lock"))?;
        lock.lock_exclusive()?;
        Ok(lock)
    }

    fn blob(&self, digest: &str) -> PathBuf {
        self.directory.join(format!("{digest}.tar"))
    }

    fn write(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut file, value)?;
        file.persist(self.directory.join(name))?;
        Ok(())
    }

    /// The changes the step with this key made, linked at `pin`. Returns
    /// their digest.
    pub fn find(&self, key: &str, pin: &Path) -> Option<String> {
        if !self.lookup {
            return None;
        }
        let _lock = self.lock().ok()?;
        let name = format!("{key}.json");
        let mut record: Record = read_json(&self.directory.join(&name)).ok()?;
        fs::hard_link(self.blob(&record.digest), pin).ok()?;
        record.last_used_at = now();
        record.usage_count += 1;
        let _ = self.write(&name, &record);
        Some(record.digest)
    }

    /// Keeps the changes in `layer`, a file in the store, for the step with
    /// this key. Returns their digest.
    pub fn save(&self, key: &str, description: &str, layer: &Path) -> Result<String> {
        let file = File::open(layer)?;
        file.sync_all()?;
        let size = file.metadata()?.len();
        let digest = digest(file)?;
        let _lock = self.lock()?;
        // Replace a file of that name: it may be damaged.
        let temporary = tempfile::tempdir_in(&self.directory)?;
        let link = temporary.path().join("layer");
        fs::hard_link(layer, &link)?;
        fs::rename(&link, self.blob(&digest))?;
        let now = now();
        let mut description = description.to_owned();
        if let Some((end, _)) = description.char_indices().nth(200) {
            description.truncate(end);
            description.push('…');
        }
        self.write(
            &format!("{key}.json"),
            &Record {
                description,
                digest: digest.clone(),
                size,
                created_at: now.clone(),
                last_used_at: now,
                usage_count: 1,
            },
        )?;
        Ok(digest)
    }

    /// The image an earlier build with the same steps and settings gave.
    pub fn image(&self, key: &str) -> Option<String> {
        if !self.lookup {
            return None;
        }
        read_json(&self.directory.join(format!("{IMAGE}{key}.json"))).ok()
    }

    pub fn save_image(&self, key: &str, id: &str) -> Result<()> {
        let _lock = self.lock()?;
        self.write(&format!("{IMAGE}{key}.json"), &id)
    }

    /// Ends a build: forgets images no longer in the store and, past the
    /// size limit, the changes used least recently.
    pub fn trim(&self, images: &BTreeSet<&str>) -> Result<()> {
        self.trim_to(images, LIMIT)
    }

    fn trim_to(&self, images: &BTreeSet<&str>, limit: u64) -> Result<()> {
        let _lock = self.lock()?;
        for entry in fs::read_dir(&self.directory)? {
            let path = entry?.path();
            let image = path
                .file_name()
                .is_some_and(|name| name.as_bytes().starts_with(IMAGE.as_bytes()));
            if image && !read_json::<String>(&path).is_ok_and(|id| images.contains(id.as_str())) {
                fs::remove_file(path)?;
            }
        }
        let mut records = records(&self.directory)?;
        records.sort_by(|(_, a), (_, b)| b.last_used_at.cmp(&a.last_used_at));
        let mut kept = BTreeSet::new();
        let mut total = 0u64;
        for (key, record) in records {
            if !kept.contains(&record.digest) {
                total = total.saturating_add(record.size);
                if total > limit {
                    fs::remove_file(self.directory.join(format!("{key}.json")))?;
                    continue;
                }
                kept.insert(record.digest);
            }
        }
        self.sweep()?;
        Ok(())
    }

    /// Removes the changes no record names, and returns their size.
    fn sweep(&self) -> Result<u64> {
        let named: BTreeSet<OsString> = records(&self.directory)?
            .into_iter()
            .map(|(_, record)| format!("{}.tar", record.digest).into())
            .collect();
        let mut freed = 0;
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            if entry.path().extension().is_some_and(|e| e == "tar")
                && !named.contains(&entry.file_name())
            {
                freed += entry.metadata()?.len();
                fs::remove_file(entry.path())?;
            }
        }
        Ok(freed)
    }
}

fn records(directory: &Path) -> Result<Vec<(String, Record)>> {
    let mut records = Vec::new();
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(records),
        Err(error) => return Err(error.into()),
    };
    for entry in listing {
        let path = entry?.path();
        if let Some(key) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|name| !name.starts_with(IMAGE))
            && let Ok(record) = read_json(&path)
        {
            records.push((key.to_owned(), record));
        }
    }
    Ok(records)
}

/// Every step kept in the store, by key.
pub(super) fn list(root: &Path) -> Result<Vec<(String, Record)>> {
    records(&directory(root))
}

/// Removes these steps, and the images' records, which would skip them.
/// Returns the bytes reclaimed.
pub(super) fn remove(root: &Path, keys: &[String]) -> Result<u64> {
    let cache = LayerCache::open(root, false)?;
    let _lock = cache.lock()?;
    for key in keys {
        match fs::remove_file(cache.directory.join(format!("{key}.json"))) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    for entry in fs::read_dir(&cache.directory)? {
        let entry = entry?;
        if entry.file_name().as_bytes().starts_with(IMAGE.as_bytes()) {
            fs::remove_file(entry.path())?;
        }
    }
    cache.sweep()
}

/// Hashes what a step reads from `source`: names, kinds, permissions and
/// contents, but neither times nor owners. `relative` is its path in the
/// build context, for `ignore`.
pub(super) fn hash_tree(
    source: &Path,
    relative: &Path,
    ignore: Option<&Patterns>,
) -> Result<String> {
    let mut hash = Sha256::new();
    hash_entry(source, relative, ignore, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn hash_entry(
    source: &Path,
    relative: &Path,
    ignore: Option<&Patterns>,
    hash: &mut Sha256,
) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    let mut field = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    if metadata.is_symlink() {
        field(b"link");
        field(fs::read_link(source)?.as_os_str().as_bytes());
        return Ok(());
    }
    let mode = metadata.mode().to_le_bytes(); // with the file's type
    field(&mode);
    if metadata.is_dir() {
        let mut entries = source.read_dir()?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let child = relative.join(entry.file_name());
            let directory = entry.file_type()?.is_dir();
            if ignore
                .is_some_and(|rules| rules.excludes(&child) && !(directory && rules.takes_back()))
            {
                continue;
            }
            hash.update(b"entry");
            hash.update((entry.file_name().len() as u64).to_le_bytes());
            hash.update(entry.file_name().as_bytes());
            hash_entry(&entry.path(), &child, ignore, hash)?;
        }
        hash.update(b"end");
    } else if metadata.is_file() {
        let mut content = Sha256::new();
        io::copy(&mut File::open(source)?, &mut content)?;
        field(&content.finalize());
    }
    Ok(())
}

/// What tells whether a file changed. Changing content, mode, owner or
/// links always moves the change time, which programs can't set.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stat {
    inode: (u64, u64),
    mode: u32,
    owner: (u32, u32),
    size: u64,
    changed: (i64, i64),
}

impl Stat {
    fn new(metadata: &Metadata) -> Self {
        // Outside a user namespace, all files belong to the user who builds.
        let owner = match unsafe { libc::geteuid() } {
            0 => (metadata.uid(), metadata.gid()),
            _ => (0, 0),
        };
        Self {
            inode: (metadata.dev(), metadata.ino()),
            mode: metadata.mode(),
            owner,
            size: metadata.len(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }

    /// The permissions, which an opened file doesn't show on disk.
    pub fn mode(&self) -> u32 {
        self.mode & 0o7777
    }

    /// The owner on disk, or the one that only the builder knows.
    pub fn owner(&self, known: Option<&(u64, u64)>) -> (u64, u64) {
        match (self.owner, known) {
            ((0, 0), Some(known)) => *known,
            ((uid, gid), _) => (uid.into(), gid.into()),
        }
    }

    fn kind(&self) -> u32 {
        self.mode & libc::S_IFMT
    }
}

/// A map by path, as JSON that can hold every path.
#[derive(Default)]
pub(super) struct ByPath<V>(pub BTreeMap<PathBuf, V>);

impl<V: Serialize> Serialize for ByPath<V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Each byte becomes the character with its number.
        let text = |path: &Path| -> String {
            let bytes = path.as_os_str().as_bytes();
            bytes.iter().map(|byte| char::from(*byte)).collect()
        };
        serializer.collect_seq(self.0.iter().map(|(path, value)| (text(path), value)))
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for ByPath<V> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let path = |text: String| -> PathBuf {
            OsString::from_vec(text.chars().map(|byte| byte as u8).collect()).into()
        };
        let entries = Vec::<(String, V)>::deserialize(deserializer)?;
        let entries = entries.into_iter().map(|(text, value)| (path(text), value));
        Ok(Self(entries.collect()))
    }
}

/// Every path under a root filesystem.
pub(super) type Manifest = BTreeMap<PathBuf, Stat>;

/// Files that the build's user can read, although their owner may not: `RUN
/// chmod 000` is no obstacle for root, which the build isn't. They get their
/// modes back when this is dropped.
pub(super) struct Readable {
    root: PathBuf,
    /// What had to be opened, each folder before what is in it.
    opened: Vec<(PathBuf, u32)>,
}

impl Readable {
    /// Closes the files, and puts their new change times in `files`.
    pub fn close(mut self, files: &mut Manifest) -> Result<()> {
        // All names of a file have its change time.
        let mut changed = HashMap::new();
        while let Some((path, mode)) = self.opened.pop() {
            let path = self.root.join(path);
            fs::set_permissions(&path, Permissions::from_mode(mode))?;
            let stat = Stat::new(&fs::symlink_metadata(&path)?);
            changed.insert(stat.inode, stat.changed);
        }
        if changed.is_empty() {
            return Ok(());
        }
        for stat in files.values_mut() {
            if let Some(time) = changed.get(&stat.inode) {
                stat.changed = *time;
            }
        }
        Ok(())
    }
}

/// Gives what was copied from `source`, in a readable root filesystem, the
/// modes of `files`.
pub(super) fn copy_modes(files: &Manifest, root: &Path, source: &Path, copy: &Path) -> Result<()> {
    let source = source.strip_prefix(root.canonicalize()?)?;
    // What is in a folder comes before it, which may be closed then.
    for (path, stat) in files.iter().rev() {
        let Ok(relative) = path.strip_prefix(source) else {
            continue;
        };
        let target = match relative.as_os_str().is_empty() {
            true => copy.to_owned(),
            false => copy.join(relative),
        };
        let copied = fs::symlink_metadata(&target).ok();
        if copied
            .is_some_and(|copied| !copied.is_symlink() && copied.mode() & 0o7777 != stat.mode())
        {
            fs::set_permissions(target, Permissions::from_mode(stat.mode()))?;
        }
    }
    Ok(())
}

impl Drop for Readable {
    fn drop(&mut self) {
        for (path, mode) in self.opened.iter().rev() {
            let _ = fs::set_permissions(self.root.join(path), Permissions::from_mode(*mode));
        }
    }
}

/// The files under `root` as they are, and makes them readable.
pub(super) fn readable(root: &Path) -> Result<(Manifest, Readable)> {
    let all_users = unsafe { libc::geteuid() } == 0;
    fn walk(
        all_users: bool,
        relative: &Path,
        readable: &mut Readable,
        names: &mut HashMap<(u64, u64), Stat>,
        found: &mut Manifest,
    ) -> Result<()> {
        let directory = readable.root.join(relative);
        for entry in
            fs::read_dir(&directory).with_context(|| format!("read /{}", relative.display()))?
        {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            let path = relative.join(entry.file_name());
            let mut stat = Stat::new(&metadata);
            let needs = match metadata.file_type() {
                // Root can read all of them.
                _ if all_users => 0,
                kind if kind.is_dir() => 0o700,
                kind if kind.is_file() => 0o400,
                _ => 0,
            };
            if metadata.is_file() && metadata.nlink() > 1 {
                // It may be open already, under another name.
                stat = names.entry(stat.inode).or_insert(stat).clone();
            }
            if metadata.mode() & needs != needs {
                let mode = metadata.mode() & 0o7777;
                fs::set_permissions(entry.path(), Permissions::from_mode(mode | needs))
                    .with_context(|| format!("read /{}", path.display()))?;
                readable.opened.push((path.clone(), mode));
            }
            if metadata.is_dir() {
                walk(all_users, &path, readable, names, found)?;
            }
            found.insert(path, stat);
        }
        Ok(())
    }
    let mut found = Manifest::new();
    let mut readable = Readable {
        root: root.to_owned(),
        opened: Vec::new(),
    };
    walk(
        all_users,
        Path::new(""),
        &mut readable,
        &mut HashMap::new(),
        &mut found,
    )?;
    Ok((found, readable))
}

/// The files under `root`.
pub(super) fn manifest(root: &Path) -> Result<Manifest> {
    let (mut files, readable) = readable(root)?;
    readable.close(&mut files)?;
    Ok(files)
}

/// Waits until a change made from now on gets a later change time than any
/// in `before`: file systems take it from a clock that ticks every few
/// milliseconds.
pub(super) fn settle(before: &Manifest) {
    let Some(newest) = before.values().map(|stat| stat.changed).max() else {
        return;
    };
    for _ in 0..50 {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME_COARSE, &mut now) };
        #[allow(clippy::unnecessary_cast)] // the types differ between platforms
        if (now.tv_sec as i64, now.tv_nsec as i64) > newest {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Files and their owners at one moment.
pub(super) struct State<'a> {
    pub files: &'a Manifest,
    pub owners: &'a Owners,
}

/// Writes the changes between two states of a readable `root` as a layer. Whiteouts
/// come first. Children come before their directories, so that a directory
/// can be closed to writing after they are in it.
pub(super) fn write_changes(
    root: &Path,
    before: State,
    after: State,
    output: impl Write,
) -> Result<()> {
    let mut archive = tar::Builder::new(output);
    let directory = |files: &Manifest, path: &Path| {
        path.as_os_str().is_empty()
            || files
                .get(path)
                .is_some_and(|stat| stat.kind() == libc::S_IFDIR)
    };
    for (path, old) in before.files {
        let parent = path.parent().unwrap_or(Path::new(""));
        // Without its directory, it went with that.
        if after
            .files
            .get(path)
            .is_some_and(|new| new.kind() == old.kind())
            || !directory(after.files, parent)
        {
            continue;
        }
        let mut name = OsString::from(".wh.");
        name.push(path.file_name().context("removed path without a name")?);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(0);
        header.set_mode(0);
        archive.append_data(&mut header, path.with_file_name(name), io::empty())?;
    }
    let mut links: HashMap<(u64, u64), &Path> = HashMap::new();
    for (path, stat) in after.files.iter().rev() {
        let owner = after.owners.get(path);
        if before.files.get(path) == Some(stat) && before.owners.get(path) == owner {
            continue;
        }
        ensure!(
            whiteout(path).is_none(),
            "reserved file name /{}",
            path.display()
        );
        let source = root.join(path);
        let metadata = fs::symlink_metadata(&source)?;
        let (uid, gid) = stat.owner(owner);
        let mut header = tar::Header::new_gnu();
        header.set_mode(stat.mode());
        header.set_mtime(metadata.mtime().max(0) as u64);
        header.set_uid(uid);
        header.set_gid(gid);
        header.set_size(0);
        let kind = metadata.file_type();
        if kind.is_dir() {
            header.set_entry_type(tar::EntryType::Directory);
            archive.append_data(&mut header, path, io::empty())?;
        } else if kind.is_symlink() {
            header.set_entry_type(tar::EntryType::Symlink);
            archive.append_link(&mut header, path, fs::read_link(&source)?)?;
        } else if kind.is_file() {
            if metadata.nlink() > 1 {
                if let Some(first) = links.get(&stat.inode) {
                    header.set_entry_type(tar::EntryType::Link);
                    archive.append_link(&mut header, path, first)?;
                    continue;
                }
                links.insert(stat.inode, path);
            }
            let file = File::open(&source).with_context(|| format!("read /{}", path.display()))?;
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(metadata.len());
            archive.append_data(&mut header, path, file.take(metadata.len()))?;
        } else {
            bail!(
                "/{} is a {}",
                path.display(),
                if kind.is_fifo() {
                    "named pipe"
                } else if kind.is_socket() {
                    "socket"
                } else {
                    "device"
                }
            );
        }
    }
    archive.into_inner()?.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;
    use crate::{containers::user_namespace::Ids, image::layers};

    fn saved(cache: &LayerCache, store: &Path, key: &str, content: &str) -> String {
        let file = store.join("layer");
        fs::write(&file, content).unwrap();
        let digest = cache.save(key, "RUN x", &file).unwrap();
        fs::remove_file(file).unwrap();
        digest
    }

    #[test]
    fn keeps_the_steps_used_last_within_the_limit() {
        let store = tempfile::tempdir().unwrap();
        let cache = LayerCache::open(store.path(), true).unwrap();
        let first = saved(&cache, store.path(), "a", "aaaa");
        saved(&cache, store.path(), "b", "bbbb");
        saved(&cache, store.path(), "c", "cccc");
        // A step with the same changes as another costs nothing more.
        assert_eq!(saved(&cache, store.path(), "d", "cccc").len(), 64);
        let pin = store.path().join("pin");
        assert_eq!(cache.find("a", &pin), Some(first.clone()));
        assert_eq!(fs::read(&pin).unwrap(), b"aaaa");
        cache.save_image("i", "sha256:1").unwrap();
        cache.save_image("j", "sha256:2").unwrap();
        cache.trim_to(&BTreeSet::from(["sha256:1"]), 8).unwrap();
        let keys: BTreeSet<_> = list(store.path())
            .unwrap()
            .into_iter()
            .map(|(key, record)| (key, record.usage_count))
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from([("a".into(), 2), ("c".into(), 1), ("d".into(), 1)])
        );
        assert_eq!(cache.image("i").as_deref(), Some("sha256:1"));
        assert_eq!(cache.image("j"), None);

        // What a build pinned outlives the cache.
        assert_eq!(
            remove(store.path(), &["a".into(), "c".into()]).unwrap(),
            4,
            "d still needs the changes c made"
        );
        assert_eq!(cache.image("i"), None);
        assert_eq!(cache.find("a", &store.path().join("again")), None);
        assert_eq!(fs::read(&pin).unwrap(), b"aaaa");
        // Without lookups nothing is found, but steps are kept.
        let blind = LayerCache::open(store.path(), false).unwrap();
        assert_eq!(blind.find("d", &store.path().join("again")), None);
    }

    #[test]
    fn hashes_what_a_copy_reads() {
        let temp = tempfile::tempdir().unwrap();
        let tree = temp.path().join("tree");
        fs::create_dir(&tree).unwrap();
        let hash = || hash_tree(&tree, Path::new("tree"), None).unwrap();
        let mut seen = BTreeSet::from([hash()]);
        let file = tree.join("f");
        fs::write(&file, "1").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(seen.insert(hash()));
        File::open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(!seen.insert(hash()), "times don't count");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(seen.insert(hash()));
        fs::rename(&file, tree.join("g")).unwrap();
        assert!(seen.insert(hash()));
        symlink("g", &file).unwrap();
        assert!(seen.insert(hash()));
        fs::create_dir(tree.join("d")).unwrap();
        assert!(seen.insert(hash()));
        fs::rename(tree.join("g"), tree.join("d/g")).unwrap();
        assert!(seen.insert(hash()));
    }

    #[test]
    fn changes_replay_with_links_and_closed_directories() {
        let temp = tempfile::tempdir().unwrap();
        let (one, two) = (temp.path().join("one"), temp.path().join("two"));
        for root in [&one, &two] {
            fs::create_dir_all(root.join("dir")).unwrap();
            fs::write(root.join("dir/x"), "x").unwrap();
            fs::write(root.join("file"), "f").unwrap();
            fs::write(root.join("same"), "s").unwrap();
        }
        let before = manifest(&one).unwrap();
        settle(&before);
        // The same size, at once: only the change time tells.
        fs::write(one.join("file"), "g").unwrap();
        fs::remove_dir_all(one.join("dir")).unwrap();
        symlink("file", one.join("dir")).unwrap();
        fs::hard_link(one.join("file"), one.join("hard")).unwrap();
        fs::create_dir(one.join("closed")).unwrap();
        fs::write(one.join("closed/c"), "c").unwrap();
        fs::set_permissions(one.join("closed"), fs::Permissions::from_mode(0o555)).unwrap();
        let after = manifest(&one).unwrap();
        let layer = temp.path().join("layer");
        let none = Owners::new();
        let owners = Owners::from([("same".into(), (7, 8))]);
        write_changes(
            &one,
            State {
                files: &before,
                owners: &none,
            },
            State {
                files: &after,
                owners: &owners,
            },
            File::create(&layer).unwrap(),
        )
        .unwrap();
        layers::apply(&layer, &two, &Ids::only_root()).unwrap();
        assert_eq!(fs::read(two.join("hard")).unwrap(), b"g");
        let inode = |name: &str| fs::symlink_metadata(two.join(name)).unwrap().ino();
        assert_eq!(inode("file"), inode("hard"));
        assert_eq!(fs::read_link(two.join("dir")).unwrap(), Path::new("file"));
        assert_eq!(fs::read(two.join("closed/c")).unwrap(), b"c");
        assert_eq!(
            fs::metadata(two.join("closed")).unwrap().mode() & 0o7777,
            0o555
        );
        let mut read = Owners::new();
        super::super::layer_owners(&layer, &mut read, &Ids::only_root()).unwrap();
        assert_eq!(read, owners);
        for root in [&one, &two] {
            fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

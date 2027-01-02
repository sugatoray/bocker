use std::{
    collections::BTreeMap,
    fs::{self, File, Permissions},
    io::{self, BufReader, Cursor, Read},
    os::unix::fs::{MetadataExt, PermissionsExt, lchown},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use flate2::read::MultiGzDecoder;

use crate::containers::user_namespace::Ids;

pub fn safe_relative(path: &Path) -> Result<PathBuf> {
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            _ => bail!("invalid archive path {}", path.display()),
        }
    }
    Ok(relative)
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn safe_parent(root: &Path, path: &Path, create: bool) -> Result<PathBuf> {
    let mut current = root.to_owned();
    if let Some(parent) = path.parent() {
        for component in parent.components() {
            current.push(component);
            match metadata(&current)? {
                Some(entry) => ensure!(
                    entry.is_dir(),
                    "layer path crosses a non-directory: {}",
                    current.display()
                ),
                None if create => fs::create_dir(&current)?,
                None => {}
            }
        }
    }
    Ok(root.join(path))
}

pub fn open(path: &Path) -> Result<Box<dyn Read>> {
    decoded(File::open(path)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Plain,
    Gzip,
    Zstd,
}

fn prefix(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut prefix = Vec::with_capacity(4);
    input.take(4).read_to_end(&mut prefix)?;
    Ok(prefix)
}

impl Compression {
    fn from_prefix(prefix: &[u8]) -> Self {
        if prefix.starts_with(&[0x1f, 0x8b]) {
            Self::Gzip
        } else if prefix.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            Self::Zstd
        } else {
            Self::Plain
        }
    }

    pub fn detect(path: &Path) -> Result<Self> {
        Ok(Self::from_prefix(&prefix(&mut File::open(path)?)?))
    }
}

pub fn decoded<'a>(mut input: impl Read + 'a) -> Result<Box<dyn Read + 'a>> {
    let prefix = prefix(&mut input)?;
    let compression = Compression::from_prefix(&prefix);
    let input = BufReader::new(Cursor::new(prefix).chain(input));
    match compression {
        Compression::Plain => Ok(Box::new(input)),
        Compression::Gzip => Ok(Box::new(MultiGzDecoder::new(input))),
        Compression::Zstd => Ok(Box::new(ruzstd::decoding::StreamingDecoder::new(input)?)),
    }
}

const OWNER: u32 = 0o700;

/// Removes a folder, even if folders in it are closed to writing: root in
/// a container can do that, but the user who owns the files can't at once.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    fn open(directory: &Path) -> io::Result<()> {
        let mode = fs::symlink_metadata(directory)?.mode();
        if mode & OWNER != OWNER {
            fs::set_permissions(directory, Permissions::from_mode(mode & 0o7777 | OWNER))?;
        }
        for entry in directory.read_dir()? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open(&entry.path())?;
            }
        }
        Ok(())
    }
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            open(path)?;
            fs::remove_dir_all(path)
        }
        result => result,
    }
}

/// A temporary folder for a root filesystem, which can hold closed folders and
/// files of other users that `TempDir` alone would leave behind.
pub struct Staging(tempfile::TempDir);

impl From<tempfile::TempDir> for Staging {
    fn from(directory: tempfile::TempDir) -> Self {
        Self(directory)
    }
}

impl Staging {
    pub fn new_in(parent: &Path) -> io::Result<Self> {
        tempfile::tempdir_in(parent).map(Self)
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = crate::containers::cleanup::remove_tree(self.0.path());
    }
}

/// Folders opened to writing for a while, with the modes to give back.
pub struct Opened<'a> {
    root: &'a Path,
    modes: BTreeMap<PathBuf, u32>,
}

impl<'a> Opened<'a> {
    pub fn new(root: &'a Path) -> Self {
        Self {
            root,
            modes: BTreeMap::new(),
        }
    }

    /// Opens the folder at `relative`, whose mode is to be `mode` later.
    fn directory(&mut self, relative: &Path, mode: u32) -> Result<()> {
        let mode = mode & 0o7777;
        if mode & OWNER == OWNER {
            self.modes.remove(relative);
        } else {
            self.modes.insert(relative.to_owned(), mode);
            let path = self.root.join(relative);
            fs::set_permissions(path, Permissions::from_mode(mode | OWNER))?;
        }
        Ok(())
    }

    /// Opens the folders on the way to `relative`.
    pub fn parents(&mut self, relative: &Path) -> Result<()> {
        let mut parent = PathBuf::new();
        for component in relative.parent().into_iter().flat_map(Path::components) {
            parent.push(component);
            match metadata(&self.root.join(&parent))? {
                Some(entry) if entry.is_dir() => {
                    if entry.mode() & OWNER != OWNER {
                        self.directory(&parent, entry.mode())?;
                    }
                }
                // Missing, or not a folder: that is for the caller to handle.
                _ => break,
            }
        }
        Ok(())
    }

    /// Closes the folders again, the inner ones first.
    pub fn close(self) -> Result<()> {
        for (relative, mode) in self.modes.iter().rev() {
            let path = self.root.join(relative);
            if metadata(&path)?.is_some_and(|entry| entry.is_dir()) {
                fs::set_permissions(path, Permissions::from_mode(*mode))?;
            }
        }
        Ok(())
    }
}

fn remove(path: &Path) -> Result<()> {
    if let Some(entry) = metadata(path)? {
        if entry.is_dir() {
            remove_tree(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

pub fn whiteout(relative: &Path) -> Option<&[u8]> {
    relative
        .file_name()?
        .as_encoded_bytes()
        .strip_prefix(b".wh.")
}

/// Gives an unpacked entry its owner. One that is not in `ids` becomes root.
fn give(target: &Path, header: &tar::Header, ids: &Ids) -> Result<()> {
    if !ids.has_others() || header.entry_type().is_hard_link() {
        return Ok(());
    }
    let owner = (header.uid().unwrap_or(0), header.gid().unwrap_or(0));
    let (uid, gid) = match ids.has(owner.0, owner.1) {
        true => (owner.0 as u32, owner.1 as u32),
        false => (0, 0),
    };
    let found = fs::symlink_metadata(target)?;
    if (found.uid(), found.gid()) == (uid, gid) {
        return Ok(());
    }
    lchown(target, Some(uid), Some(gid))?;
    // A new owner clears the setuid and setgid bits.
    if found.is_file() && found.mode() & 0o6000 != 0 {
        fs::set_permissions(target, Permissions::from_mode(found.mode() & 0o7777))?;
    }
    Ok(())
}

/// Unpacks a layer over `root`, with setuid, setgid and sticky bits, and with
/// the owners in `ids`.
pub(crate) fn apply(layer: &Path, root: &Path, ids: &Ids) -> Result<()> {
    let mut opened = Opened::new(root);
    // Whiteouts affect lower layers, including when they arrive after new files.
    let mut archive = tar::Archive::new(open(layer)?);
    for entry in archive.entries()? {
        let entry = entry?;
        let relative = safe_relative(&entry.path()?)?;
        let Some(name) = whiteout(&relative) else {
            continue;
        };
        ensure!(entry.header().entry_type().is_file(), "invalid whiteout");
        opened.parents(&relative)?;
        let marker = safe_parent(root, &relative, false)?;
        let parent = marker.parent().context("whiteout without a parent")?;
        if name == b".wh..opq" {
            if parent.exists() {
                for child in parent.read_dir()? {
                    remove(&child?.path())?;
                }
            }
        } else {
            ensure!(!matches!(name, b"" | b"." | b".."), "invalid whiteout name");
            use std::os::unix::ffi::OsStrExt;
            remove(&parent.join(std::ffi::OsStr::from_bytes(name)))?;
        }
    }

    let mut archive = tar::Archive::new(open(layer)?);
    archive.set_preserve_permissions(true);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let relative = safe_relative(&entry.path()?)?;
        if relative.as_os_str().is_empty() || whiteout(&relative).is_some() {
            continue;
        }
        opened.parents(&relative)?;
        let target = safe_parent(root, &relative, true)?;
        let kind = entry.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link(),
            "unsupported layer entry {}",
            relative.display()
        );
        if kind.is_hard_link() {
            let source = safe_relative(&entry.link_name()?.context("missing hardlink source")?)?;
            opened.parents(&source)?;
            let source = safe_parent(root, &source, false)?;
            ensure!(
                metadata(&source)?.is_some_and(|source| source.is_file()),
                "invalid hardlink source"
            );
        }
        if let Some(existing) = metadata(&target)?
            && !(existing.is_dir() && kind.is_dir())
        {
            remove(&target)?;
        }
        ensure!(
            entry.unpack_in(root)?,
            "could not unpack {}",
            relative.display()
        );
        give(&target, entry.header(), ids)
            .with_context(|| format!("change the owner of {}", relative.display()))?;
        if kind.is_dir() {
            opened.directory(&relative, entry.header().mode()?)?;
        }
    }
    opened.close()
}

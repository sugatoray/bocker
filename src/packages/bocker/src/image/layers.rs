use std::{
    fs::{self, File},
    io::{self, BufReader, Cursor, Read},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use flate2::read::MultiGzDecoder;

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

fn remove(path: &Path) -> Result<()> {
    if let Some(entry) = metadata(path)? {
        if entry.is_dir() {
            fs::remove_dir_all(path)?;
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

pub fn apply(layer: &Path, root: &Path) -> Result<()> {
    apply_with(layer, root, false)
}

/// Applies a layer, setuid, setgid and sticky bits included.
pub fn apply_exact(layer: &Path, root: &Path) -> Result<()> {
    apply_with(layer, root, true)
}

fn apply_with(layer: &Path, root: &Path, all_modes: bool) -> Result<()> {
    // Whiteouts affect lower layers, including when they arrive after new files.
    let mut archive = tar::Archive::new(open(layer)?);
    for entry in archive.entries()? {
        let entry = entry?;
        let relative = safe_relative(&entry.path()?)?;
        let Some(name) = whiteout(&relative) else {
            continue;
        };
        ensure!(entry.header().entry_type().is_file(), "invalid whiteout");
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
    archive.set_preserve_permissions(all_modes);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let relative = safe_relative(&entry.path()?)?;
        if relative.as_os_str().is_empty() || whiteout(&relative).is_some() {
            continue;
        }
        let target = safe_parent(root, &relative, true)?;
        let kind = entry.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link(),
            "unsupported layer entry {}",
            relative.display()
        );
        if kind.is_hard_link() {
            let source = safe_relative(&entry.link_name()?.context("missing hardlink source")?)?;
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
    }
    Ok(())
}

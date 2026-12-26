use std::{
    collections::BTreeSet,
    io::Write,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::Entry;
use crate::store::digest;

type Changes = Vec<(u8, PathBuf)>;

pub fn write(before: &Entry, after: &Entry, mut output: impl Write) -> Result<()> {
    let mut changes = Vec::new();
    compare_children(before, after, Path::new("/"), &mut changes)?;
    for (kind, path) in changes {
        output.write_all(&[kind, b' '])?;
        output.write_all(path.as_os_str().as_bytes())?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(())
}

pub fn writable_size(before: &Entry, current: &super::Scope) -> Result<u64> {
    let mut changes = Vec::new();
    let after = current.open(Path::new("/"), true)?;
    compare_children(before, &after, Path::new("/"), &mut changes)?;
    let mut seen = BTreeSet::new();
    let mut bytes = 0u64;
    for (kind, path) in changes {
        if kind == b'D' {
            continue;
        }
        let entry = current.open(&path, false)?;
        if entry.metadata.is_file() && seen.insert(entry.inode()) {
            bytes = bytes.saturating_add(entry.metadata.len());
        }
    }
    Ok(bytes)
}

fn compare_children(
    before: &Entry,
    after: &Entry,
    parent: &Path,
    changes: &mut Changes,
) -> Result<()> {
    let names: BTreeSet<_> = before
        .children()?
        .into_iter()
        .chain(after.children()?)
        .collect();
    for name in names {
        let path = parent.join(&name);
        match (before.child(&name)?, after.child(&name)?) {
            (None, Some(entry)) => add_tree(&entry, &path, changes)?,
            (Some(_), None) => changes.push((b'D', path)),
            (Some(old), Some(new)) => compare(&old, &new, &path, changes)?,
            (None, None) => {}
        }
    }
    Ok(())
}

fn add_tree(entry: &Entry, path: &Path, changes: &mut Changes) -> Result<()> {
    changes.push((b'A', path.to_owned()));
    if entry.is_dir() {
        add_children(entry, path, changes)?;
    }
    Ok(())
}

fn add_children(directory: &Entry, path: &Path, changes: &mut Changes) -> Result<()> {
    for name in directory.children()? {
        let child = directory
            .child(&name)?
            .context("added path disappeared during diff")?;
        add_tree(&child, &path.join(name), changes)?;
    }
    Ok(())
}

fn compare(before: &Entry, after: &Entry, path: &Path, changes: &mut Changes) -> Result<()> {
    let old = &before.metadata;
    let new = &after.metadata;
    let metadata_changed = (old.mode(), old.uid(), old.gid()) != (new.mode(), new.uid(), new.gid());
    if before.is_dir() && after.is_dir() {
        // Put the directory above its children in the listing. A directory with
        // neither a change of its own nor any changed children is omitted.
        let index = changes.len();
        changes.push((b'C', path.to_owned()));
        compare_children(before, after, path, changes)?;
        if !metadata_changed && changes.len() == index + 1 {
            changes.pop();
        }
    } else if old.file_type() != new.file_type() {
        changes.push((b'C', path.to_owned()));
        if after.is_dir() {
            add_children(after, path, changes)?;
        }
    } else {
        let changed = if metadata_changed {
            true
        } else if old.is_symlink() {
            before.link_target()? != after.link_target()?
        } else if old.is_file() {
            (old.len(), old.mtime(), old.mtime_nsec()) != (new.len(), new.mtime(), new.mtime_nsec())
                || digest(before.readable()?)? != digest(after.readable()?)?
        } else {
            old.rdev() != new.rdev()
        };
        if changed {
            changes.push((b'C', path.to_owned()));
        }
    }
    Ok(())
}

/// Write one OCI changeset. The comparison already lists children separately.
pub fn layer(before: &Entry, current: &super::Scope, output: impl Write) -> Result<()> {
    let after = current.open(Path::new("/"), true)?;
    let mut changes = Vec::new();
    compare_children(before, &after, Path::new("/"), &mut changes)?;
    let mut archive = tar::Builder::new(output);
    let mut links = std::collections::HashMap::new();
    for (kind, absolute) in changes {
        let path = absolute.strip_prefix("/")?;
        anyhow::ensure!(
            crate::image::layers::whiteout(path).is_none(),
            "reserved OCI whiteout name {}",
            path.display()
        );
        if kind == b'D' {
            let mut marker = std::ffi::OsString::from(".wh.");
            marker.push(path.file_name().context("missing deleted filename")?);
            let mut header = tar::Header::new_gnu();
            header.set_size(0);
            header.set_mode(0);
            archive.append_data(&mut header, path.with_file_name(marker), std::io::empty())?;
        } else {
            let source = current.open(path, false)?;
            super::archive_entry(&source, path, &mut archive, &mut links, false)?;
        }
    }
    archive.finish()?;
    Ok(())
}

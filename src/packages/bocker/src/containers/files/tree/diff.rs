use std::{
    collections::BTreeSet,
    io::{ErrorKind, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use rustix::io::Errno;

use super::Entry;
use crate::store::digest;

#[derive(Default)]
struct Changes {
    list: Vec<(u8, PathBuf)>,
    /// Leaves out what other container users closed to this one, such as
    /// nginx's cache folders, instead of failing.
    skip_closed: bool,
}

impl Changes {
    fn push(&mut self, kind: u8, path: &Path) {
        self.list.push((kind, path.to_owned()));
    }

    /// The result, or `None` for a closed file or folder that may be left out.
    fn opened<T>(&self, result: Result<T>) -> Result<Option<T>> {
        match result {
            Err(error) if self.skip_closed && is_closed(&error) => Ok(None),
            result => result.map(Some),
        }
    }
}

fn is_closed(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == ErrorKind::PermissionDenied)
            || cause.downcast_ref::<Errno>() == Some(&Errno::ACCESS)
    })
}

pub fn write(before: &Entry, after: &Entry, mut output: impl Write) -> Result<()> {
    let mut changes = Changes::default();
    compare_children(before, after, Path::new("/"), &mut changes)?;
    for (kind, path) in changes.list {
        output.write_all(&[kind, b' '])?;
        output.write_all(path.as_os_str().as_bytes())?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(())
}

/// Whether the runtime made this file, to mount one of Bocker's on it.
fn is_mount_point(entry: &Entry, path: &Path) -> bool {
    entry.metadata.is_file()
        && entry.metadata.len() == 0
        && crate::networks::files::FILES
            .iter()
            .any(|(_, target)| path == Path::new(target))
}

/// The bytes of new and changed files. Files in folders that are closed to
/// this user don't count, so a size never stops `system df` or a prune.
pub fn writable_size(before: &Entry, current: &super::Scope) -> Result<u64> {
    let mut changes = Changes {
        skip_closed: true,
        ..Changes::default()
    };
    let after = current.open(Path::new("/"), true)?;
    compare_children(before, &after, Path::new("/"), &mut changes)?;
    let mut seen = BTreeSet::new();
    let mut bytes = 0u64;
    for (kind, path) in changes.list {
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
    let Some(current) = changes.opened(after.children())? else {
        return Ok(());
    };
    let names: BTreeSet<_> = before.children()?.into_iter().chain(current).collect();
    for name in names {
        let path = parent.join(&name);
        let Some(new) = changes.opened(after.child(&name))? else {
            continue;
        };
        match (before.child(&name)?, new) {
            (None, Some(entry)) => add_tree(&entry, &path, changes)?,
            (Some(_), None) => changes.push(b'D', &path),
            (Some(old), Some(new)) => compare(&old, &new, &path, changes)?,
            (None, None) => {}
        }
    }
    Ok(())
}

fn add_tree(entry: &Entry, path: &Path, changes: &mut Changes) -> Result<()> {
    if is_mount_point(entry, path) {
        return Ok(());
    }
    changes.push(b'A', path);
    if entry.is_dir() {
        add_children(entry, path, changes)?;
    }
    Ok(())
}

fn add_children(directory: &Entry, path: &Path, changes: &mut Changes) -> Result<()> {
    for name in changes.opened(directory.children())?.unwrap_or_default() {
        let Some(child) = changes.opened(directory.child(&name))? else {
            continue;
        };
        let child = child.context("added path disappeared during diff")?;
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
        let index = changes.list.len();
        changes.push(b'C', path);
        compare_children(before, after, path, changes)?;
        if !metadata_changed && changes.list.len() == index + 1 {
            changes.list.pop();
        }
    } else if old.file_type() != new.file_type() {
        changes.push(b'C', path);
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
                || match changes.opened(after.readable())? {
                    Some(after) => digest(before.readable()?)? != digest(after)?,
                    None => false,
                }
        } else {
            old.rdev() != new.rdev()
        };
        if changed {
            changes.push(b'C', path);
        }
    }
    Ok(())
}

/// Write one OCI changeset. The comparison already lists children separately.
pub fn layer(before: &Entry, current: &super::Scope, output: impl Write) -> Result<()> {
    let after = current.open(Path::new("/"), true)?;
    let mut changes = Changes::default();
    compare_children(before, &after, Path::new("/"), &mut changes)?;
    let mut archive = tar::Builder::new(output);
    let mut links = std::collections::HashMap::new();
    for (kind, absolute) in changes.list {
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

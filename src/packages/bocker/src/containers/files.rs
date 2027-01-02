use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use clap::Args;

use crate::{image::layers, image::save, store::Store};

mod commit;
mod tree;
pub use commit::{Commit, CommitOptions, commit};
use tree::{Entry, Scope};

#[derive(Args)]
pub struct Copy {
    /// Preserve source UID and GID where the rootless mapping permits it
    #[arg(short, long)]
    archive: bool,
    /// Follow a symlink at the source path
    #[arg(short = 'L', long)]
    follow_link: bool,
    /// Suppress progress output
    #[arg(short = 'q', long = "quiet")]
    _quiet: bool,
    source: OsString,
    destination: OsString,
}

#[derive(Args)]
pub struct Export {
    /// Write to a file instead of stdout
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    pub container: String,
}

/// One side of a copy.
#[derive(Clone)]
pub enum Operand {
    Host(PathBuf),
    Container(String, PathBuf),
    Stream,
}

impl Operand {
    pub fn parse(value: OsString) -> Result<Self> {
        if value == "-" {
            return Ok(Self::Stream);
        }
        let bytes = value.as_encoded_bytes();
        if let Some(colon) = bytes.iter().position(|byte| *byte == b':')
            && !bytes[..colon].contains(&b'/')
        {
            let name = std::str::from_utf8(&bytes[..colon]).context("invalid container name")?;
            let path = &bytes[colon + 1..];
            let path = OsStr::from_bytes(if path.is_empty() { b"/" } else { path });
            return Ok(Self::Container(name.to_owned(), path.into()));
        }
        Ok(Self::Host(value.into()))
    }

    fn is_container(&self) -> bool {
        matches!(self, Self::Container(..))
    }

    fn location(&self, store: &Store) -> Result<(Scope, &Path)> {
        match self {
            Self::Host(path) => Ok((Scope::host()?, path)),
            Self::Container(name, path) => Ok((
                container_scope(store, &store.resolve_container(name)?.key)?,
                path,
            )),
            Self::Stream => unreachable!("tar streams have no filesystem location"),
        }
    }
}

fn container_scope(store: &Store, name: &str) -> Result<Scope> {
    let bundle = store.bundle(name)?;
    ensure!(bundle.is_dir(), "container {name} does not exist");
    Scope::container(&bundle.join("rootfs"))
}

/// Writes a file into a container that hasn't started, with the folders above
/// it. Below a mount it goes where that comes from.
pub(crate) fn put_file(
    store: &Store,
    container: &str,
    target: &str,
    content: &[u8],
    mode: u32,
) -> Result<()> {
    let _guard = store.lock()?;
    let record = store.resolve_container(container)?;
    let mount = record
        .mounts
        .iter()
        .filter(|mount| Path::new(target).starts_with(&mount.destination))
        .max_by_key(|mount| mount.destination.len());
    let (root, below) = match mount {
        Some(mount) => {
            ensure!(
                mount.rw && mount.kind != "tmpfs",
                "cannot write {target}: {} is a read-only mount or a tmpfs",
                mount.destination
            );
            (PathBuf::from(&mount.source), mount.destination.as_str())
        }
        None => (store.bundle(&record.key)?.join("rootfs"), "/"),
    };
    let relative = layers::safe_relative(Path::new(target).strip_prefix(below)?)?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "cannot write {target}: something is mounted there"
    );
    let path = layers::safe_parent(&root, &relative, true)?;
    // Never through a link.
    if let Ok(entry) = fs::symlink_metadata(&path) {
        ensure!(!entry.is_dir(), "cannot write {target}: it is a folder");
        fs::remove_file(&path)?;
    }
    fs::write(&path, content).with_context(|| format!("write {target}"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

pub fn export(store: &Store, options: Export) -> Result<()> {
    let _guard = store.lock()?;
    let root = container_scope(store, &store.resolve_container(&options.container)?.key)?
        .open(Path::new("/"), true)?;
    let output = options.output.as_deref();
    if let Some(path) = output {
        let parent = Scope::host()?.open(save::output_parent(path), true)?;
        tree::check_overlap(&root, &parent)?;
    }
    save::write_output(output, |output| {
        let mut archive = tar::Builder::new(output);
        tree::append_contents(&root, &mut archive)?;
        archive.finish()?;
        Ok(())
    })
}

pub fn diff(store: &Store, name: &str) -> Result<()> {
    let _guard = store.lock()?;
    let container = store.resolve_container(name)?;
    let name = &container.name;
    let index = store.index()?;
    let image = index
        .images
        .get(&container.image_id)
        .with_context(|| format!("base image {} for {name} is missing", container.image_id))?;
    compare_base(store, &container, image, |before, scope| {
        let current = scope.open(Path::new("/"), true)?;
        tree::diff::write(before, &current, io::stdout().lock())
    })
}

pub(crate) fn writable_size(
    store: &Store,
    container: &crate::containers::Container,
    image: &crate::store::Image,
) -> Result<u64> {
    compare_base(store, container, image, tree::diff::writable_size)
}

fn compare_base<T>(
    store: &Store,
    container: &crate::containers::Container,
    image: &crate::store::Image,
    compare: impl FnOnce(&Entry, &Scope) -> Result<T>,
) -> Result<T> {
    let current = container_scope(store, &container.key)?;
    let baseline = crate::image::layers::Staging::new_in(&store.root)?;
    store.apply_image_layers(image, baseline.path())?;
    let before = Scope::container(baseline.path())?.open(Path::new("/"), true)?;
    compare(&before, &current)
}

pub fn copy(store: &Store, options: Copy) -> Result<()> {
    let source = Operand::parse(options.source)?;
    let destination = Operand::parse(options.destination)?;
    copy_between(
        store,
        source,
        destination,
        options.archive,
        options.follow_link,
    )
}

pub fn copy_between(
    store: &Store,
    source: Operand,
    destination: Operand,
    archive: bool,
    follow_link: bool,
) -> Result<()> {
    ensure!(
        source.is_container() != destination.is_container(),
        "specify exactly one container path"
    );
    // Keep the bundle from being removed while the copy owns directory handles.
    let _guard = store.lock()?;
    match (source, destination) {
        (Operand::Stream, destination) => {
            let (scope, path) = destination.location(store)?;
            let directory = scope.open(path, true)?;
            ensure!(
                directory.is_dir(),
                "tar input requires an existing directory destination"
            );
            let stage = tempfile::tempdir_in(&store.root)?;
            extract_tar(stage.path(), archive)?;
            let stage = Scope::host()?.open(stage.path(), true)?;
            tree::copy_contents(&stage, &directory, archive)
        }
        (source, Operand::Stream) => {
            let (scope, path) = source.location(store)?;
            let entry = scope.open(path, follow_link)?;
            let mut output = tar::Builder::new(io::stdout().lock());
            let name = if contents(path) {
                OsStr::new(".")
            } else {
                source_name(path)
            };
            tree::append(&entry, Path::new(name), &mut output)?;
            output.finish()?;
            Ok(())
        }
        (source, destination) => {
            let (source_scope, source_path) = source.location(store)?;
            let (destination_scope, destination_path) = destination.location(store)?;
            let entry = source_scope.open(source_path, follow_link)?;
            copy_path(
                &entry,
                source_path,
                &destination_scope,
                destination_path,
                archive,
            )
        }
    }
}

fn source_name(path: &Path) -> &OsStr {
    path.file_name().unwrap_or_else(|| OsStr::new("."))
}

fn contents(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    let end = bytes
        .iter()
        .rposition(|byte| *byte != b'/')
        .map_or(0, |last| last + 1);
    source_name(path) == "." || bytes[..end].ends_with(b"/.")
}

fn copy_path(
    entry: &Entry,
    source: &Path,
    scope: &Scope,
    destination: &Path,
    archive: bool,
) -> Result<()> {
    if let Some(directory) = scope.open_optional(destination, true)?
        && directory.is_dir()
    {
        if entry.is_dir() && contents(source) {
            tree::check_overlap(entry, &directory)?;
            return tree::copy_contents(entry, &directory, archive);
        }
        tree::check_overlap(entry, &directory)?;
        return tree::write_entry(entry, &directory, source_name(source), archive);
    }
    if destination.as_os_str().as_encoded_bytes().ends_with(b"/") {
        ensure!(
            entry.is_dir(),
            "destination directory {} does not exist",
            destination.display()
        );
    }

    let mut path = destination.to_path_buf();
    for _ in 0..40 {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path.file_name().context("destination has no filename")?;
        let directory = scope.open(parent, true)?;
        if let Some(existing) = directory.child(name)?
            && existing.is_symlink()
        {
            path = parent.join(existing.link_target()?);
            continue;
        }
        tree::check_overlap(entry, &directory)?;
        return tree::write_entry(entry, &directory, name, archive);
    }
    anyhow::bail!("too many symlinks resolving {}", destination.display())
}

fn extract_tar(stage: &Path, preserve_owner: bool) -> Result<()> {
    let mut archive = tar::Archive::new(layers::decoded(io::stdin().lock())?);
    for item in archive.entries()? {
        let mut item = item?;
        let relative = layers::safe_relative(&item.path()?)?;
        if relative.as_os_str().is_empty() {
            ensure!(item.header().entry_type().is_dir(), "invalid archive root");
            continue;
        }
        let kind = item.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link(),
            "unsupported copy archive entry {}",
            relative.display()
        );
        if preserve_owner {
            let current_uid = u64::from(unsafe { libc::geteuid() });
            let current_gid = u64::from(unsafe { libc::getegid() });
            let uid = item.header().uid()?;
            let gid = item.header().gid()?;
            ensure!(
                (uid == 0 || uid == current_uid) && (gid == 0 || gid == current_gid),
                "archive ownership exceeds the rootless UID/GID mapping"
            );
        }
        layers::safe_parent(stage, &relative, true)?;
        if kind.is_hard_link() {
            let target =
                layers::safe_relative(&item.link_name()?.context("missing hardlink target")?)?;
            let target = layers::safe_parent(stage, &target, false)?;
            ensure!(
                fs::symlink_metadata(target)?.is_file(),
                "invalid copy archive hardlink"
            );
        }
        ensure!(
            item.unpack_in(stage)?,
            "cannot extract {}",
            relative.display()
        );
    }
    Ok(())
}

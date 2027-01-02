use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Seek},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, fs::PermissionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};

use super::user_namespace::{Task, where_permitted, with_all_users};
use crate::{
    containers::Container,
    image::layers,
    image::save,
    store::{Store, read_json},
};

mod commit;
mod mounts;
mod tree;
pub use commit::{Commit, CommitOptions, commit};
use mounts::Mounts;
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

/// One side of a copy, as the command names it.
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

    fn locate(self, store: &Store) -> Result<Location> {
        Ok(match self {
            Self::Host(path) => Location::Host(path.into()),
            Self::Container(name, path) => {
                let key = store.resolve_container(&name)?.key;
                Location::Container {
                    root: container_root(store, &key)?.into(),
                    path: path.into(),
                    mounts: Mounts::of(store, &key)?,
                }
            }
            Self::Stream => Location::Stream,
        })
    }
}

/// One side of a copy, for the process that copies.
#[derive(Serialize, Deserialize)]
enum Location {
    Host(OsString),
    Container {
        root: OsString,
        path: OsString,
        mounts: Mounts,
    },
    Stream,
}

impl Location {
    fn open(&self) -> Result<(Scope, &Path)> {
        match self {
            Self::Host(path) => Ok((Scope::host()?, Path::new(path))),
            Self::Container { root, path, mounts } => {
                let root = Path::new(root);
                let scope = if mounts.is_empty() {
                    Scope::container(root)?
                } else {
                    Scope::container_with_mounts(root)?
                };
                Ok((scope, Path::new(path)))
            }
            Self::Stream => unreachable!("tar streams have no filesystem location"),
        }
    }

    /// Refuses a folder that the container can't change.
    fn check_writable(&self, scope: &Scope, directory: &Entry) -> Result<()> {
        match self {
            Self::Container { .. } => mounts::check_writable(scope, directory),
            _ => Ok(()),
        }
    }
}

fn container_root(store: &Store, name: &str) -> Result<PathBuf> {
    let bundle = store.bundle(name)?;
    ensure!(bundle.is_dir(), "container {name} does not exist");
    Ok(bundle.join("rootfs"))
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
    let (root, below) = match mounted(&record, Path::new(target))? {
        Some(place) => place,
        None => (store.bundle(&record.key)?.join("rootfs"), Path::new("/")),
    };
    let relative = layers::safe_relative(Path::new(target).strip_prefix(below)?)?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "cannot write {target}: something is mounted there"
    );
    // The image may have given the folders above it to another user.
    where_permitted(|| {
        let path = layers::safe_parent(&root, &relative, true)?;
        // Never through a link.
        if let Ok(entry) = fs::symlink_metadata(&path) {
            ensure!(!entry.is_dir(), "cannot write {target}: it is a folder");
            fs::remove_file(&path)?;
        }
        fs::write(&path, content).with_context(|| format!("write {target}"))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        Ok(())
    })
}

/// A path of the host that a container should have as well.
pub(crate) struct Update {
    pub source: PathBuf,
    /// The place in the container, without a `/` at the start.
    pub target: PathBuf,
    /// Whether the user named exactly this place.
    pub whole: bool,
}

/// Updates with their places on the host, for the helper process.
#[derive(Deserialize, Serialize)]
pub struct Request {
    container: String,
    /// The user and group that new files get, if it isn't root.
    owner: Option<(u32, u32)>,
    places: Vec<Place>,
}

// `OsString`, because JSON takes only those paths that are text.
#[derive(Deserialize, Serialize)]
struct Place {
    source: OsString,
    target: OsString,
    /// The folder on the host, and the path in it.
    root: OsString,
    relative: OsString,
    whole: bool,
}

/// Makes places in a running container the same as their sources: it copies a
/// file, makes a folder without what is in it, and removes what has no
/// source. Places below a mount are changed where that comes from. Goes on
/// after an error, and returns the first.
pub(crate) fn update(store: &Store, container: &str, updates: &[Update]) -> Result<()> {
    let _guard = store.lock()?;
    let record = store.resolve_container(container)?;
    let bundle = store.bundle(&record.key)?;
    let rootfs = bundle.join("rootfs");
    let mut first = Ok(());
    let mut places = Vec::with_capacity(updates.len());
    for update in updates {
        let target = Path::new("/").join(&update.target);
        match mounted(&record, &target) {
            Ok(place) => {
                let (root, below) = place.unwrap_or((rootfs.clone(), Path::new("/")));
                places.push(Place {
                    source: update.source.clone().into(),
                    relative: target.strip_prefix(below)?.into(),
                    target: target.into(),
                    root: root.into(),
                    whole: update.whole,
                });
            }
            Err(error) if first.is_ok() => first = Err(error),
            Err(_) => {}
        }
    }
    let mut request = Request {
        container: record.name.clone(),
        owner: None,
        places,
    };
    let process = store.state(&record.key)?["pid"].as_i64();
    let users = process.map(|process| PathBuf::from(format!("/proc/{process}/ns/user")));
    let done = match users {
        // Only its own root can change what other users of the container own.
        Some(users) if fs::read_link(&users)? != fs::read_link("/proc/self/ns/user")? => {
            let config: serde_json::Value = read_json(&bundle.join("config.json"))?;
            let id = |name: &str| config["process"]["user"][name].as_u64().unwrap_or(0) as u32;
            request.owner = Some((id("uid"), id("gid"))).filter(|owner| *owner != (0, 0));
            update_as_container_root(&users, &request)
        }
        _ => where_permitted(|| request.apply()),
    };
    first.and(done)
}

/// A helper process does the work, because only a process with a single
/// thread can enter a user namespace.
fn update_as_container_root(users: &Path, request: &Request) -> Result<()> {
    let mut input = tempfile::tempfile()?;
    serde_json::to_writer(&input, request)?;
    input.rewind()?;
    let output = Command::new(std::env::current_exe()?)
        .arg("internal-update-files")
        .arg(users)
        .stdin(input)
        .output()?;
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message.trim();
    ensure!(
        output.status.success(),
        "{}",
        message.strip_prefix("bocker: ").unwrap_or(message)
    );
    Ok(())
}

/// The helper process (`bocker internal-update-files`).
pub fn serve_update(users: &Path) -> Result<()> {
    let namespace = fs::File::open(users)?;
    // SAFETY: setns takes no pointers and changes only this process.
    if unsafe { libc::setns(namespace.as_raw_fd(), libc::CLONE_NEWUSER) } != 0 {
        return Err(io::Error::last_os_error()).context("enter the container's user namespace");
    }
    let request: Request = serde_json::from_reader(io::stdin().lock())?;
    request.apply()
}

impl Request {
    fn apply(&self) -> Result<()> {
        let mut first = Ok(());
        for place in &self.places {
            let done = Scope::host()
                .and_then(|host| host.open_optional(Path::new(&place.source), place.whole))
                .and_then(|source| {
                    Scope::container(Path::new(&place.root))?.set(
                        Path::new(&place.relative),
                        source.as_ref(),
                        place.whole,
                        self.owner,
                    )
                })
                .with_context(|| {
                    let target = Path::new(&place.target).display();
                    format!("copy to {}:{target}", self.container)
                });
            if first.is_ok() {
                first = done;
            }
        }
        first
    }
}

/// The folder on the host behind the mount that a path of a container is in,
/// with the mount's place. None if it is in none.
fn mounted<'a>(record: &'a Container, target: &Path) -> Result<Option<(PathBuf, &'a Path)>> {
    let mount = record
        .mounts
        .iter()
        .filter(|mount| target.starts_with(&mount.destination))
        .max_by_key(|mount| mount.destination.len());
    let Some(mount) = mount else {
        return Ok(None);
    };
    ensure!(
        mount.rw && mount.kind != "tmpfs",
        "cannot write {}: {} is a read-only mount or a tmpfs",
        target.display(),
        mount.destination
    );
    Ok(Some((
        PathBuf::from(&mount.source),
        Path::new(&mount.destination),
    )))
}

pub fn export(store: &Store, options: Export) -> Result<()> {
    let _guard = store.lock()?;
    let root = container_root(store, &store.resolve_container(&options.container)?.key)?;
    Task::Export {
        root: root.into(),
        output: options.output.map(Into::into),
    }
    .run_with_all_users()
}

pub(super) fn write_export(root: &Path, output: Option<&Path>) -> Result<()> {
    let root = Scope::container(root)?.open(Path::new("/"), true)?;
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
    with_base(store, image, &container, |base| {
        Task::Diff {
            base: base.into(),
            root: container_root(store, &container.key)?.into(),
        }
        .run_with_all_users()
    })
}

pub(super) fn write_diff(base: &Path, root: &Path) -> Result<()> {
    let before = Scope::container(base)?.open(Path::new("/"), true)?;
    let after = Scope::container(root)?.open(Path::new("/"), true)?;
    tree::diff::write(&before, &after, io::stdout().lock())
}

pub(super) fn write_layer(base: &Path, root: &Path, output: &Path) -> Result<()> {
    let before = Scope::container(base)?.open(Path::new("/"), true)?;
    tree::diff::layer(&before, &Scope::container(root)?, fs::File::create(output)?)
}

pub(crate) fn writable_size(
    store: &Store,
    container: &crate::containers::Container,
    image: &crate::store::Image,
) -> Result<u64> {
    let root = container_root(store, &container.key)?;
    with_base(store, image, container, |base| {
        with_all_users(|_| {
            let before = Scope::container(base)?.open(Path::new("/"), true)?;
            tree::diff::writable_size(&before, &Scope::container(&root)?)
        })
    })
}

/// Calls `work` with a folder that has the files of the image, as the
/// container got them.
fn with_base<T>(
    store: &Store,
    image: &crate::store::Image,
    container: &super::Container,
    work: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let baseline = layers::Staging::new_in(&store.root)?;
    store.apply_image_layers(image, baseline.path(), container.file_owners)?;
    work(baseline.path())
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
    Task::Copy(CopyTask {
        // What arrives on this computer belongs to its user.
        archive: archive && destination.is_container(),
        source: source.locate(store)?,
        destination: destination.locate(store)?,
        follow_link,
        staging: store.root.clone().into(),
    })
    .run_with_all_users()
}

/// A copy, for the process that does it.
#[derive(Serialize, Deserialize)]
pub(super) struct CopyTask {
    source: Location,
    destination: Location,
    archive: bool,
    follow_link: bool,
    /// Where to unpack an archive first.
    staging: OsString,
}

impl CopyTask {
    /// Mounts the container's volumes and binds in a mount namespace of this
    /// process.
    pub(super) fn attach_mounts(&self) -> Result<()> {
        for location in [&self.source, &self.destination] {
            if let Location::Container { root, mounts, .. } = location
                && !mounts.is_empty()
            {
                mounts::own_namespace()?;
                mounts.attach(Path::new(root))?;
            }
        }
        Ok(())
    }

    /// Refuses a copy that needs them, where they can't be mounted.
    pub(super) fn check_detached(&self) -> Result<()> {
        for location in [&self.source, &self.destination] {
            if let Location::Container { path, mounts, .. } = location {
                mounts.check_detached(Path::new(path))?;
            }
        }
        Ok(())
    }

    pub(super) fn run(&self) -> Result<()> {
        match (&self.source, &self.destination) {
            (Location::Stream, location) => {
                let (scope, path) = location.open()?;
                let directory = scope.open(path, true)?;
                ensure!(
                    directory.is_dir(),
                    "tar input requires an existing directory destination"
                );
                location.check_writable(&scope, &directory)?;
                let stage = tempfile::tempdir_in(&self.staging)?;
                extract_tar(stage.path(), self.archive)?;
                let stage = Scope::host()?.open(stage.path(), true)?;
                tree::copy_contents(&stage, &directory, self.archive)
            }
            (source, Location::Stream) => {
                let (scope, path) = source.open()?;
                let entry = scope.open(path, self.follow_link)?;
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
                let (source_scope, source_path) = source.open()?;
                let (destination_scope, destination_path) = destination.open()?;
                let entry = source_scope.open(source_path, self.follow_link)?;
                let (directory, name) =
                    target(&entry, source_path, &destination_scope, destination_path)?;
                destination.check_writable(&destination_scope, &directory)?;
                tree::check_overlap(&entry, &directory)?;
                match name {
                    Some(name) => tree::write_entry(&entry, &directory, &name, self.archive),
                    None => tree::copy_contents(&entry, &directory, self.archive),
                }
            }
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

/// The folder to copy to, and the name that `entry` gets there. Without a
/// name, its contents go into the folder.
fn target(
    entry: &Entry,
    source: &Path,
    scope: &Scope,
    destination: &Path,
) -> Result<(Entry, Option<OsString>)> {
    if let Some(directory) = scope.open_optional(destination, true)?
        && directory.is_dir()
    {
        let name = (!entry.is_dir() || !contents(source)).then(|| source_name(source).to_owned());
        return Ok((directory, name));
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
        return Ok((directory, Some(name.to_owned())));
    }
    anyhow::bail!("too many symlinks resolving {}", destination.display())
}

fn extract_tar(stage: &Path, preserve_owner: bool) -> Result<()> {
    let mut archive = tar::Archive::new(layers::decoded(io::stdin().lock())?);
    // Root of a user namespace can give files to the container's other users.
    let all_users = unsafe { libc::geteuid() } == 0;
    archive.set_preserve_ownerships(preserve_owner && all_users);
    let mut folders = Vec::new();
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
        if preserve_owner && !all_users {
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
        if kind.is_dir() {
            folders.push((relative, item.header().mtime()?));
        }
    }
    // Last, because each file changes the time of its folder.
    for (relative, time) in folders.iter().rev() {
        let folder = layers::safe_parent(stage, relative, false)?;
        let time = UNIX_EPOCH + Duration::from_secs(*time);
        fs::File::open(folder)?.set_modified(time)?;
    }
    Ok(())
}

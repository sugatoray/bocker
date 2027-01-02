use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::{self, File, FileTimes, Metadata, Permissions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, chown},
    },
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rustix::{
    fs::{self as at, AtFlags, FileType, Gid, Mode, OFlags, ResolveFlags, Uid},
    io::Errno,
};

type Inode = (u64, u64);

pub(super) mod diff;

pub struct Scope {
    root: File,
    confined: Option<ResolveFlags>,
}

impl Scope {
    pub fn host() -> Result<Self> {
        Ok(Self {
            root: File::open(".")?,
            confined: None,
        })
    }

    pub fn container(root: &Path) -> Result<Self> {
        Self::confined(root, ResolveFlags::NO_MAGICLINKS | ResolveFlags::NO_XDEV)
    }

    /// The same, where the container's mounts are attached.
    pub fn container_with_mounts(root: &Path) -> Result<Self> {
        Self::confined(root, ResolveFlags::NO_MAGICLINKS)
    }

    fn confined(root: &Path, flags: ResolveFlags) -> Result<Self> {
        let fd = at::open(
            root,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .with_context(|| format!("open container filesystem {}", root.display()))?;
        Ok(Self {
            root: fd.into(),
            confined: Some(flags),
        })
    }

    pub fn root(&self) -> &File {
        &self.root
    }

    fn resolve(&self, path: &Path, follow: bool) -> rustix::io::Result<File> {
        let mut flags = OFlags::PATH | OFlags::CLOEXEC;
        if !follow {
            flags |= OFlags::NOFOLLOW;
        }
        let fd = if let Some(confined) = self.confined {
            at::openat2(
                &self.root,
                path,
                flags,
                Mode::empty(),
                ResolveFlags::IN_ROOT | confined,
            )
        } else {
            at::openat(&self.root, path, flags, Mode::empty())
        }?;
        Ok(fd.into())
    }

    pub fn open(&self, path: &Path, follow: bool) -> Result<Entry> {
        let file = self
            .resolve(path, follow)
            .with_context(|| format!("open copy path {}", path.display()))?;
        Entry::new(file, self.confined)
    }

    pub fn open_optional(&self, path: &Path, follow: bool) -> Result<Option<Entry>> {
        match self.resolve(path, follow) {
            Ok(file) => Ok(Some(Entry::new(file, self.confined)?)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("open copy path {}", path.display())),
        }
    }
}

impl Scope {
    /// The folder at `path`, which is made with those above it if it is
    /// missing.
    fn directory(&self, path: &Path) -> Result<Entry> {
        let place = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        if let Some(entry) = self.open_optional(place, true)? {
            ensure!(entry.is_dir(), "{} is not a folder", path.display());
            return Ok(entry);
        }
        let name = path.file_name().context("invalid folder")?;
        let parent = self.directory(path.parent().unwrap_or(Path::new("")))?;
        at::mkdirat(&parent.file, name, Mode::from_raw_mode(0o755))
            .with_context(|| format!("create {}", path.display()))?;
        let entry = parent.child(name)?.context("the folder disappeared")?;
        entry
            .readable()?
            .set_permissions(Permissions::from_mode(0o755))?;
        Ok(entry)
    }

    /// Makes `path` the same as `source`, or removes it if there is none. Of
    /// a folder, this is only the folder itself. A file takes the place of a
    /// folder, unless that is `fixed`. What is new belongs to `owner`.
    pub fn set(
        &self,
        path: &Path,
        source: Option<&Entry>,
        fixed: bool,
        owner: Option<(u32, u32)>,
    ) -> Result<()> {
        let Some(source) = source else {
            return self.remove(path);
        };
        let (uid, gid) = owner.unzip();
        let (uid, gid) = (uid.map(Uid::from_raw), gid.map(Gid::from_raw));
        let mode = Permissions::from_mode(source.metadata.mode() & 0o7777);
        // The place of a mount has no name, and is always there.
        let Some(name) = path.file_name() else {
            ensure!(source.is_dir(), "a mount is in the place of the file");
            return Ok(self.directory(path)?.readable()?.set_permissions(mode)?);
        };
        if source.is_dir() {
            let existing = self.open_optional(path, true)?;
            let new = !existing.is_some_and(|entry| entry.is_dir());
            if new {
                self.remove(path)?;
            }
            let directory = self.directory(path)?.readable()?;
            if new {
                at::fchown(&directory, uid, gid)?;
            }
            return Ok(directory.set_permissions(mode)?);
        }
        let directory = self.directory(path.parent().unwrap_or(Path::new("")))?;
        if let Some(existing) = directory.child(name)?
            && existing.is_dir()
        {
            ensure!(!fixed, "cannot copy a file over a directory");
            self.remove(path)?;
        }
        if source.is_symlink() {
            write_entry(source, &directory, name, false)?;
            at::chownat(&directory.file, name, uid, gid, AtFlags::SYMLINK_NOFOLLOW)?;
            return Ok(());
        }
        ensure!(source.metadata.is_file(), "unsupported copy source type");
        // A program that waits for the file finds all of it at once.
        let base = directory.proc_path();
        let mut temporary = tempfile::NamedTempFile::new_in(&base)?;
        io::copy(&mut source.readable()?, &mut temporary)?;
        at::fchown(temporary.as_file(), uid, gid)?;
        copy_metadata(temporary.as_file(), &source.metadata, false)?;
        temporary.persist(base.join(name))?;
        Ok(())
    }

    fn remove(&self, path: &Path) -> Result<()> {
        let name = path.file_name().context("a mount can't be removed")?;
        let parent = path.parent().filter(|path| !path.as_os_str().is_empty());
        let Some(parent) = self.open_optional(parent.unwrap_or(Path::new(".")), true)? else {
            return Ok(());
        };
        let place = parent.proc_path().join(name);
        match parent.child(name)? {
            None => Ok(()),
            Some(entry) if entry.is_dir() => Ok(fs::remove_dir_all(place)?),
            Some(_) => Ok(fs::remove_file(place)?),
        }
    }
}

pub struct Entry {
    file: File,
    metadata: Metadata,
    confined: Option<ResolveFlags>,
}

impl Entry {
    fn new(file: File, confined: Option<ResolveFlags>) -> Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            file,
            metadata,
            confined,
        })
    }

    fn proc_path(&self) -> PathBuf {
        descriptor_path(&self.file)
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    fn inode(&self) -> Inode {
        (self.metadata.dev(), self.metadata.ino())
    }

    pub fn is_dir(&self) -> bool {
        self.metadata.is_dir()
    }

    pub fn is_symlink(&self) -> bool {
        self.metadata.is_symlink()
    }

    pub fn link_target(&self) -> Result<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let target = at::readlinkat(&self.file, "", Vec::new())?;
        Ok(OsString::from_vec(target.into_bytes()).into())
    }

    pub fn child(&self, name: &OsStr) -> Result<Option<Self>> {
        ensure!(self.is_dir(), "copy target is not a directory");
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let child = if let Some(confined) = self.confined {
            at::openat2(&self.file, name, flags, Mode::empty(), confined)
        } else {
            at::openat(&self.file, name, flags, Mode::empty())
        };
        match child {
            Ok(file) => Ok(Some(Self::new(file.into(), self.confined)?)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("open copy entry {name:?}")),
        }
    }

    fn children(&self) -> Result<Vec<OsString>> {
        let mut names = self
            .proc_path()
            .read_dir()?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort_unstable();
        Ok(names)
    }

    fn readable(&self) -> Result<File> {
        Ok(File::open(self.proc_path())?)
    }
}

pub(super) fn descriptor_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub fn check_overlap(source: &Entry, parent: &Entry) -> Result<()> {
    if source.is_dir() {
        let source = fs::read_link(source.proc_path())?;
        let destination = fs::read_link(parent.proc_path())?;
        ensure!(
            !destination.starts_with(source),
            "cannot copy a directory into itself"
        );
    }
    Ok(())
}

/// What a copy has written so far.
#[derive(Default)]
struct Done {
    /// The new folder. A bind mount can show it in the source, too.
    folder: Option<Inode>,
    links: HashMap<Inode, File>,
}

pub fn copy_contents(source: &Entry, destination: &Entry, archive: bool) -> Result<()> {
    let mut done = Done {
        folder: Some(destination.inode()),
        ..Done::default()
    };
    write_contents(source, destination, archive, &mut done)
}

fn write_contents(
    source: &Entry,
    destination: &Entry,
    archive: bool,
    done: &mut Done,
) -> Result<()> {
    for name in source.children()? {
        // A running container can delete a file at any time.
        let Some(entry) = source.child(&name)? else {
            continue;
        };
        if Some(entry.inode()) != done.folder && !entry.metadata.file_type().is_socket() {
            write(&entry, destination, &name, archive, done)?;
        }
    }
    Ok(())
}

fn copy_metadata(file: &File, metadata: &Metadata, archive: bool) -> Result<()> {
    if archive {
        let target = file.metadata()?;
        if target.uid() != metadata.uid() || target.gid() != metadata.gid() {
            at::fchown(
                file,
                Some(Uid::from_raw(metadata.uid())),
                Some(Gid::from_raw(metadata.gid())),
            )?;
        }
    }
    file.set_permissions(Permissions::from_mode(metadata.mode() & 0o7777))?;
    file.set_times(FileTimes::new().set_modified(metadata.modified()?))?;
    Ok(())
}

pub fn write_entry(source: &Entry, directory: &Entry, name: &OsStr, archive: bool) -> Result<()> {
    write(source, directory, name, archive, &mut Done::default())
}

fn write(
    source: &Entry,
    directory: &Entry,
    name: &OsStr,
    archive: bool,
    done: &mut Done,
) -> Result<()> {
    let mut components = Path::new(name).components();
    ensure!(
        matches!(components.next(), Some(std::path::Component::Normal(_)))
            && components.next().is_none(),
        "invalid copy destination name"
    );
    let existing = directory.child(name)?;
    if source.is_dir() {
        if let Some(target) = &existing {
            ensure!(
                target.is_dir(),
                "cannot copy a directory over a non-directory"
            );
        } else {
            at::mkdirat(&directory.file, name, Mode::RWXU)?;
        }
        let target = directory
            .child(name)?
            .context("copy destination disappeared")?;
        ensure!(target.is_dir(), "copy target is not a directory");
        // The container can have this very folder as a mount.
        if source.inode() == target.inode() {
            return Ok(());
        }
        done.folder.get_or_insert(target.inode());
        write_contents(source, &target, archive, done)?;
        copy_metadata(&target.readable()?, &source.metadata, archive)?;
    } else {
        ensure!(
            existing.as_ref().is_none_or(|target| !target.is_dir()),
            "cannot copy a file over a directory"
        );
        if source.is_symlink() {
            if existing.is_some() {
                at::unlinkat(&directory.file, name, AtFlags::empty())?;
            }
            at::symlinkat(source.link_target()?, &directory.file, name)?;
            if archive {
                at::chownat(
                    &directory.file,
                    name,
                    Some(Uid::from_raw(source.metadata.uid())),
                    Some(Gid::from_raw(source.metadata.gid())),
                    AtFlags::SYMLINK_NOFOLLOW,
                )?;
            }
        } else if source.metadata.file_type().is_fifo() {
            if existing.is_some() {
                at::unlinkat(&directory.file, name, AtFlags::empty())?;
            }
            at::mknodat(
                &directory.file,
                name,
                FileType::Fifo,
                Mode::RUSR | Mode::WUSR,
                0,
            )?;
            let target = directory
                .child(name)?
                .context("copy destination disappeared")?;
            let path = target.proc_path();
            if archive {
                chown(
                    &path,
                    Some(source.metadata.uid()),
                    Some(source.metadata.gid()),
                )?;
            }
            fs::set_permissions(
                path,
                Permissions::from_mode(source.metadata.mode() & 0o7777),
            )?;
        } else {
            ensure!(source.metadata.is_file(), "unsupported copy source type");
            write_file(source, directory, name, archive, &mut done.links)?;
        }
    }
    Ok(())
}

fn write_file(
    source: &Entry,
    directory: &Entry,
    name: &OsStr,
    archive: bool,
    links: &mut HashMap<Inode, File>,
) -> Result<()> {
    let base = directory.proc_path();
    if let Some(previous) = links.get(&source.inode()) {
        // Link the pinned inode rather than reopening the earlier destination by name.
        let staging = tempfile::tempdir_in(&base)?;
        let alias = staging.path().join("link");
        at::linkat(
            at::CWD,
            descriptor_path(previous),
            at::CWD,
            &alias,
            AtFlags::SYMLINK_FOLLOW,
        )?;
        at::renameat(at::CWD, &alias, &directory.file, name)?;
    } else {
        let mut temporary = tempfile::NamedTempFile::new_in(&base)?;
        io::copy(&mut source.readable()?, &mut temporary)?;
        copy_metadata(temporary.as_file(), &source.metadata, archive)?;
        let file = temporary
            .persist(base.join(name))
            // This also deletes the temporary file.
            .map_err(|error| error.error)
            .with_context(|| format!("replace {name:?}"))?;
        if source.metadata.nlink() > 1 {
            links.insert(source.inode(), file);
        }
    }
    Ok(())
}

pub fn append(source: &Entry, path: &Path, archive: &mut tar::Builder<impl Write>) -> Result<()> {
    archive_entry(source, path, archive, &mut HashMap::new(), true)
}

pub fn append_contents(source: &Entry, archive: &mut tar::Builder<impl Write>) -> Result<()> {
    archive_children(source, Path::new(""), archive, &mut HashMap::new())
}

fn archive_children(
    source: &Entry,
    path: &Path,
    archive: &mut tar::Builder<impl Write>,
    links: &mut HashMap<Inode, PathBuf>,
) -> Result<()> {
    for name in source.children()? {
        let Some(child) = source.child(&name)? else {
            continue;
        };
        archive_entry(&child, &path.join(name), archive, links, true)?;
    }
    Ok(())
}

fn archive_entry(
    source: &Entry,
    path: &Path,
    archive: &mut tar::Builder<impl Write>,
    links: &mut HashMap<Inode, PathBuf>,
    recurse: bool,
) -> Result<()> {
    if source.metadata.file_type().is_socket() {
        return Ok(());
    }
    let mut header = tar::Header::new_gnu();
    header.set_metadata(&source.metadata);
    header.set_mode(source.metadata.mode() & 0o7777);
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    // Root of a user namespace sees the owners as the container does.
    let all_users = uid == 0;
    let owner = |id: u32, own: u32| match id {
        id if all_users => id.into(),
        id if id == own => 0,
        _ => 65534,
    };
    header.set_uid(owner(source.metadata.uid(), uid));
    header.set_gid(owner(source.metadata.gid(), gid));

    if source.is_dir() {
        archive.append_data(&mut header, path, io::empty())?;
        if recurse {
            archive_children(source, path, archive, links)?;
        }
    } else if source.is_symlink() {
        archive.append_link(&mut header, path, source.link_target()?)?;
    } else if source.metadata.file_type().is_fifo() {
        archive.append_data(&mut header, path, io::empty())?;
    } else {
        ensure!(source.metadata.is_file(), "unsupported copy source type");
        if let Some(previous) = links.get(&source.inode()) {
            header.set_entry_type(tar::EntryType::Link);
            header.set_size(0);
            archive.append_link(&mut header, path, previous)?;
        } else {
            // The file can change, but not the size in its header.
            let size = source.metadata.len();
            let content = source.readable()?.chain(io::repeat(0)).take(size);
            archive.append_data(&mut header, path, content)?;
            if source.metadata.nlink() > 1 {
                links.insert(source.inode(), crate::image::layers::safe_relative(path)?);
            }
        }
    }
    Ok(())
}

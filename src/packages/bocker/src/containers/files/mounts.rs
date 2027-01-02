//! Shows `cp` the volumes and binds of a container where the container sees
//! them. As in Docker, they're there whether the container runs or not, and a
//! tmpfs, `/dev` and `/proc` are the folders of the root filesystem.

use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    os::fd::AsRawFd,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use rustix::{
    fs::{self as at, Mode, OFlags, StatVfsMountFlags},
    mount::{self, MountFlags, MountPropagationFlags},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::tree::{Entry, Scope, descriptor_path};
use crate::{
    containers::Container,
    networks::files::FILES,
    store::{Store, read_json},
};

#[derive(Serialize, Deserialize)]
struct Mount {
    source: OsString,
    destination: String,
    recursive: bool,
    read_only: bool,
    /// One of the files that Bocker itself mounts, such as `/etc/hosts`.
    network_file: bool,
}

/// What a container has in place of its root filesystem's own files.
#[derive(Serialize, Deserialize)]
pub(super) struct Mounts {
    mounts: Vec<Mount>,
    read_only_root: bool,
}

impl Mounts {
    pub fn of(store: &Store, key: &str) -> Result<Self> {
        let bundle = store.bundle(key)?;
        let record: Container = read_json(&bundle.join("container.json"))?;
        let spec: Value = read_json(&bundle.join("config.json"))?;
        let mut mounts = Vec::new();
        for mount in spec["mounts"].as_array().into_iter().flatten() {
            let (Some(source), Some(destination)) =
                (mount["source"].as_str(), mount["destination"].as_str())
            else {
                continue;
            };
            let chosen = record
                .mounts
                .iter()
                .any(|mount| mount.destination == destination);
            let network_file = !chosen && FILES.iter().any(|(_, path)| *path == destination);
            if mount["type"] != "bind" || !(chosen || network_file) {
                continue;
            }
            let option = |name: &str| {
                let options = mount["options"].as_array().into_iter().flatten();
                options.into_iter().any(|option| option == name)
            };
            mounts.push(Mount {
                source: source.into(),
                destination: destination.to_owned(),
                recursive: option("rbind"),
                read_only: option("ro"),
                network_file,
            });
        }
        Ok(Self {
            mounts,
            read_only_root: spec["root"]["readonly"] == true,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.mounts.is_empty() && !self.read_only_root
    }

    /// Mounts them on `root`. This needs a mount namespace of its own.
    pub fn attach(&self, root: &Path) -> Result<()> {
        if self.read_only_root {
            mount::mount_bind_recursive(root, root).context("mount the root filesystem")?;
        }
        let scope = Scope::container_with_mounts(root)?;
        let mut read_only = Vec::new();
        for mount in &self.mounts {
            let (source, destination) = (Path::new(&mount.source), &mount.destination);
            let metadata = match fs::metadata(source) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => bail!(
                    "the source {} of the mount {destination} does not exist",
                    source.display()
                ),
                Err(error) => {
                    return Err(error).with_context(|| format!("open {}", source.display()));
                }
            };
            let failed = || format!("mount {} at {destination}", source.display());
            let point = mount_point(&scope, Path::new(destination), metadata.is_dir())
                .with_context(failed)?;
            let point = descriptor_path(point.file());
            if mount.recursive {
                mount::mount_bind_recursive(source, &point)
            } else {
                mount::mount_bind(source, &point)
            }
            .with_context(failed)?;
            if mount.read_only {
                read_only.push(scope.open(Path::new(destination), true)?);
            }
        }
        // Last, because there can be a mount point in a read-only mount.
        for mount in &read_only {
            close(mount.file())?;
        }
        if self.read_only_root {
            close(&File::open(root)?)?;
        }
        Ok(())
    }

    /// Without the mounts, a copy may not read or write the files that they
    /// hide, as if those were the container's.
    pub fn check_detached(&self, path: &Path) -> Result<()> {
        let mut plain = PathBuf::from("/");
        for component in path.components() {
            match component {
                Component::Normal(name) => plain.push(name),
                Component::ParentDir => drop(plain.pop()),
                _ => {}
            }
        }
        for mount in self.mounts.iter().filter(|mount| !mount.network_file) {
            let destination = &mount.destination;
            ensure!(
                !plain.starts_with(destination),
                "{destination} is a mount, which cp can't reach, because this computer \
                 allows no user namespace"
            );
            if Path::new(destination).starts_with(&plain) {
                eprintln!(
                    "bocker: warning: cp leaves out the mount {destination}, because this \
                     computer allows no user namespace"
                );
            }
        }
        Ok(())
    }
}

/// Opens where to mount, and creates it if it's missing, as the runtime does.
fn mount_point(scope: &Scope, destination: &Path, directory: bool) -> Result<Entry> {
    let mut path = PathBuf::from("/");
    let mut entry = scope.open(&path, true)?;
    let mut names = destination.components().skip(1).peekable();
    while let Some(name) = names.next() {
        path.push(name);
        entry = match scope.open_optional(&path, true)? {
            Some(entry) => entry,
            None => {
                let name = name.as_os_str();
                if directory || names.peek().is_some() {
                    at::mkdirat(entry.file(), name, Mode::from_raw_mode(0o755))?;
                } else {
                    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
                    at::openat(entry.file(), name, flags, Mode::from_raw_mode(0o644))?;
                }
                scope.open(&path, true)?
            }
        };
    }
    Ok(entry)
}

/// Makes a mount read-only. The flags that it has already must stay, because
/// a user namespace can't clear those of the computer.
fn close(mount: &File) -> Result<()> {
    let has = at::fstatvfs(mount)?.f_flag;
    let mut flags = MountFlags::BIND | MountFlags::RDONLY;
    for (given, flag) in [
        (StatVfsMountFlags::NOSUID, MountFlags::NOSUID),
        (StatVfsMountFlags::NODEV, MountFlags::NODEV),
        (StatVfsMountFlags::NOEXEC, MountFlags::NOEXEC),
        (StatVfsMountFlags::NOATIME, MountFlags::NOATIME),
        (StatVfsMountFlags::NODIRATIME, MountFlags::NODIRATIME),
        (StatVfsMountFlags::RELATIME, MountFlags::RELATIME),
    ] {
        if has.contains(given) {
            flags |= flag;
        }
    }
    mount::mount_remount(descriptor_path(mount), flags, "").context("make a mount read-only")
}

/// Keeps the mounts of this process to itself.
pub(super) fn own_namespace() -> Result<()> {
    // SAFETY: unshare takes no pointers and changes only this process.
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error()).context("create a mount namespace");
    }
    let flags = MountPropagationFlags::PRIVATE | MountPropagationFlags::REC;
    mount::mount_change("/", flags).context("create a mount namespace")
}

/// Says why nothing can be written to `directory`.
pub(super) fn check_writable(scope: &Scope, directory: &Entry) -> Result<()> {
    if at::fstatvfs(directory.file())?
        .f_flag
        .contains(StatVfsMountFlags::RDONLY)
    {
        ensure!(
            mount_id(scope.root())? != mount_id(directory.file())?,
            "container rootfs is marked read-only"
        );
        bail!("mounted volume is marked read-only");
    }
    Ok(())
}

fn mount_id(file: &File) -> Result<String> {
    let text = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    let id = text.lines().find_map(|line| line.strip_prefix("mnt_id:"));
    Ok(id.context("no mount ID")?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_without_user_namespaces_refuses_what_a_mount_hides() {
        let mount = |destination: &str, network_file| Mount {
            source: "/source".into(),
            destination: destination.into(),
            recursive: true,
            read_only: false,
            network_file,
        };
        let mounts = Mounts {
            mounts: vec![mount("/data/db", false), mount("/etc/hosts", true)],
            read_only_root: false,
        };
        for path in ["/data/db", "data/db/file", "/etc/../data/./db/"] {
            let error = mounts.check_detached(Path::new(path)).unwrap_err();
            assert!(
                error.to_string().contains("/data/db is a mount"),
                "{error:#}"
            );
        }
        for path in ["/", "/data", "/data/dbs", "/etc/hosts", "/data/db/.."] {
            mounts.check_detached(Path::new(path)).unwrap();
        }
    }
}

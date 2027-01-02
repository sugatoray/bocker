//! Whether the host has the cgroup v2 hierarchy that rootless containers
//! need.

use std::{
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// Where the runtime looks for cgroups.
fn root() -> PathBuf {
    std::env::var_os("BOCKER_CGROUP_ROOT_PATH")
        .filter(|path| !path.is_empty())
        .map_or_else(|| "/sys/fs/cgroup".into(), PathBuf::from)
}

/// Where the runtime puts containers: beside the cgroup of this process.
pub(super) fn beside_this_one() -> Result<PathBuf> {
    let own = fs::read_to_string("/proc/self/cgroup")?;
    let own = own.lines().find_map(|line| line.strip_prefix("0::"));
    let own = Path::new(own.context("this host has no cgroup v2")?);
    Ok(own.parent().unwrap_or(own).to_owned())
}

/// The folder of a cgroup, whose path starts with `/`.
pub(super) fn folder(path: &Path) -> PathBuf {
    root().join(path.strip_prefix("/").unwrap_or(path))
}

/// Why the bundled runtime can't use this host's cgroups, or None with
/// cgroup v2. A hybrid host mounts v2 below a tmpfs root, and the runtime
/// uses the v1 controllers there, so only the root counts.
pub(crate) fn problem() -> Option<String> {
    let root = root();
    let path = CString::new(root.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    let v2 = unsafe { libc::statfs(path.as_ptr(), &mut stat) } == 0
        && stat.f_type as u64 == libc::CGROUP2_SUPER_MAGIC as u64;
    (!v2).then(|| {
        format!(
            "need cgroup v2, but {} is not a cgroup v2 mount on this host (cgroup v1 is unsupported; \
             on systemd hosts, boot with systemd.unified_cgroup_hierarchy=1)",
            root.display()
        )
    })
}

/// Explains a container that the runtime could not start, if the host's
/// cgroups can be the cause.
pub(crate) fn start_note() -> Option<String> {
    problem().map(|problem| format!("Bocker containers {problem}"))
}

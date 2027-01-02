//! `--ipc`, `--pid`, `--uts`, `--cgroupns`, `--userns` and
//! `--cgroup-parent`: what a container shares with the host or with another
//! container.
//!
//! A process can join the namespaces of another container only together with
//! the user namespace that owns them. So such a container has no ID mappings
//! of its own, as on a user-defined network.

use std::{
    ffi::CString,
    fs,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Container, cgroups};
use crate::store::Store;

const OF_CONTAINER: &str = "container:";

/// The options, and what a container's record keeps of them.
#[derive(clap::Args, Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Namespaces {
    /// Shared memory: private, shareable, none, host or container:NAME
    #[arg(long, value_name = "MODE", value_parser = ipc)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipc: Option<String>,
    /// Processes: host or container:NAME (its own, if not set)
    #[arg(long, value_name = "MODE", value_parser = pid)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<String>,
    /// Host name: host (its own, if not set)
    #[arg(long, value_name = "MODE", value_parser = uts)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uts: Option<String>,
    /// Names of the cgroups it sees: private or host
    #[arg(long, value_name = "MODE", value_parser = cgroupns)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cgroupns: Option<String>,
    /// Accepts host, as Docker does. The container's root stays your user
    #[arg(long, value_name = "MODE", value_parser = userns)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userns: Option<String>,
    /// Put the container's cgroup into this one, which you can write to
    #[arg(long, value_name = "PATH")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cgroup_parent: Option<String>,
}

fn mode(text: &str, option: &str, known: &[&str], container: bool) -> Result<String> {
    let of_container = container
        && text
            .strip_prefix(OF_CONTAINER)
            .is_some_and(|name| !name.is_empty());
    ensure!(
        text.is_empty() || of_container || known.contains(&text),
        "invalid {option} mode {text:?}: use {}{}",
        known.join(", "),
        if container { " or container:NAME" } else { "" }
    );
    Ok(text.to_owned())
}

pub(crate) fn ipc(text: &str) -> Result<String> {
    mode(text, "IPC", &["private", "shareable", "none", "host"], true)
}

pub(crate) fn pid(text: &str) -> Result<String> {
    mode(text, "PID", &["host"], true)
}

pub(crate) fn uts(text: &str) -> Result<String> {
    mode(text, "UTS", &["host"], false)
}

pub(crate) fn cgroupns(text: &str) -> Result<String> {
    mode(text, "cgroup namespace", &["private", "host"], false)
}

pub(crate) fn userns(text: &str) -> Result<String> {
    mode(text, "user namespace", &["host"], false)
}

fn is_host(mode: &Option<String>) -> bool {
    mode.as_deref() == Some("host")
}

/// The container of `container:NAME`.
fn container(mode: &Option<String>) -> Option<&str> {
    mode.as_deref()?.strip_prefix(OF_CONTAINER)
}

fn remove(spec: &mut Value, kind: &str) {
    if let Some(all) = spec["linux"]["namespaces"].as_array_mut() {
        all.retain(|namespace| namespace["type"] != kind);
    }
}

/// Lets `spec` join the namespace at `path`, or make its own.
fn point(spec: &mut Value, kind: &str, path: Option<String>) {
    let all = spec["linux"]["namespaces"].as_array_mut();
    for namespace in all.into_iter().flatten() {
        if namespace["type"] == kind
            && let Some(entry) = namespace.as_object_mut()
        {
            match &path {
                Some(path) => entry.insert("path".into(), json!(path)),
                None => entry.remove("path"),
            };
        }
    }
}

impl Namespaces {
    pub(super) fn validate(&self, names: bool) -> Result<()> {
        ensure!(
            !(names && is_host(&self.uts)),
            "conflicting options: hostname and the UTS mode"
        );
        Ok(())
    }

    pub(super) fn own_ipc(&self) -> bool {
        !is_host(&self.ipc)
    }

    /// What the spec needs for the modes that don't depend on a running
    /// container.
    pub(super) fn apply(&self, spec: &mut Value) -> Result<()> {
        let mounts = spec["mounts"].as_array_mut().context("spec mounts")?;
        match self.ipc.as_deref() {
            Some("none") => mounts.retain(|mount| mount["destination"] != "/dev/shm"),
            Some("host") => {
                for mount in mounts.iter_mut().filter(|m| m["destination"] == "/dev/shm") {
                    *mount = json!({"destination": "/dev/shm", "type": "bind", "source": "/dev/shm",
                        "options": ["bind", "rw", "nosuid", "noexec", "nodev"]});
                }
            }
            _ => {}
        }
        if is_host(&self.pid) {
            // The kernel mounts a new /proc only in a PID namespace of the
            // container's own.
            for mount in mounts.iter_mut().filter(|m| m["destination"] == "/proc") {
                *mount = json!({"destination": "/proc", "type": "bind", "source": "/proc",
                    "options": ["rbind", "nosuid", "noexec", "nodev"]});
            }
        }
        for (mode, kind) in [(&self.ipc, "ipc"), (&self.pid, "pid"), (&self.uts, "uts")] {
            if is_host(mode) {
                remove(spec, kind);
            }
        }
        if is_host(&self.uts)
            && let Some(spec) = spec.as_object_mut()
        {
            spec.remove("hostname");
        }
        if !is_host(&self.cgroupns) {
            let all = spec["linux"]["namespaces"].as_array_mut();
            all.context("spec namespaces")?
                .push(json!({"type": "cgroup"}));
        }
        Ok(())
    }

    /// Docker's `HostConfig` fields.
    pub(super) fn host_config(&self, host: &mut Value) {
        let text = |mode: &Option<String>| json!(mode.as_deref().unwrap_or_default());
        let or_private = |mode: &Option<String>| match mode.as_deref() {
            None | Some("") => json!("private"),
            Some(mode) => json!(mode),
        };
        host["IpcMode"] = or_private(&self.ipc);
        host["PidMode"] = text(&self.pid);
        host["UTSMode"] = text(&self.uts);
        host["CgroupnsMode"] = or_private(&self.cgroupns);
        host["UsernsMode"] = text(&self.userns);
        host["CgroupParent"] = text(&self.cgroup_parent);
        host["Cgroup"] = json!("");
    }

    /// Whether processes can outlive the container's first one, which ends
    /// them only in a PID namespace of its own.
    fn shares_processes(&self) -> bool {
        is_host(&self.pid) || container(&self.pid).is_some()
    }
}

impl Container {
    /// The IDs of the containers whose namespaces it joins.
    pub fn joined(&self) -> impl Iterator<Item = &str> {
        let modes = self.requested.as_ref().map(|r| &r.namespaces);
        modes
            .into_iter()
            .flat_map(|modes| [container(&modes.ipc), container(&modes.pid)])
            .flatten()
    }
}

/// A running container whose namespaces another one joins.
struct Target {
    record: Container,
    pid: i64,
}

impl Target {
    fn namespace(&self, kind: &str) -> String {
        format!("/proc/{}/ns/{kind}", self.pid)
    }
}

impl Store {
    /// The modes with the ID of each container they name, because its name
    /// can change.
    pub(super) fn resolve_namespaces(&self, modes: &Namespaces) -> Result<Namespaces> {
        let mut modes = modes.clone();
        for mode in [&mut modes.ipc, &mut modes.pid] {
            if let Some(name) = container(mode) {
                let id = self.resolve_container(name)?.id;
                *mode = Some(format!("{OF_CONTAINER}{id}"));
            }
        }
        Ok(modes)
    }

    fn target(&self, id: &str, what: &str) -> Result<Target> {
        let record = self
            .resolve_container(id)
            .with_context(|| format!("join the {what} namespace"))?;
        let state = self.state(&record.key)?;
        let pid = state["pid"].as_i64().filter(|pid| *pid > 0);
        match pid {
            Some(pid) if matches!(state["status"].as_str(), Some("running" | "paused")) => {
                Ok(Target { record, pid })
            }
            _ => bail!(
                "cannot join the {what} namespace: container {} is not running",
                record.name
            ),
        }
    }

    /// Lets `spec` join the containers that `record` names, for a start.
    /// `join_networks` has run before, and decided on the user namespace if
    /// the container is on a user-defined network. Returns the process whose
    /// `/dev/shm` the container shares.
    pub(super) fn join_containers(
        &self,
        record: &Container,
        bundle: &Path,
        spec: &mut Value,
    ) -> Result<Option<i64>> {
        let default = Namespaces::default();
        let requested = record.requested.as_ref();
        let modes = requested.map_or(&default, |requested| &requested.namespaces);
        let ipc = container(&modes.ipc)
            .map(|id| self.target(id, "IPC"))
            .transpose()?;
        if let Some(target) = &ipc {
            let shared = target.record.requested.as_ref();
            ensure!(
                shared.is_some_and(|r| r.namespaces.ipc.as_deref() == Some("shareable")),
                "cannot join the IPC namespace: container {} does not share it; create it with \
                 --ipc shareable",
                target.record.name
            );
        }
        let pid = container(&modes.pid)
            .map(|id| self.target(id, "PID"))
            .transpose()?;
        for (target, kind) in [(&ipc, "ipc"), (&pid, "pid")] {
            point(spec, kind, target.as_ref().map(|t| t.namespace(kind)));
        }
        for target in ipc.iter().chain(&pid) {
            self.join_user_namespace(record, target, bundle, spec)?;
        }
        Ok(ipc.map(|target| target.pid))
    }

    fn join_user_namespace(
        &self,
        record: &Container,
        target: &Target,
        bundle: &Path,
        spec: &mut Value,
    ) -> Result<()> {
        let path = target.namespace("user");
        let wanted = fs::read_link(&path).with_context(|| format!("read {path}"))?;
        let all = spec["linux"]["namespaces"].as_array();
        let current = all
            .into_iter()
            .flatten()
            .find(|namespace| namespace["type"] == "user")
            .and_then(|namespace| namespace["path"].as_str())
            .map(str::to_owned);
        match current {
            Some(current) => ensure!(
                fs::read_link(&current).is_ok_and(|current| current == wanted),
                "container {} cannot join container {}: without root, both must be on \
                 user-defined networks, or neither of them",
                record.name,
                target.record.name
            ),
            None => crate::networks::wiring::share_user_namespace(
                bundle,
                spec,
                &path,
                &format!(
                    "container {} uses user or group IDs that container {} does not map; run that \
                     one with the same --user",
                    record.name, target.record.name
                ),
            )?,
        }
        if let Some(network) = target.record.networks.keys().next() {
            crate::networks::check_shareable(spec, network)?;
        }
        Ok(())
    }
}

/// Gives the spec the cgroup of `--cgroup-parent`, and a known one to a
/// container whose processes `end_processes` has to find.
pub(super) fn place(key: &str, record: &Container, spec: &mut Value) -> Result<()> {
    let Some(modes) = record.requested.as_ref().map(|r| &r.namespaces) else {
        return Ok(());
    };
    let parent = modes.cgroup_parent.as_deref().filter(|p| !p.is_empty());
    if parent.is_none() && !modes.shares_processes() {
        return Ok(());
    }
    let own = cgroups::beside_this_one()?;
    let folder = match parent {
        None => own,
        // `..` ends at the top, as in Docker.
        Some(parent) => {
            let mut path = PathBuf::new();
            for part in Path::new(parent).components() {
                match part {
                    Component::Normal(part) => path.push(part),
                    Component::ParentDir => {
                        path.pop();
                    }
                    _ => {}
                }
            }
            if parent.starts_with('/') {
                Path::new("/").join(path)
            } else {
                own.join(path)
            }
        }
    };
    if let Some(parent) = parent {
        let folder = cgroups::folder(&folder.join(key));
        fs::create_dir_all(&folder).with_context(|| {
            format!(
                "--cgroup-parent {parent}: cannot make {}; without root, it must be in a cgroup \
                 that belongs to you",
                folder.display()
            )
        })?;
    }
    spec["linux"]["cgroupsPath"] = json!(folder.join(key));
    Ok(())
}

/// Ends what is left of a container that shares its PID namespace, after its
/// first process ended. Otherwise the kernel has done it.
pub(super) fn end_processes(bundle: &Path) {
    let end = || -> Result<()> {
        let record: Container = crate::store::read_json(&bundle.join("container.json"))?;
        if !record
            .requested
            .is_some_and(|requested| requested.namespaces.shares_processes())
        {
            return Ok(());
        }
        let spec: Value = crate::store::read_json(&bundle.join("config.json"))?;
        let path = spec["linux"]["cgroupsPath"].as_str().context("cgroup")?;
        // Never end anything but the container.
        ensure!(Path::new(path).file_name() == bundle.file_name(), "cgroup");
        let folder = cgroups::folder(Path::new(path));
        let own = std::process::id().to_string();
        let inside = fs::read_to_string(folder.join("cgroup.procs"))?;
        ensure!(inside.lines().all(|pid| pid != own), "cgroup");
        fs::write(folder.join("cgroup.kill"), "1")?;
        Ok(())
    };
    // The cgroup is gone if nothing was left.
    let _ = end();
}

fn check(result: libc::c_long) -> std::io::Result<libc::c_long> {
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Runs as a hook in the new container's namespaces, before its root is the
/// root. Puts the `/dev/shm` of the container with process `pid` into it. A
/// mount of another mount namespace can't be bound by its path.
pub(crate) fn share_memory(pid: i64, bundle: &Path) -> Result<()> {
    let open = |path: String| fs::File::open(&path).with_context(|| format!("open {path}"));
    let theirs = open(format!("/proc/{pid}/ns/mnt"))?;
    let ours = open("/proc/self/ns/mnt".into())?;
    let target = CString::new(bundle.join("rootfs/dev/shm").as_os_str().as_bytes())?;
    let source = c"/dev/shm";
    let empty = c"";
    unsafe {
        // The kernel refuses setns while the current folder is shared.
        check(libc::unshare(libc::CLONE_FS).into())?;
        check(libc::setns(theirs.as_raw_fd(), libc::CLONE_NEWNS).into())
            .context("enter the mount namespace")?;
        let tree = check(libc::syscall(
            libc::SYS_open_tree,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::OPEN_TREE_CLONE | libc::OPEN_TREE_CLOEXEC,
        ));
        check(libc::setns(ours.as_raw_fd(), libc::CLONE_NEWNS).into())
            .context("return to the mount namespace")?;
        let tree = OwnedFd::from_raw_fd(tree.context("find /dev/shm")? as i32);
        // Its own one is below.
        check(libc::umount2(target.as_ptr(), libc::MNT_DETACH).into())
            .context("unmount /dev/shm")?;
        check(libc::syscall(
            libc::SYS_move_mount,
            tree.as_raw_fd(),
            empty.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::MOVE_MOUNT_F_EMPTY_PATH,
        ))
        .context("mount /dev/shm")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_those_of_docker() {
        for good in ["", "private", "shareable", "none", "host", "container:a"] {
            assert!(ipc(good).is_ok(), "{good}");
        }
        for bad in ["container:", "bogus", "Host"] {
            assert!(ipc(bad).is_err() && pid(bad).is_err(), "{bad}");
        }
        assert!(pid("container:a").is_ok() && pid("private").is_err());
        assert!(uts("host").is_ok() && uts("private").is_err() && uts("container:a").is_err());
        assert!(cgroupns("private").is_ok() && cgroupns("container:a").is_err());
        assert!(userns("host").is_ok() && userns("private").is_err());
    }
}

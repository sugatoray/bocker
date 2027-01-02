//! `/sys` in a container: the kernel's `sysfs`, and the container's cgroup.

use std::{io, os::unix::process::CommandExt, path::Path, process::Command};

use serde_json::{Value, json};

const CGROUPS: &str = "/sys/fs/cgroup";

/// Whether the kernel lets this user mount `sysfs` in new namespaces. It
/// refuses where its own `/sys` is missing or partly hidden, as in some
/// containers and sandboxes. A failed mount would stop the container, so this
/// tries it in a process of its own.
fn mountable() -> bool {
    let mut probe = Command::new("/proc/self/exe");
    // Nothing in here may allocate, because other threads may hold locks.
    unsafe {
        probe.pre_exec(|| {
            let namespaces = libc::CLONE_NEWUSER | libc::CLONE_NEWNS | libc::CLONE_NEWNET;
            let flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_RDONLY;
            if libc::unshare(namespaces) != 0
                || libc::mount(
                    c"sysfs".as_ptr(),
                    c"/sys".as_ptr(),
                    c"sysfs".as_ptr(),
                    flags,
                    std::ptr::null(),
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            // The program is never started.
            libc::_exit(0)
        });
    }
    probe.status().is_ok_and(|status| status.success())
}

/// The mounts for a container with a network namespace of its own, or with
/// that of the host.
pub(super) fn mounts(host_network: bool, privileged: bool) -> Vec<Value> {
    let mode = if privileged { "rw" } else { "ro" };
    let sys = if host_network {
        // Only the host's root may mount what shows the host's network.
        json!({"destination": "/sys", "type": "bind", "source": "/sys",
            "options": ["rbind", "nosuid", "noexec", "nodev", mode]})
    } else if mountable() {
        json!({"destination": "/sys", "type": "sysfs", "source": "sysfs",
            "options": ["nosuid", "noexec", "nodev", mode]})
    } else {
        return Vec::new();
    };
    let mut mounts = vec![sys];
    // Version 1 has a folder for each controller, which need root.
    if Path::new(CGROUPS).join("cgroup.controllers").exists() {
        mounts.push(
            json!({"destination": CGROUPS, "type": "cgroup", "source": "cgroup",
            "options": ["nosuid", "noexec", "nodev", "relatime", mode]}),
        );
    }
    mounts
}

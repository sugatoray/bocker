//! Work on files as root of a user namespace with the users of a container.
//! This user can't open what other container users have closed, but that root
//! can. A helper process does the work, because only a process with a single
//! thread can enter a user namespace.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use super::files;
use crate::networks::holder::map_user;

/// What the helper does. It shares the standard streams and the folder of its
/// caller. The paths are `OsString`s, which JSON can hold whatever they are.
#[derive(Serialize, Deserialize)]
pub(super) enum Task {
    /// Deletes a folder.
    Remove(OsString),
    Copy(files::CopyTask),
    /// Writes the files below `root` to `output`, or to standard output.
    Export {
        root: OsString,
        output: Option<OsString>,
    },
    /// Lists the changes between `base` and `root`.
    Diff {
        base: OsString,
        root: OsString,
    },
    /// Writes them to `output` as a layer.
    Layer {
        base: OsString,
        root: OsString,
        output: OsString,
    },
}

impl Task {
    fn run(&self) -> Result<()> {
        match self {
            Self::Remove(path) => fs::remove_dir_all(path)
                .with_context(|| format!("delete {}", Path::new(path).display())),
            Self::Copy(task) => task.run(),
            Self::Export { root, output } => {
                files::write_export(Path::new(root), output.as_ref().map(Path::new))
            }
            Self::Diff { base, root } => files::write_diff(Path::new(base), Path::new(root)),
            Self::Layer { base, root, output } => {
                files::write_layer(Path::new(base), Path::new(root), Path::new(output))
            }
        }
    }

    /// Runs the task as root of a user namespace, or as this user where the
    /// computer allows no such namespace.
    pub(super) fn run_with_all_users(&self) -> Result<()> {
        if self.run_as_container_root()? {
            return Ok(());
        }
        if let Self::Copy(task) = self {
            task.check_detached()?;
        }
        self.run()
    }

    /// Returns false, before any work, if there can be no such namespace.
    pub(super) fn run_as_container_root(&self) -> Result<bool> {
        let (mut ours, theirs) = UnixStream::pair()?;
        let inherited = theirs.as_raw_fd();
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("internal-as-container-root")
            .arg(inherited.to_string())
            .arg(serde_json::to_string(self)?)
            .stderr(Stdio::piped());
        // SAFETY: fcntl is async-signal-safe, and `theirs` is open until the
        // process has started.
        unsafe {
            command.pre_exec(move || match libc::fcntl(inherited, libc::F_SETFD, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let child = command.spawn()?;
        drop(theirs);
        // The helper closes its end if it can't enter a namespace, and stops
        // if we close ours without the reply.
        let mapped = ours.read_exact(&mut [0]).is_ok()
            && map_user(child.id()).is_ok()
            && ours.write_all(b"m").is_ok();
        drop(ours);
        let result = child.wait_with_output()?;
        if !mapped {
            return Ok(false);
        }
        let error = String::from_utf8_lossy(&result.stderr);
        let error = error.trim();
        if !result.status.success() {
            bail!("{}", error.strip_prefix("bocker: ").unwrap_or(error));
        }
        if !error.is_empty() {
            eprintln!("{error}");
        }
        Ok(true)
    }
}

/// The helper process (`bocker internal-as-container-root`).
pub fn serve(caller: RawFd, task: &OsStr) -> Result<()> {
    let task: Task = serde_json::from_slice(task.as_encoded_bytes())?;
    ensure!(caller > 2, "invalid file descriptor");
    // SAFETY: the caller opened it for this process alone.
    let mut caller = unsafe { File::from_raw_fd(caller) };
    // SAFETY: unshare takes no pointers and changes only this process.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return Err(std::io::Error::last_os_error()).context("create a user namespace");
    }
    caller.write_all(b"u")?;
    caller
        .read_exact(&mut [0])
        .context("the user namespace was not mapped")?;
    drop(caller);
    if let Task::Copy(task) = &task {
        task.attach_mounts()?;
    }
    task.run()
}

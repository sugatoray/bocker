//! Work on files as root of a user namespace with the users of a container.
//! This user can't open what other container users have closed, but that root
//! can. A helper process does the work, because only a process with a single
//! thread can enter a user namespace.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    panic::{self, AssertUnwindSafe},
    path::Path,
    process::{Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::files;
use crate::{containers::users, networks::holder::map_user};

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

/// The users and groups of a container that files on this computer can have.
#[derive(Clone, Default)]
pub(crate) struct Ids {
    users: Vec<[u64; 3]>,
    groups: Vec<[u64; 3]>,
}

impl Ids {
    /// Only root, who is the user that runs Bocker. Files of others belong to
    /// root then, too.
    pub fn only_root() -> Self {
        Self::default()
    }

    /// Whether files can belong to others than root.
    pub fn has_others(&self) -> bool {
        self.users.len() > 1 && self.groups.len() > 1
    }

    /// Whether a file can have this owner and group.
    pub fn has(&self, user: u64, group: u64) -> bool {
        let within = |ranges: &[[u64; 3]], id: u64| {
            id == 0
                || ranges
                    .iter()
                    .any(|[first, _, size]| (*first..first + size).contains(&id))
        };
        within(&self.users, user) && within(&self.groups, group)
    }
}

/// Set in a copy of this process that `with_all_users` made.
static IDS: OnceLock<Ids> = OnceLock::new();

/// Set when such a copy could not act as root, to try it only once.
static NO_ROOT: AtomicBool = AtomicBool::new(false);

/// Whether this process can act as another user, as root can. Some computers
/// allow a user namespace, but not that.
fn can_switch_users() -> bool {
    // SAFETY: setfsuid takes no pointers. It gives the ID from before, also
    // when it changes nothing.
    unsafe {
        libc::setfsuid(1);
        libc::geteuid() == 0 && libc::setfsuid(0) == 1
    }
}

/// Does `work` as root of a user namespace with the users of a container, in a
/// copy of this process. Thus it can't change anything in memory: what it
/// returns comes back as JSON. Where there are no users other than root, or
/// inside such work, this process does it.
pub(crate) fn with_all_users<T: Serialize + DeserializeOwned>(
    work: impl FnOnce(&Ids) -> Result<T>,
) -> Result<T> {
    if let Some(ids) = IDS.get() {
        return work(ids);
    }
    let (users, groups, others) = users::holder_mappings();
    if !others || NO_ROOT.load(Ordering::Relaxed) {
        return work(&Ids::only_root());
    }
    let ids = Ids { users, groups };
    let (mut ours, mut theirs) = UnixStream::pair()?;
    // SAFETY: the copy has one thread, and ends in this block without the
    // cleanup of its caller.
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(std::io::Error::last_os_error()).context("start a process");
    }
    if child == 0 {
        drop(ours);
        let done = panic::catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: unshare takes no pointers and changes only this process.
            if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0
                || theirs.write_all(b"u").is_err()
                || theirs.read_exact(&mut [0]).is_err()
                || !can_switch_users()
                || theirs.write_all(b"r").is_err()
            {
                return;
            }
            let ids = IDS.get_or_init(|| ids);
            let result = work(ids).map_err(|error| format!("{error:#}"));
            if let Ok(result) = serde_json::to_vec(&result) {
                let _ = theirs.write_all(&result);
            }
        }));
        // SAFETY: this ends only the copy.
        unsafe { libc::_exit(i32::from(done.is_err())) };
    }
    drop(theirs);
    let mapped = ours.read_exact(&mut [0]).is_ok()
        && map_user(child as u32).is_ok()
        && ours.write_all(b"m").is_ok()
        && ours.read_exact(&mut [0]).is_ok();
    let mut result = Vec::new();
    let read = match mapped {
        true => ours.read_to_end(&mut result).map(|_| ()),
        // The copy ends when it finds the socket closed.
        false => ours.shutdown(Shutdown::Both),
    };
    while unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) } < 0
        && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted
    {}
    if !mapped {
        NO_ROOT.store(true, Ordering::Relaxed);
        return work(&Ids::only_root());
    }
    read?;
    serde_json::from_slice::<Result<T, String>>(&result)
        .context("the work as root of a user namespace stopped")?
        .map_err(anyhow::Error::msg)
}

/// Does `work`, and again with `with_all_users` if this user may not.
pub(crate) fn where_permitted<T: Serialize + DeserializeOwned>(
    work: impl Fn() -> Result<T>,
) -> Result<T> {
    match work() {
        Err(error) if is_denied(&error) => with_all_users(|_| work()),
        result => result,
    }
}

fn is_denied(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == ErrorKind::PermissionDenied)
    })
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

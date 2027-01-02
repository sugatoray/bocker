//! `--init`: Bocker's own binary, mounted at `/sbin/docker-init`, runs as
//! the container's first process and starts the workload as its child. Like
//! tini in Docker, it forwards signals, reaps orphaned processes and exits
//! with the workload's status.

use std::{
    ffi::{CString, OsString},
    fs,
    io::{self, Write},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::Container;

const NAME: &str = "docker-init";
pub(super) const PATH: &str = "/sbin/docker-init";

/// The init binary on the host: `BOCKER_INIT_BINARY_PATH`, else Bocker.
fn binary() -> Result<PathBuf> {
    let path = match std::env::var_os("BOCKER_INIT_BINARY_PATH").filter(|path| !path.is_empty()) {
        Some(path) => std::path::absolute(path)?,
        None => std::env::current_exe()?,
    };
    ensure!(
        path.is_file(),
        "init binary not found: {} (BOCKER_INIT_BINARY_PATH names another)",
        path.display()
    );
    Ok(path)
}

/// Makes the init the container's first process. Each start does this
/// again, because Bocker's binary can move after the container is created.
pub(super) fn apply(record: &Container, spec: &mut Value) -> Result<()> {
    if !record.init {
        return Ok(());
    }
    let source = binary()?;
    let source = source
        .to_str()
        .context("the init binary's path must be UTF-8")?;
    let mounts = spec["mounts"].as_array_mut().context("spec mounts")?;
    mounts.retain(|mount| mount["destination"] != PATH);
    mounts.push(json!({
        "destination": PATH, "type": "bind", "source": source,
        "options": ["bind", "ro", "nosuid", "nodev"],
    }));
    let args = spec["process"]["args"]
        .as_array_mut()
        .context("missing process arguments")?;
    if command(record, args).len() == args.len() {
        args.splice(0..0, [json!(PATH), json!("--")]);
    }
    Ok(())
}

/// The user's command in a container's process arguments, without the init.
pub(crate) fn command<'a>(record: &Container, args: &'a [Value]) -> &'a [Value] {
    match args {
        [init, dashes, rest @ ..] if record.init && init == PATH && dashes == "--" => rest,
        args => args,
    }
}

/// Warns when the init needs a dynamic loader, which the image may lack.
/// Released Bocker binaries are static.
pub(super) fn check() -> Result<()> {
    let path = binary()?;
    if is_dynamic(&path).with_context(|| format!("read init binary {}", path.display()))? {
        eprintln!(
            "bocker: warning: the init binary {} is dynamically linked and may not run in this image; set BOCKER_INIT_BINARY_PATH to a static one",
            path.display()
        );
    }
    Ok(())
}

/// Whether a file is a 64-bit little-endian ELF program with an interpreter.
fn is_dynamic(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::FileExt;
    const PT_INTERP: u32 = 3;
    let file = fs::File::open(path)?;
    let mut header = [0; 64];
    if file.read_exact_at(&mut header, 0).is_err() || !header.starts_with(b"\x7fELF\x02\x01") {
        return Ok(false);
    }
    let short = |at: usize| u64::from(u16::from_le_bytes([header[at], header[at + 1]]));
    let table = u64::from_le_bytes(header[32..40].try_into().expect("eight bytes"));
    for index in 0..short(56) {
        let mut kind = [0; 4];
        let at = table.saturating_add(index * short(54));
        if file.read_exact_at(&mut kind, at).is_err() {
            break;
        }
        if u32::from_le_bytes(kind) == PT_INTERP {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Runs as the init if this process was started under its name.
pub(crate) fn dispatch() {
    let mut args = std::env::args_os();
    let named = args
        .next()
        .is_some_and(|name| Path::new(&name).file_name() == Some(NAME.as_ref()));
    if named {
        std::process::exit(run(args.collect()));
    }
}

fn complain(message: std::fmt::Arguments<'_>) {
    // Nothing is left to do if stderr is gone.
    let _ = writeln!(io::stderr(), "{NAME}: {message}");
}

/// Gives every signal its default action. A process hands the signals that it
/// ignores down to the programs it starts, such as SIGINT after `&` in a
/// script or SIGHUP after nohup, and a shell in there can't `trap` them.
///
/// It is safe between fork and exec.
pub(crate) fn default_signals() {
    for signal in 1..=64 {
        // This fails only for SIGKILL, SIGSTOP and those of the C library.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
}

/// Starts the workload and looks after it until it exits. The process has
/// one thread, so forking is safe.
fn run(mut args: Vec<OsString>) -> i32 {
    if args.first().is_some_and(|arg| arg == "--") {
        args.remove(0);
    }
    if args.is_empty() {
        complain(format_args!("no command to run"));
        return 1;
    }
    let shown = args[0].to_string_lossy().into_owned();
    let args: Vec<CString> = args
        .into_iter()
        .map(|arg| CString::new(arg.into_vec()).expect("arguments have no NUL"))
        .collect();
    let mut argv: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
    argv.push(std::ptr::null());

    unsafe {
        // Take every signal from the queue, except those that report a fault
        // in the init itself.
        let mut waited: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut waited);
        for signal in [
            libc::SIGFPE,
            libc::SIGILL,
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGABRT,
            libc::SIGTRAP,
            libc::SIGSYS,
            libc::SIGTTIN,
            libc::SIGTTOU,
        ] {
            libc::sigdelset(&mut waited, signal);
        }
        let mut original: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_SETMASK, &waited, &mut original);
        // The init leaves the terminal's foreground group below.
        libc::signal(libc::SIGTTIN, libc::SIG_IGN);
        libc::signal(libc::SIGTTOU, libc::SIG_IGN);

        let child = libc::fork();
        if child < 0 {
            complain(format_args!("fork: {}", io::Error::last_os_error()));
            return 1;
        }
        if child == 0 {
            // A process group of its own, in the foreground if there is a
            // terminal. Without one, this fails and changes nothing.
            libc::setpgid(0, 0);
            libc::tcsetpgrp(libc::STDIN_FILENO, libc::getpgrp());
            default_signals();
            libc::sigprocmask(libc::SIG_SETMASK, &original, std::ptr::null_mut());
            libc::execvp(argv[0], argv.as_ptr());
            let error = io::Error::last_os_error();
            let text = error.to_string();
            let text = text.split(" (os error").next().unwrap_or_default();
            complain(format_args!("exec {shown}: {text}"));
            libc::_exit(match error.raw_os_error() {
                Some(libc::ENOENT) => 127,
                _ => 126,
            });
        }
        loop {
            let signal = libc::sigwaitinfo(&waited, std::ptr::null_mut());
            if signal > 0 && signal != libc::SIGCHLD {
                // The workload may have changed users or just exited.
                libc::kill(child, signal);
            }
            // One SIGCHLD can stand for several exits.
            loop {
                let mut status = 0;
                let pid = libc::waitpid(-1, &mut status, libc::WNOHANG);
                if pid <= 0 {
                    break;
                }
                if pid == child {
                    return if libc::WIFSIGNALED(status) {
                        128 + libc::WTERMSIG(status)
                    } else {
                        libc::WEXITSTATUS(status)
                    };
                }
            }
        }
    }
}

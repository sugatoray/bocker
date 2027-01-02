//! Commands in a running container, for `exec`, `compose exec` and the
//! Engine API.
//!
//! A command that can go on without its client gets a keeper: a process of
//! its own that starts it, holds its terminal, and records its end. Docker's
//! daemon does this. The client and the keeper share a socket, the keeper's
//! standard input. On it, the keeper sends:
//!
//! - `E`, an exit status, a space and a text, if the command can't start.
//! - `S` once it runs, with the terminal's descriptor if it has one.
//! - `X` and the exit status at its end.
//!
//! The end of the client's side means that the client is gone.

use std::{
    fs::{self, File},
    io::{self, IsTerminal, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    Failure, RuntimeOptions,
    execution::{RawInput, client_window, forward_from, watch_window, window_changed},
    failure::RUNTIME_FAILED,
    identity, read_assignments, users,
};
use crate::{
    status_code,
    store::{Store, read_json},
};

/// How long a client waits for the next output, in milliseconds, before it
/// looks for a new window size or the detach keys.
const TICK: i32 = 20;

/// What `exec` runs beyond the container's own process settings.
#[derive(Clone, Debug, Default)]
pub(crate) struct ExecSpec {
    pub args: Vec<String>,
    pub tty: bool,
    pub user: Option<String>,
    /// `KEY=value` settings that override the container's. Only `KEY` takes
    /// the container's away.
    pub env: Vec<String>,
    /// None or empty for the container's own.
    pub workdir: Option<String>,
    /// Every capability, and programs may gain privileges.
    pub privileged: bool,
}

/// What happened to an exec, with its arguments or its exit code.
pub(crate) enum ExecEvent<'a> {
    Create(&'a [String]),
    Start(&'a [String]),
    Die(i32),
}

/// The files of a command that the runtime runs in a container. They must
/// outlive the command's start.
pub(crate) struct ExecFiles {
    /// What to run.
    process: tempfile::NamedTempFile,
    /// The runtime's messages, apart from what the command writes.
    log: PathBuf,
}

/// Has the runtime write its messages to `log`. For before its subcommand.
fn log_to(command: &mut Command, log: &Path) {
    command.arg("--log").arg(log).args(["--log-format", "json"]);
}

impl ExecFiles {
    /// Why the command did not start, if it didn't. `code` is the runtime's
    /// exit status.
    pub(crate) fn failure(&self, code: i32) -> Option<Failure> {
        start_failure(code, self.process.path(), &self.log)
    }
}

impl Drop for ExecFiles {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.log);
    }
}

fn start_failure(code: i32, process: &Path, log: &Path) -> Option<Failure> {
    // The command can return the same status. Then the log is empty.
    if code != RUNTIME_FAILED {
        return None;
    }
    let log = fs::read_to_string(log).ok()?;
    let process: Value = read_json(process).unwrap_or_default();
    Failure::of_exec(
        &log,
        process["args"][0].as_str().unwrap_or_default(),
        process["cwd"].as_str().unwrap_or_default(),
    )
}

/// How the terminal of an interactive exec was left.
pub(crate) enum Session {
    Exited(i32),
    /// By the detach keys. The command still runs.
    Detached,
}

/// The variables of `--env-file` and then `-e`, for [`ExecSpec::env`]. A name
/// alone stands for the caller's variable. If that isn't set, `-e` takes the
/// container's away, and a file leaves it.
pub(crate) fn variables(files: &[PathBuf], options: &[String]) -> Result<Vec<String>> {
    let mut variables = Vec::new();
    let mut add = |variable: &str, from_file: bool| -> Result<()> {
        let (key, value) = variable
            .split_once('=')
            .map_or((variable, None), |(key, value)| (key, Some(value)));
        ensure!(
            !key.is_empty()
                && !variable.contains('\0')
                && !(from_file && key.contains(char::is_whitespace)),
            "invalid environment variable: {variable}"
        );
        if value.is_some() {
            variables.push(variable.to_owned());
            return Ok(());
        }
        match std::env::var(key) {
            Ok(value) => variables.push(format!("{key}={value}")),
            Err(std::env::VarError::NotPresent) if from_file => {}
            Err(std::env::VarError::NotPresent) => variables.push(key.to_owned()),
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("environment variable {key} is not UTF-8")
            }
        }
        Ok(())
    };
    read_assignments(files, |line| add(line, true))?;
    for option in options {
        add(option, false)?;
    }
    Ok(variables)
}

/// Gives `process` what `--privileged` gives a container's own process.
/// `config` is the container's.
fn make_privileged(process: &mut Value, config: &Value) -> Result<()> {
    // As for a privileged container: with these capabilities, a command could
    // reach the other containers of a user namespace that they share.
    let shared = config["linux"]["namespaces"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|namespace| namespace["type"] == "user" && namespace["path"].is_string());
    ensure!(
        !shared,
        "exec --privileged does not work in a container on a user-defined network: \
         Bocker runs the members of such a network in a shared user namespace"
    );
    let mut spec = json!({"process": process.take(), "linux": {}});
    RuntimeOptions {
        privileged: true,
        ..RuntimeOptions::default()
    }
    .apply(&mut spec)?;
    *process = spec["process"].take();
    Ok(())
}

impl Store {
    /// Runs a command in a running container, connected to this client's
    /// input and output, and returns its exit status.
    pub fn exec(&self, name: &str, spec: &ExecSpec, interactive: bool) -> Result<i32> {
        let (mut command, files) = self.exec_command(name, spec)?;
        if !interactive {
            command.stdin(Stdio::null());
        }
        let key = self.resolve_container(name)?.key;
        let id = self.exec_started(&key, spec)?;
        let code = status_code(command.status()?);
        let failure = files.failure(code);
        let code = failure.as_ref().map_or(code, |failure| failure.code);
        self.exec_event(&key, &id, ExecEvent::Die(code));
        failure.map_or(Ok(code), |failure| Err(failure.into()))
    }

    fn exec_started(&self, key: &str, spec: &ExecSpec) -> Result<String> {
        let id = identity::new_id()?;
        self.exec_event(key, &id, ExecEvent::Create(&spec.args));
        self.exec_event(key, &id, ExecEvent::Start(&spec.args));
        Ok(id)
    }

    /// Records Docker's event for an exec of the container `key`. The
    /// actions for its creation and start name the command.
    pub(crate) fn exec_event(&self, key: &str, id: &str, event: ExecEvent) {
        // As in Docker, the program and its arguments, even if there are none.
        let command = |args: &[String]| format!("{} {}", args[0], args[1..].join(" "));
        let mut extra = vec![("execID", id.to_owned())];
        let action = match event {
            ExecEvent::Create(args) => format!("exec_create: {}", command(args)),
            ExecEvent::Start(args) => format!("exec_start: {}", command(args)),
            ExecEvent::Die(code) => {
                extra.push(("exitCode", code.to_string()));
                "exec_die".into()
            }
        };
        self.container_event_for(key, &action, &extra);
    }

    /// The file that tells the runtime what to run in the container `key`.
    fn exec_process(&self, key: &str, spec: &ExecSpec) -> Result<tempfile::NamedTempFile> {
        let bundle = self.bundle(key)?;
        ensure!(
            self.state(key)?["status"] == "running",
            "container {key} is not running"
        );
        let config: Value = read_json(&bundle.join("config.json"))?;
        let mut process = config["process"].clone();
        process["args"] = json!(spec.args);
        process["terminal"] = json!(spec.tty);
        if let Some(text) = &spec.user {
            let resolved = users::resolve(&bundle.join("rootfs"), text, &[])?;
            let mapped = crate::networks::wiring::mapping_spec(&bundle, &config)?;
            users::ensure_mapped(&mapped, &resolved, text)?;
            let groups = &mapped["linux"]["gidMappings"];
            process["user"] = resolved.without_callers_groups(groups).process();
        }
        if let Some(dir) = spec.workdir.as_deref().filter(|dir| !dir.is_empty()) {
            if !dir.starts_with('/') {
                let message = format!("the working directory {dir:?} must be an absolute path");
                bail!(Failure::new(128, message));
            }
            process["cwd"] = json!(dir);
        }
        if spec.privileged {
            make_privileged(&mut process, &config)?;
        }
        if !spec.env.is_empty() {
            let mut env: Vec<String> = process["env"]
                .as_array()
                .map(|vars| {
                    vars.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            for var in &spec.env {
                let (key, value) = var
                    .split_once('=')
                    .map_or((&**var, None), |(k, v)| (k, Some(v)));
                env.retain(|old| old.split('=').next() != Some(key));
                if value.is_some() {
                    env.push(var.clone());
                }
            }
            process["env"] = json!(env);
        }
        let mut file = tempfile::Builder::new()
            .prefix("exec-")
            .tempfile_in(bundle)?;
        serde_json::to_writer(file.as_file_mut(), &process)?;
        Ok(file)
    }

    /// The runtime command that runs a process in a running container, and
    /// the files of the command.
    pub(crate) fn exec_command(&self, name: &str, spec: &ExecSpec) -> Result<(Command, ExecFiles)> {
        let key = self.resolve_container(name)?.key;
        let process = self.exec_process(&key, spec)?;
        let mut command = self.runtime()?;
        let log = process.path().with_extension("log");
        log_to(&mut command, &log);
        command
            .args(["exec", "--process"])
            .arg(process.path())
            .arg(key);
        Ok((command, ExecFiles { process, log }))
    }

    /// Runs a process in a running container and leaves it there, without
    /// input. Nobody sees its output.
    pub(crate) fn exec_detached(&self, name: &str, spec: &ExecSpec) -> Result<()> {
        self.exec_kept(name, spec).map(|_| ())
    }

    /// Runs a command with a terminal, connected to this client's, until the
    /// command ends or the client types its detach keys.
    pub(crate) fn exec_session(
        &self,
        name: &str,
        spec: &ExecSpec,
        detach_keys: Vec<u8>,
    ) -> Result<Session> {
        // Before the command starts, so that what the user types at once goes
        // to the command as typed.
        let _raw = RawInput::enter()?;
        let (keeper, terminal) = self.exec_kept(name, spec)?;
        let terminal = terminal.context("the command has no terminal")?;
        connect(keeper, File::from(terminal), detach_keys)
    }

    /// Starts a command under a keeper. Returns the keeper's socket and the
    /// command's terminal, if it asked for one.
    fn exec_kept(&self, name: &str, spec: &ExecSpec) -> Result<(UnixStream, Option<OwnedFd>)> {
        let key = self.resolve_container(name)?.key;
        let process = self.exec_process(&key, spec)?;
        let id = self.exec_started(&key, spec)?;
        let (mut socket, theirs) = UnixStream::pair()?;
        let mut keeper = Command::new(std::env::current_exe()?);
        keeper.arg("internal-exec");
        if spec.tty {
            keeper.arg("--terminal");
        }
        keeper
            .args([&key, &id])
            .arg(process.path())
            .env("BOCKER_HOME", &self.root)
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // The end of the client's terminal must not reach the keeper.
        unsafe {
            keeper.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        keeper.spawn().context("start the keeper of the command")?;
        // The command holds the keeper's end of the socket until it is dropped.
        drop(keeper);
        match receive(&socket)? {
            Some((b'S', terminal)) => Ok((socket, terminal)),
            Some((b'E', _)) => {
                let mut error = String::new();
                socket.read_to_string(&mut error)?;
                let (code, reason) = error.split_once(' ').unwrap_or(("", &error));
                let failure = Failure::new(code.parse().unwrap_or(1), reason);
                bail!(failure.context(&format!("exec in {name}")))
            }
            _ => bail!("exec in {name}: the keeper of the command ended"),
        }
    }

    /// The keeper, which `exec_kept` starts.
    pub(crate) fn keep_exec(
        &self,
        key: &str,
        id: &str,
        process: &Path,
        terminal: bool,
    ) -> Result<()> {
        // A copy above the standard descriptors, closed in the runtime.
        let mut client = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        let (pid, terminal) = match self.start_kept(key, process, terminal) {
            Ok(started) => started,
            Err(error) => {
                let code = error
                    .downcast_ref()
                    .map_or(1, |failure: &Failure| failure.code);
                let _ = client.write_all(format!("E{code} {error:#}").as_bytes());
                return Ok(());
            }
        };
        // Either can fail because the client is gone, which is fine.
        let _ = send(&client, b'S', terminal.as_ref().map(AsRawFd::as_raw_fd));
        if let Some(terminal) = terminal {
            let mut gone = client.try_clone()?;
            thread::spawn(move || {
                let _ = io::copy(&mut gone, &mut io::sink());
                // Without a reader, a full terminal would stop the command.
                let mut terminal = File::from(terminal);
                let mut buffer = [0; 4096];
                while terminal.read(&mut buffer).is_ok_and(|count| count > 0) {}
            });
        }
        let code = wait(pid)?;
        self.exec_event(key, id, ExecEvent::Die(code));
        let _ = client.write_all(format!("X{code}").as_bytes());
        Ok(())
    }

    /// Starts the command of a process file, and returns its process ID and
    /// its terminal.
    fn start_kept(
        &self,
        key: &str,
        process: &Path,
        terminal: bool,
    ) -> Result<(i32, Option<OwnedFd>)> {
        // The runtime ends once the command runs. This process then becomes
        // the command's parent, and gets its exit status.
        if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
            return Err(io::Error::last_os_error()).context("become a subreaper");
        }
        // Not in the store, whose path can be too long for a socket.
        let folder = tempfile::tempdir()?;
        let pid_file = folder.path().join("pid");
        let console = folder.path().join("console");
        let log = folder.path().join("log");
        let mut command = self.runtime()?;
        log_to(&mut command, &log);
        command
            .args(["exec", "--process"])
            .arg(process)
            .args(["--detach", "--pid-file"])
            .arg(&pid_file);
        let listener = if terminal {
            command.arg("--console-socket").arg(&console);
            Some(UnixListener::bind(&console)?)
        } else {
            None
        };
        let status = command
            .arg(key)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("start the runtime")?;
        if !status.success() {
            let code = status_code(status);
            let Some(failure) = start_failure(code, process, &log) else {
                bail!("the runtime can't start the command, and ended with status {code}");
            };
            return Err(failure.into());
        }
        let pid = fs::read_to_string(&pid_file)
            .context("read the command's process ID")?
            .trim()
            .parse()
            .context("invalid process ID")?;
        let terminal = listener
            .map(|listener| -> Result<OwnedFd> {
                let (stream, _) = listener.accept()?;
                let (_, terminal) = receive(&stream)?.context("the runtime sent no terminal")?;
                terminal.context("the runtime sent no terminal")
            })
            .transpose()?;
        Ok((pid, terminal))
    }
}

/// Waits for the end of a child, and returns its exit code.
fn wait(pid: i32) -> Result<i32> {
    let mut status = 0;
    loop {
        if unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
            return Ok(status_code(
                std::os::unix::process::ExitStatusExt::from_raw(status),
            ));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error).context("wait for the command");
        }
    }
}

/// Connects this client to the terminal of a command.
fn connect(mut keeper: UnixStream, mut terminal: File, keys: Vec<u8>) -> Result<Session> {
    watch_window()?;
    resize(&terminal);
    let (sender, receiver) = mpsc::channel();
    let input = terminal.try_clone()?;
    thread::spawn(move || {
        let _ = sender.send(forward_from(io::stdin().lock(), input, &keys));
    });
    let mut stdout = io::stdout().lock();
    let mut buffer = [0; 8192];
    let mut open = true;
    loop {
        if window_changed() {
            resize(&terminal);
        }
        let output = if open { terminal.as_raw_fd() } else { -1 };
        let [output, ended] = ready([output, keeper.as_raw_fd()], TICK)?;
        if output {
            match terminal.read(&mut buffer) {
                // EIO, once no process of the command has the terminal.
                Ok(0) | Err(_) => open = false,
                Ok(count) => {
                    stdout.write_all(&buffer[..count])?;
                    stdout.flush()?;
                }
            }
            // First show all output, and only then the end.
            continue;
        }
        if let Ok(Ok(true)) = receiver.try_recv() {
            return Ok(Session::Detached);
        }
        if ended {
            let mut end = String::new();
            keeper.read_to_string(&mut end)?;
            let code = end
                .strip_prefix('X')
                .and_then(|code| code.parse().ok())
                .context("the exit status of the command is unknown")?;
            return Ok(Session::Exited(code));
        }
    }
}

fn resize(terminal: &File) {
    if let Some(size) = client_window() {
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) };
    }
}

/// Which of the descriptors have something to read, or have ended. Waits up
/// to `timeout` milliseconds for the first.
fn ready(fds: [RawFd; 2], timeout: i32) -> Result<[bool; 2]> {
    let mut polled = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    if unsafe { libc::poll(polled.as_mut_ptr(), 2, timeout) } < 0 {
        let error = io::Error::last_os_error();
        // A new window size interrupts it.
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error.into());
        }
        return Ok([false; 2]);
    }
    Ok(polled.map(|fd| fd.revents != 0))
}

/// Room for one descriptor in a message, aligned as the kernel wants it.
type Control = [u64; 4];

fn message(data: &mut libc::iovec, control: &mut Control) -> libc::msghdr {
    // Zero is a valid value for each field.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = data;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as _;
    message
}

/// Sends one byte, and with it a descriptor.
fn send(socket: &UnixStream, mut byte: u8, fd: Option<RawFd>) -> io::Result<()> {
    let mut data = libc::iovec {
        iov_base: (&raw mut byte).cast(),
        iov_len: 1,
    };
    let mut control: Control = [0; 4];
    let mut message = message(&mut data, &mut control);
    match fd {
        // The header and the descriptor fit in `control`.
        Some(fd) => unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
            libc::CMSG_DATA(header).cast::<RawFd>().write_unaligned(fd);
        },
        None => message.msg_controllen = 0,
    }
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &message, libc::MSG_NOSIGNAL) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Receives one byte, and the descriptor that came with it. None at the end.
fn receive(socket: &UnixStream) -> io::Result<Option<(u8, Option<OwnedFd>)>> {
    let mut byte = 0u8;
    let mut data = libc::iovec {
        iov_base: (&raw mut byte).cast(),
        iov_len: 1,
    };
    let mut control: Control = [0; 4];
    let mut message = message(&mut data, &mut control);
    let count = loop {
        let count =
            unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) };
        if count >= 0 {
            break count;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    if count == 0 {
        return Ok(None);
    }
    // The kernel wrote the headers, and gives each descriptor to this process.
    let fd = unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (!header.is_null()
            && (*header).cmsg_level == libc::SOL_SOCKET
            && (*header).cmsg_type == libc::SCM_RIGHTS)
            .then(|| OwnedFd::from_raw_fd(libc::CMSG_DATA(header).cast::<RawFd>().read_unaligned()))
    };
    Ok(Some((byte, fd)))
}

/// Whether a client can connect its own terminal to a command. If not, says so
/// as Docker does. The caller then ends with status 1.
pub(crate) fn has_terminal_input() -> bool {
    // A client in front of the Bocker VM sends no terminal when its output
    // goes to a file or a pipe, which is fine.
    let available = io::stdin().is_terminal()
        || std::env::var_os(crate::bridge::client::TERMINAL_INPUT).is_some();
    if !available {
        eprintln!(
            "bocker: cannot attach stdin to a TTY-enabled container because stdin is not a terminal"
        );
    }
    available
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privileged_is_refused_in_a_shared_user_namespace() {
        let own = json!({"linux": {"namespaces": [{"type": "user"}, {"type": "network"}]}});
        let shared = json!({"linux": {"namespaces": [
            {"type": "user", "path": "/proc/7/ns/user"},
            {"type": "network", "path": "/run/net"},
        ]}});
        let mut process = json!({"args": ["id"], "noNewPrivileges": true});
        let error = make_privileged(&mut process, &shared).unwrap_err();
        assert!(error.to_string().contains("user-defined network"));
        assert_eq!(process["noNewPrivileges"], true);
        make_privileged(&mut process, &own).unwrap();
        assert_eq!(process["args"], json!(["id"]));
        assert_eq!(process["noNewPrivileges"], false);
    }
}

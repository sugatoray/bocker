use std::{
    fs,
    io::{self, ErrorKind, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde_json::Value;

use super::{
    Container,
    failure::{Failure, RUNTIME_FAILED},
    log_driver::Limits,
};
use crate::{
    containers::ports::Relay,
    status_code,
    store::{Store, read_json},
};

pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(50);
const START_TIMEOUT: Duration = Duration::from_secs(15);
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a start waits for the monitor to remove the container.
const REMOVAL_TIMEOUT: Duration = Duration::from_secs(5);
// Interactive echo travels through the output file, so poll it often.
const ATTACH_INTERVAL: Duration = Duration::from_millis(10);
pub const DEFAULT_DETACH_KEYS: &str = "ctrl-p,ctrl-q";
const REMOVE_ON_EXIT: &str = "remove-on-exit";
// With this marker in a bundle, each execution's input ends when its first
// client closes it (Docker's StdinOnce).
const STDIN_ONCE: &str = "stdin-once";
// Written in an execution when its StdinOnce client closed the input.
const STDIN_CLOSED: &str = "stdin-closed";
// The monitor holds the write end of a StdinOnce input on this descriptor.
const KEEPER_FD: i32 = 3;
const KEEPER_ENV: &str = "BOCKER_STDIN_KEEPER";
// Written in an execution by the monitor: why the workload didn't start.
const FAILURE: &str = "failure";
// Locked in an execution while a signal is sent and its event is written.
const SIGNAL_LOCK: &str = "signal.lock";
// Locked in an execution while a stop waits for its end.
const STOP_LOCK: &str = "stop.lock";

/// Takes a shared lock in a container's current execution, if there is one.
fn share_lock(bundle: &Path, name: &str) -> Result<Option<(PathBuf, fs::File)>> {
    let Some(execution) = current(bundle)? else {
        return Ok(None);
    };
    let path = execution.join(name);
    let opened = fs::OpenOptions::new().create(true).append(true).open(&path);
    let file = match opened {
        Ok(file) => file,
        // A container with `--rm` can be gone already.
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    FileExt::lock_shared(&file)?;
    Ok(Some((path, file)))
}

/// Keeps the end of a run from being recorded before its signal is.
pub(super) fn signalling(bundle: &Path) -> Result<Option<fs::File>> {
    Ok(share_lock(bundle, SIGNAL_LOCK)?.map(|(_, file)| file))
}

/// A stop that waits for the end of a run. Whatever records the end also
/// writes the `stop` event, just before `die`.
pub(super) struct Stopping(Option<(PathBuf, fs::File)>);

impl Stopping {
    pub(super) fn begin(bundle: &Path) -> Result<Self> {
        Ok(Self(share_lock(bundle, STOP_LOCK)?))
    }

    /// Whether the event is still to be written, because nothing recorded the
    /// end.
    pub(super) fn take(&mut self) -> bool {
        self.0
            .take()
            .is_some_and(|(path, _lock)| fs::remove_file(path).is_ok())
    }
}

impl Drop for Stopping {
    fn drop(&mut self) {
        self.take();
    }
}

/// Waits for the signals on their way, and returns whether a stop waits for
/// the end. The lock of a stop that was interrupted is free.
fn take_stop(execution: &Path) -> bool {
    if let Ok(lock) = fs::File::open(execution.join(SIGNAL_LOCK)) {
        let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT;
        while FileExt::try_lock_exclusive(&lock).is_err() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
    }
    let path = execution.join(STOP_LOCK);
    fs::File::open(&path).is_ok_and(|lock| {
        FileExt::try_lock_exclusive(&lock).is_err() && fs::remove_file(&path).is_ok()
    })
}

fn read_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn write_atomic(path: &Path, data: &str) -> Result<()> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("missing execution directory")?)?;
    temporary.write_all(data.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

fn execution_path(bundle: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        id.strip_prefix("run-").is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        }),
        "invalid container execution ID"
    );
    Ok(bundle.join("executions").join(id))
}

/// The folder of the container's current execution, if it was ever started.
pub(super) fn current(bundle: &Path) -> Result<Option<PathBuf>> {
    read_text(&bundle.join("current-execution"))?
        .map(|id| execution_path(bundle, id.trim()))
        .transpose()
}

fn new_execution(bundle: &Path) -> Result<PathBuf> {
    let executions = bundle.join("executions");
    fs::create_dir_all(&executions)?;
    let path = tempfile::Builder::new()
        .prefix("run-")
        .tempdir_in(executions)?
        .keep();
    write_atomic(&path.join("started-at"), &crate::image::config::timestamp())?;
    write_atomic(
        &bundle.join("current-execution"),
        path.file_name()
            .and_then(|name| name.to_str())
            .context("missing execution ID")?,
    )?;
    Ok(path)
}

/// Reads an execution's exit code. The monitor records it just after the
/// workload exits, so allow a short wait.
fn exit_code(execution: &Path) -> Result<i32> {
    let began = Instant::now();
    loop {
        if let Some(code) = read_text(&execution.join("exit-code"))? {
            return code.trim().parse().context("invalid container exit code");
        }
        ensure!(
            began.elapsed() < OUTPUT_DRAIN_TIMEOUT * 2,
            "exit status is unavailable for the container"
        );
        thread::sleep(POLL_INTERVAL);
    }
}

/// When the current execution started and, once it has exited, its exit
/// code and the time the code was recorded.
pub(super) struct RunTimes {
    pub started: Option<SystemTime>,
    pub exited: Option<(i32, SystemTime)>,
}

/// With `exited`, the workload is known to have stopped, so wait briefly
/// for the monitor to record its exit code.
pub(super) fn run_times(bundle: &Path, exited: bool) -> Result<RunTimes> {
    let Some(id) = read_text(&bundle.join("current-execution"))? else {
        return Ok(RunTimes {
            started: None,
            exited: None,
        });
    };
    let execution = execution_path(bundle, id.trim())?;
    // Executions from earlier releases have no start file; their directory
    // was created at launch.
    let started = match read_text(&execution.join("started-at"))? {
        Some(text) => chrono::DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(SystemTime::from),
        None => fs::metadata(&execution).and_then(|m| m.modified()).ok(),
    };
    let exit_file = execution.join("exit-code");
    // Executions without a start file predate this record and may never
    // get an exit code, so only wait for newer ones.
    if exited && execution.join("started-at").exists() {
        let _ = exit_code(&execution);
    }
    let exited = match read_text(&exit_file)? {
        Some(code) => code
            .trim()
            .parse()
            .ok()
            .zip(fs::metadata(&exit_file).and_then(|m| m.modified()).ok()),
        None => None,
    };
    Ok(RunTimes { started, exited })
}

/// What a start must do once the workload has a process ID.
pub(super) struct Startup {
    /// Publishes ports from the host into the container.
    pub relay: Option<Relay>,
    /// The container's ID, when it is attached to the network holder.
    pub network: Option<String>,
}

impl Startup {
    fn needs_pid(&self) -> bool {
        self.relay.is_some() || self.network.is_some()
    }
}

/// Why the runtime did not start the workload, if it says so.
fn start_failure(
    bundle: &Path,
    status: ExitStatus,
    sink: &streams::Sink,
) -> Result<Option<Failure>> {
    if status.code() != Some(RUNTIME_FAILED) {
        return Ok(None);
    }
    let config: Value = read_json(&bundle.join("config.json"))?;
    let program = config["process"]["args"][0].as_str().unwrap_or_default();
    Ok(Failure::of_run(&sink.errors(), program))
}

/// Writes nothing more to the files that the client gave this process, and
/// keeps none of them open.
fn release_output() -> Result<()> {
    use std::os::fd::AsRawFd;
    let null = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    for fd in [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        if unsafe { libc::dup2(null.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}

/// Whether another operation held the container's lock.
fn is_busy(error: &anyhow::Error) -> bool {
    error.to_string().ends_with(" is busy")
}

fn read_pid(execution: &Path) -> Result<Option<i32>> {
    Ok(read_text(&execution.join("init.pid"))?
        .and_then(|value| value.trim().parse().ok())
        .filter(|pid| *pid > 0))
}

impl Store {
    pub(super) fn launch(
        &self,
        name: &str,
        bundle: &Path,
        detach: bool,
        interactive: bool,
        startup: Startup,
        client: Option<&Client>,
    ) -> Result<Launched> {
        // Check the bundled runtime before creating a new execution record.
        let _ = self.runtime()?;
        // A foreground interactive terminal runs under the detached monitor so
        // the client can leave it running with its detach keys.
        let foreground_tty = !detach && interactive && terminal_enabled(bundle)?;
        let client = client.cloned().unwrap_or_default();
        let session = if foreground_tty {
            Some(Session {
                keys: terminal::keys(&client.detach_keys)?,
                // Follow from before the launch so no early output is missed.
                log: Follower::at_end(bundle)?,
                stdin: true,
                sig_proxy: client.sig_proxy,
                shown: client.shown,
            })
        } else {
            None
        };
        let network = startup.network.clone();
        let execution = match new_execution(bundle) {
            Ok(execution) => execution,
            Err(error) => {
                if let Some(network) = &network {
                    self.leave_networks(network);
                }
                return Err(error);
            }
        };
        let record = self.container_at(name).ok();
        if let Some(record) = &record {
            self.record_attached(record, &execution);
            self.container_event(record, "start", &[]);
        }
        let result = self.launch_execution(
            name,
            bundle,
            &execution,
            detach || foreground_tty,
            interactive,
            client.sig_proxy,
            client.shown,
            startup,
        );
        if result.is_err() {
            if let Some(network) = &network {
                self.leave_networks(network);
            }
            if let Some(record) = &record {
                self.record_detached(&record.id, &execution);
            }
            if !execution.join("exit-code").exists() {
                write_atomic(&execution.join("exit-code"), "125")
                    .context("record failed launch")?;
            }
        }
        let status = result?;
        let Some(session) = session else {
            return Ok(Launched::Exited(status));
        };
        let id = self.container_at(name)?.id;
        if self.attach_execution(&id, bundle, &execution, session)? {
            return Ok(Launched::Detached);
        }
        Ok(Launched::Exited(ExitStatus::from_raw(
            (exit_code(&execution)? & 0xff) << 8,
        )))
    }

    /// Records the end of a run. The exit status comes last, because others
    /// wait for it to do what comes after the end.
    fn record_end(&self, name: &str, execution: &Path, code: i32) -> Result<()> {
        let stopped = take_stop(execution);
        // The holder also notices by pidfd; this is the fast path.
        if let Ok(record) = self.container_at(name) {
            if !record.networks.is_empty() {
                self.leave_networks(&record.id);
            }
            self.record_detached(&record.id, execution);
            if stopped {
                self.container_event(&record, "stop", &[]);
            }
            self.container_event(&record, "die", &[("exitCode", code.to_string())]);
        }
        write_atomic(&execution.join("exit-code"), &code.to_string())
    }

    /// Waits until the end of a stopped container is recorded, unless nothing
    /// is left to record it.
    pub(super) fn await_recorded_end(&self, key: &str) {
        let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT * 2;
        while Instant::now() < deadline && matches!(self.current_run(key), Ok(Some((_, None)))) {
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Removes a container marked for removal whose workload has exited.
    pub(super) fn finish_removal(&self, key: &str) -> Result<()> {
        let Ok(bundle) = self.bundle(key) else {
            return Ok(());
        };
        if let Some(id) = read_text(&bundle.join(REMOVE_ON_EXIT))?
            && let Ok(Some((_, Some(_)))) = self.current_run(key)
        {
            let began = Instant::now();
            // The monitor may be removing it at this moment.
            while let Err(error) = self.remove_exited(id.trim()) {
                if !is_busy(&error) || began.elapsed() >= REMOVAL_TIMEOUT {
                    return Err(error);
                }
                thread::sleep(POLL_INTERVAL);
            }
        }
        Ok(())
    }

    /// Removes an exited container unless another process already did.
    pub(crate) fn remove_exited(&self, id: &str) -> Result<()> {
        match self.remove_container(id, false, true) {
            Err(_) if self.resolve_container(id).is_err() => Ok(()),
            result => result,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_execution(
        &self,
        name: &str,
        bundle: &Path,
        execution: &Path,
        detach: bool,
        interactive: bool,
        sig_proxy: bool,
        shown: Shown,
        startup: Startup,
    ) -> Result<ExitStatus> {
        if detach {
            write_atomic(&execution.join("detached"), "1")?;
            let (input, keeper) = detached_input(bundle, execution, interactive)?;
            let mut command = Command::new(std::env::current_exe()?);
            command
                .arg("internal-monitor")
                .arg(name)
                .arg(execution.file_name().context("missing execution ID")?)
                .env("BOCKER_HOME", &self.root)
                .stdin(input)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let keeper_fd = keeper.as_ref().map(std::os::fd::AsRawFd::as_raw_fd);
            if keeper_fd.is_some() {
                command.env(KEEPER_ENV, KEEPER_FD.to_string());
            } else {
                command.env_remove(KEEPER_ENV);
            }
            // Keep the monitor and runtime alive after the launching terminal
            // closes, and hand the monitor the input's keeper.
            unsafe {
                command.pre_exec(move || {
                    if libc::setsid() < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if let Some(fd) = keeper_fd {
                        let moved = if fd == KEEPER_FD {
                            libc::fcntl(fd, libc::F_SETFD, 0)
                        } else {
                            libc::dup2(fd, KEEPER_FD)
                        };
                        if moved < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
            return self.await_launch(name, execution, startup, command.spawn()?);
        }

        // The keeper starts the runtime, and outlives this client if need be.
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("internal-keeper")
            .arg(name)
            .arg(execution.file_name().context("missing execution ID")?)
            .arg(std::process::id().to_string())
            .env("BOCKER_HOME", &self.root);
        if !interactive {
            command.stdin(Stdio::null());
        }
        // Signals reach the workload only through the proxy, also those that
        // the terminal sends to the whole process group.
        command.process_group(0);
        if sig_proxy {
            proxy::install()?;
        }
        let tty = terminal_enabled(bundle)?;
        if tty {
            terminal::watch_window()?;
        }
        let limits = log_limits(bundle)?;
        let sink = if limits.keep {
            streams::Sink::open(bundle, limits)?
        } else {
            streams::Sink::discard()
        };
        let mut runtime = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let finished = foreground::show(&mut runtime, &sink, shown)?;
        if startup.needs_pid() {
            self.await_attached_start(name, execution, startup, &mut runtime)?;
        }
        let status = self.wait_foreground(name, execution, runtime, finished, tty)?;
        let failure = start_failure(bundle, status, &sink)?;
        // Without a PID, the runtime failed before it started the workload.
        if !status.success()
            && !failure.as_ref().is_some_and(Failure::is_of_program)
            && read_pid(execution)?.is_none()
            && let Some(note) = super::cgroups::start_note()
        {
            eprintln!("bocker: {note}");
        }
        let code = failure.as_ref().map_or(status_code(status), |f| f.code);
        self.record_end(name, execution, code)?;
        match failure {
            Some(failure) => Err(failure.context("container startup failed").into()),
            None => Ok(status),
        }
    }

    fn execution_command(&self, name: &str, bundle: &Path, execution: &Path) -> Result<Command> {
        let mut command = self.runtime()?;
        command
            .args(["run", "--keep", "--no-new-keyring", "--bundle"])
            .arg(bundle)
            .arg("--pid-file")
            .arg(execution.join("init.pid"))
            .arg(name);
        Ok(command)
    }

    /// Runs the runtime of a foreground execution, with the files of the
    /// client, and returns its exit status. The client does the rest, unless
    /// it is gone by then: this process then records the end, and removes the
    /// container if it is marked for that.
    pub fn keep(&self, name: &str, id: &str, client: u32) -> Result<i32> {
        let bundle = self.bundle(name)?;
        let execution = execution_path(&bundle, id)?;
        let mut runtime = self.execution_command(name, &bundle, &execution)?.spawn()?;
        release_output()?;
        let code = status_code(runtime.wait()?);
        super::namespaces::end_processes(&bundle);
        if std::os::unix::process::parent_id() == client {
            return Ok(code);
        }
        self.record_end(name, &execution, code)?;
        self.finish_removal(name)?;
        Ok(code)
    }

    /// Runs a detached execution, and stores its output.
    pub fn monitor(&self, name: &str, id: &str) -> Result<i32> {
        use std::os::fd::FromRawFd;
        if std::env::var_os(KEEPER_ENV).is_some() {
            // Keep the runtime from inheriting the keeper, and let it go when
            // the client closes the input.
            unsafe { libc::fcntl(KEEPER_FD, libc::F_SETFD, libc::FD_CLOEXEC) };
            let keeper = unsafe { fs::File::from_raw_fd(KEEPER_FD) };
            let closed = execution_path(&self.bundle(name)?, id)?.join(STDIN_CLOSED);
            thread::spawn(move || {
                while !closed.exists() {
                    thread::sleep(POLL_INTERVAL);
                }
                drop(keeper);
            });
        }
        let bundle = self.bundle(name)?;
        let sink = streams::Sink::open(&bundle, log_limits(&bundle)?)?;
        let result = self.monitor_runtime(name, id, &sink);
        if let Err(error) = &result {
            let _ = sink.write(streams::STDERR, format!("bocker: {error:#}\n").as_bytes());
        }
        result
    }

    fn monitor_runtime(&self, name: &str, id: &str, sink: &streams::Sink) -> Result<i32> {
        let bundle = self.bundle(name)?;
        let execution = execution_path(&bundle, id)?;
        ensure!(execution.is_dir(), "missing container execution record");
        let began = Instant::now();
        let mut runtime = self
            .execution_command(name, &bundle, &execution)?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (done, finished) = std::sync::mpsc::channel();
        let pipes: [(u8, Box<dyn io::Read + Send>); 2] = [
            (
                streams::STDOUT,
                Box::new(runtime.stdout.take().context("missing stdout")?),
            ),
            (
                streams::STDERR,
                Box::new(runtime.stderr.take().context("missing stderr")?),
            ),
        ];
        for (stream, pipe) in pipes {
            let (sink, done) = (sink.clone(), done.clone());
            thread::spawn(move || {
                let _ = sink.pump(stream, pipe);
                let _ = done.send(());
            });
        }
        drop(done);
        let (stop_health, health_stopped) = std::sync::mpsc::channel();
        let health = {
            let (store, name, bundle) = (self.clone(), name.to_owned(), bundle.clone());
            thread::spawn(move || {
                if let Err(error) = store.watch_health(&name, &bundle, &health_stopped) {
                    eprintln!("bocker: health check: {error:#}");
                }
            })
        };
        let status = runtime.wait();
        super::namespaces::end_processes(&bundle);
        drop(stop_health);
        let _ = health.join();
        let status = status?;
        // Record output before the exit code so readers that stop at exit see
        // all of it. A background process can keep a pipe open, so bound the
        // wait instead of blocking the exit status on it.
        let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT;
        for _ in 0..2 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if finished.recv_timeout(remaining).is_err() {
                break;
            }
        }
        let failure = start_failure(&bundle, status, sink)?;
        let _ = sink.finish();
        let code = failure.as_ref().map_or(status_code(status), |f| f.code);
        if let Some(failure) = failure {
            // For the client that waits for the launch.
            write_atomic(&execution.join(FAILURE), &failure.to_string())?;
        }
        self.record_end(name, &execution, code)?;
        if let Some(id) = read_text(&bundle.join(REMOVE_ON_EXIT))? {
            match self.remove_exited(id.trim()) {
                // The start that still holds the lock removes the container.
                Err(error) if is_busy(&error) => {}
                result => result?,
            }
        } else if bundle.is_dir() {
            self.restart_after_exit(name, &bundle, id, code, began.elapsed())?;
        }
        Ok(code)
    }

    pub fn wait_exit(&self, name: &str) -> Result<i32> {
        let record = self.resolve_container(name)?;
        let name = record.key.as_str();
        let bundle = self.bundle(name)?;
        let mut execution = None;
        let mut stopped_at = None;
        loop {
            // A `--rm` container may be gone before its exit code is seen.
            if let Some(code) = self.removed_exit(&record.id) {
                return Ok(code);
            }
            ensure!(bundle.is_dir(), "container {name} does not exist");
            if execution.is_none()
                && let Some(id) = read_text(&bundle.join("current-execution"))?
            {
                execution = Some(execution_path(&bundle, &id)?);
            }
            if let Some(path) = &execution
                && let Some(code) = read_text(&path.join("exit-code"))?
            {
                return code.parse().context("invalid container exit code");
            }

            if self.state(name)?["status"] == "stopped" {
                let since = stopped_at.get_or_insert_with(Instant::now);
                ensure!(
                    execution.is_some() && since.elapsed() < Duration::from_secs(3),
                    "exit status is unavailable for container {name}"
                );
            } else {
                stopped_at = None;
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn await_launch(
        &self,
        name: &str,
        execution: &Path,
        startup: Startup,
        mut monitor: Child,
    ) -> Result<ExitStatus> {
        let began = Instant::now();
        loop {
            let pid = read_pid(execution)?;
            let state = self.state(name).ok();
            let state = state.as_ref().and_then(|value| value["status"].as_str());
            if let Some(pid) = pid
                && state == Some("running")
            {
                self.on_started(name, startup, pid, &mut monitor)?;
                return Ok(ExitStatus::from_raw(0));
            }
            // The workload is already done, but its monitor waits for this
            // launch to end before it restarts the container.
            if pid.is_some()
                && state == Some("stopped")
                && execution.join("exit-code").exists()
                && self.has_restart_policy(name)?
            {
                if let Some(network) = &startup.network {
                    self.leave_networks(network);
                }
                return Ok(ExitStatus::from_raw(0));
            }
            if let Some(status) = monitor.try_wait()? {
                // The runtime can publish its PID and exit while the state
                // command is running. Only the post-reap snapshot is final.
                let pid = read_pid(execution)?;
                if pid.is_some() && self.state(name)?["status"] == "stopped" {
                    // A short-lived command may finish before the first poll.
                    if let Some(network) = &startup.network {
                        self.leave_networks(network);
                    }
                    return Ok(ExitStatus::from_raw(0));
                }
                if !status.success() || pid.is_none() {
                    let reason = read_text(&execution.join(FAILURE))?
                        .map(|reason| Failure::new(status_code(status), reason));
                    let note = match pid {
                        _ if reason.as_ref().is_some_and(Failure::is_of_program) => None,
                        None => super::cgroups::start_note(),
                        Some(_) => None,
                    }
                    .map_or_else(String::new, |note| format!("\n{note}"));
                    if let Some(reason) = reason {
                        let failure = Failure::new(reason.code, format!("{reason}{note}"));
                        return Err(failure.context("container startup failed").into());
                    }
                    bail!("container startup failed; see bocker logs {name}{note}");
                }
                return Ok(status);
            }
            if began.elapsed() >= START_TIMEOUT {
                let _ = self.stop_with_signal(name, "TERM", Some(Duration::from_secs(1)));
                let _ = monitor.kill();
                let _ = monitor.wait();
                bail!("container {name} did not start");
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// Publishes ports and reports the workload to the network holder once
    /// the foreground workload has a PID. Returns early if the runtime exits
    /// first; the caller then collects its status.
    fn await_attached_start(
        &self,
        name: &str,
        execution: &Path,
        startup: Startup,
        runtime: &mut Child,
    ) -> Result<()> {
        let began = Instant::now();
        loop {
            if let Some(pid) = read_pid(execution)? {
                return self.on_started(name, startup, pid, runtime);
            }
            if runtime.try_wait()?.is_some() {
                return Ok(());
            }
            if began.elapsed() >= START_TIMEOUT {
                // The keeper and the runtime have a process group of their own.
                unsafe { libc::kill(-(runtime.id() as i32), libc::SIGKILL) };
                let _ = runtime.wait();
                bail!("container did not start publishing ports");
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn on_started(
        &self,
        name: &str,
        startup: Startup,
        pid: i32,
        process: &mut Child,
    ) -> Result<()> {
        let result = (|| {
            if let Some(container) = &startup.network
                && let Err(error) = self.network_started(container, pid)
            {
                // A workload that already finished has nothing to report.
                if self
                    .state(name)
                    .is_ok_and(|state| state["status"] == "stopped")
                {
                    self.leave_networks(container);
                } else {
                    return Err(error);
                }
            }
            if let Some(relay) = startup.relay {
                relay.activate(pid)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = self.stop_with_signal(name, "TERM", Some(Duration::from_secs(1)));
            let _ = process.wait();
            return Err(error);
        }
        Ok(())
    }
}

/// Makes the file of a container's output.
pub(super) fn create_output(bundle: &Path) -> Result<()> {
    streams::create(bundle)?;
    Ok(())
}

mod foreground;
mod streams;
mod terminal;

pub(crate) use streams::{Follower, Piece, STDERR};
pub(super) use terminal::{RawInput, client_window, watch_window, window_changed};
pub(crate) use terminal::{forward_from, keys as detach_keys};

/// How much of a container's output to keep.
fn log_limits(bundle: &Path) -> Result<Limits> {
    let record: Container = read_json(&bundle.join("container.json"))?;
    Ok(record.log_config().limits())
}

fn terminal_enabled(bundle: &Path) -> Result<bool> {
    let config: serde_json::Value = crate::store::read_json(&bundle.join("config.json"))?;
    Ok(config["process"]["terminal"] == true)
}

#[derive(clap::Args)]
pub struct Attach {
    #[command(flatten)]
    pub options: AttachOptions,
    pub container: String,
}

#[derive(clap::Args)]
pub struct AttachOptions {
    /// Comma-separated keys for disconnecting from a terminal
    #[arg(long, default_value = DEFAULT_DETACH_KEYS)]
    detach_keys: String,
    /// Only connect to the output stream
    #[arg(long)]
    no_stdin: bool,
    /// Forward common signals to the workload
    #[arg(long, default_value_t = true, action=clap::ArgAction::Set)]
    sig_proxy: bool,
}

/// The workload's input, and for StdinOnce the write end the monitor keeps
/// until the first client closes the input.
fn detached_input(
    bundle: &Path,
    execution: &Path,
    interactive: bool,
) -> Result<(Stdio, Option<fs::File>)> {
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt, unix::fs::OpenOptionsExt};
    if !interactive {
        return Ok((Stdio::null(), None));
    }
    let path = execution.join("stdin");
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if !bundle.join(STDIN_ONCE).exists() {
        // Each execution gets its own private FIFO. Keeping both ends open
        // preserves interactive stdin between successive attach clients.
        let both = fs::OpenOptions::new().read(true).write(true).open(path)?;
        return Ok((both.into(), None));
    }
    // A read-only end sees end of input once every writer has closed.
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)?;
    let keeper = fs::OpenOptions::new().write(true).open(&path)?;
    if unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, 0) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((reader.into(), Some(keeper)))
}

fn ensure_plain(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()),
        "invalid container ID"
    );
    Ok(())
}

/// Facts and controls the Engine API needs about executions.
impl Store {
    /// The current execution's ID and, once it has exited, its exit code.
    pub(crate) fn current_run(&self, key: &str) -> Result<Option<(String, Option<i32>)>> {
        let bundle = self.bundle(key)?;
        ensure!(bundle.is_dir(), "container {key} does not exist");
        let Some(id) = read_text(&bundle.join("current-execution"))? else {
            return Ok(None);
        };
        let id = id.trim().to_owned();
        let code = self.run_exit(key, &id)?;
        Ok(Some((id, code)))
    }

    /// The exit code of one execution, once it has exited.
    pub(crate) fn run_exit(&self, key: &str, run: &str) -> Result<Option<i32>> {
        let execution = execution_path(&self.bundle(key)?, run)?;
        Ok(read_text(&execution.join("exit-code"))?.and_then(|code| code.trim().parse().ok()))
    }

    /// When an execution ended.
    pub(crate) fn run_ended(&self, key: &str, run: &str) -> Result<SystemTime> {
        let execution = execution_path(&self.bundle(key)?, run)?;
        Ok(fs::metadata(execution.join("exit-code"))?.modified()?)
    }

    /// The input FIFO of an execution, once it exists.
    pub(crate) fn run_input(&self, key: &str, run: &str) -> Result<Option<PathBuf>> {
        let path = execution_path(&self.bundle(key)?, run)?.join("stdin");
        Ok(path.exists().then_some(path))
    }

    /// Ends a StdinOnce execution's input after its client closed it.
    pub(crate) fn close_run_input(&self, key: &str, run: &str) -> Result<()> {
        let execution = execution_path(&self.bundle(key)?, run)?;
        if execution.is_dir() {
            write_atomic(&execution.join(STDIN_CLOSED), "1")?;
        }
        Ok(())
    }

    /// Whether input ends with its first client (`StdinOnce`).
    pub(crate) fn stdin_once(&self, key: &str) -> Result<bool> {
        Ok(self.bundle(key)?.join(STDIN_ONCE).exists())
    }

    pub(crate) fn set_stdin_once(&self, key: &str) -> Result<()> {
        write_atomic(&self.bundle(key)?.join(STDIN_ONCE), "1")
    }

    /// Makes the monitor remove the container when its workload exits.
    pub(crate) fn set_remove_on_exit(&self, key: &str, id: &str) -> Result<()> {
        write_atomic(&self.bundle(key)?.join(REMOVE_ON_EXIT), id)
    }

    pub(crate) fn removes_on_exit(&self, key: &str) -> Result<bool> {
        Ok(self.bundle(key)?.join(REMOVE_ON_EXIT).exists())
    }

    /// Keeps a removed container's last exit code for a while, so a client
    /// waiting for the removal can report it.
    pub(super) fn record_removed_exit(&self, key: &str, id: &str) -> Result<()> {
        let Some((_, Some(code))) = self.current_run(key)? else {
            return Ok(());
        };
        let exits = self.root.join("exits");
        fs::create_dir_all(&exits)?;
        let stale = std::time::SystemTime::now() - Duration::from_secs(600);
        for entry in fs::read_dir(&exits)?.flatten() {
            if entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at < stale)
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        write_atomic(&exits.join(id), &code.to_string())
    }

    /// The last exit code of a container removed in the last few minutes.
    pub(crate) fn removed_exit(&self, id: &str) -> Option<i32> {
        ensure_plain(id).ok()?;
        read_text(&self.root.join("exits").join(id))
            .ok()
            .flatten()?
            .trim()
            .parse()
            .ok()
    }

    /// Sets the window size of a running workload's terminal.
    pub(crate) fn resize_terminal(&self, key: &str, rows: u16, columns: u16) -> Result<()> {
        let bundle = self.bundle(key)?;
        let id = read_text(&bundle.join("current-execution"))?
            .context("the container has not started")?;
        let pid = read_pid(&execution_path(&bundle, id.trim())?)?
            .context("the container has no process")?;
        terminal::set_size(pid, rows, columns);
        Ok(())
    }
}

mod proxy {
    use std::sync::atomic::{AtomicU64, Ordering};
    static PENDING: AtomicU64 = AtomicU64::new(0);
    // Like Docker, forward every catchable signal except those that report
    // client-side events: child status, broken pipes, urgent socket data and
    // window changes. Synchronous fault signals stay with the client.
    const SIGNALS: [(i32, &str); 19] = [
        (libc::SIGHUP, "HUP"),
        (libc::SIGINT, "INT"),
        (libc::SIGQUIT, "QUIT"),
        (libc::SIGABRT, "ABRT"),
        (libc::SIGUSR1, "USR1"),
        (libc::SIGUSR2, "USR2"),
        (libc::SIGALRM, "ALRM"),
        (libc::SIGTERM, "TERM"),
        (libc::SIGSTKFLT, "STKFLT"),
        (libc::SIGCONT, "CONT"),
        (libc::SIGTSTP, "TSTP"),
        (libc::SIGTTIN, "TTIN"),
        (libc::SIGTTOU, "TTOU"),
        (libc::SIGXCPU, "XCPU"),
        (libc::SIGXFSZ, "XFSZ"),
        (libc::SIGVTALRM, "VTALRM"),
        (libc::SIGPROF, "PROF"),
        (libc::SIGIO, "IO"),
        (libc::SIGPWR, "PWR"),
    ];
    extern "C" fn record(sig: i32) {
        PENDING.fetch_or(1 << sig, Ordering::Relaxed);
    }
    pub(super) fn install() -> std::io::Result<()> {
        // This CLI process handles a single attach and exits. Keep runtime
        // operations outside the signal handler.
        for (sig, _) in SIGNALS {
            if unsafe { libc::signal(sig, record as *const () as libc::sighandler_t) }
                == libc::SIG_ERR
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }
    /// As many requests to end as make the client give up, as in Docker.
    const LAST_REQUEST: usize = 3;
    /// The requests to end that a client got.
    #[derive(Default)]
    pub(super) struct Requests(usize);
    impl Requests {
        pub(super) fn count(&mut self, signal: &str) {
            self.0 += usize::from(matches!(signal, "INT" | "TERM"));
        }
        pub(super) fn are_enough(&self) -> bool {
            self.0 >= LAST_REQUEST
        }
        /// Ends the client, and leaves the container to run.
        pub(super) fn give_up(&self) -> ! {
            eprintln!("got {} SIGTERM/SIGINTs, forcefully exiting", self.0);
            std::process::exit(1)
        }
    }
    pub(super) fn take() -> impl Iterator<Item = &'static str> {
        let bits = PENDING.swap(0, Ordering::Relaxed);
        SIGNALS
            .into_iter()
            .filter_map(move |(sig, name)| (bits & (1 << sig) != 0).then_some(name))
    }
}

impl Store {
    /// Connects to a running container. Returns its exit status, or nothing
    /// if the client read its detach keys.
    pub fn attach(&self, attach: Attach) -> Result<Option<i32>> {
        let Attach { options, container } = attach;
        let keys = terminal::keys(&options.detach_keys)?;
        let record = self.resolve_container(&container)?;
        let bundle = self.bundle(&record.key)?;
        ensure!(
            self.state(&record.key)?["status"] == "running",
            "container {} is not running",
            record.name
        );
        let id = fs::read_to_string(bundle.join("current-execution"))?;
        let execution = execution_path(&bundle, &id)?;
        ensure!(
            execution.join("detached").exists(),
            "only detached executions support attach"
        );
        let session = Session {
            log: Follower::at_end(&bundle)?,
            keys,
            stdin: !options.no_stdin,
            sig_proxy: options.sig_proxy,
            shown: Shown::default(),
        };
        if self.attach_execution(&record.id, &bundle, &execution, session)? {
            return Ok(None);
        }
        // With `--rm`, the container may be gone by now.
        let code = match self.run_exit(&record.key, id.trim())? {
            Some(code) => Some(code),
            None => self.removed_exit(&record.id),
        };
        Ok(Some(code.unwrap_or_default()))
    }

    /// Connects this client to a detached execution until the workload exits,
    /// the execution is replaced, or the client reads its detach keys.
    fn attach_execution(
        &self,
        id: &str,
        bundle: &Path,
        execution: &Path,
        mut session: Session,
    ) -> Result<bool> {
        let current = bundle.join("current-execution");
        let run = execution
            .file_name()
            .and_then(|name| name.to_str())
            .context("missing execution ID")?
            .to_owned();
        let tty = terminal_enabled(bundle)?;
        let pid = read_pid(execution)?;
        if tty && let Some(pid) = pid {
            terminal::watch_window()?;
            terminal::resize(pid);
        }
        let input = execution.join("stdin");
        let mut requests = proxy::Requests::default();
        if session.sig_proxy {
            proxy::install()?;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut raw = None;
        if session.stdin
            && let Some(pipe) = terminal::open_input(&input)?
        {
            let keys = if tty { session.keys } else { Vec::new() };
            if tty {
                raw = terminal::RawInput::enter()?;
            }
            thread::spawn(move || {
                let _ = sender.send(terminal::forward(pipe, &keys));
            });
        }
        let mut stdout = or_nowhere(session.shown.stdout, io::stdout());
        let mut stderr = or_nowhere(session.shown.stderr, io::stderr());
        while read_text(&current)?.as_deref() == Some(run.as_str()) {
            let finished = execution.join("exit-code").exists();
            session.log.drain(&mut stdout, &mut stderr)?;
            if let Ok(result) = receiver.try_recv()
                && result?
            {
                return Ok(true);
            }
            if finished {
                break;
            }
            for signal in proxy::take() {
                requests.count(signal);
                self.kill(id, signal)?;
            }
            if requests.are_enough() {
                drop(raw);
                requests.give_up();
            }
            if tty
                && let Some(pid) = pid
                && terminal::window_changed()
            {
                terminal::resize(pid);
            }
            thread::sleep(ATTACH_INTERVAL);
        }
        Ok(false)
    }
}

struct Session {
    log: Follower,
    keys: Vec<u8>,
    stdin: bool,
    sig_proxy: bool,
    shown: Shown,
}

/// The streams of a workload that its client shows.
#[derive(Clone, Copy)]
pub struct Shown {
    pub stdout: bool,
    pub stderr: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            stdout: true,
            stderr: true,
        }
    }
}

fn or_nowhere(shown: bool, target: impl Write + Send + 'static) -> Box<dyn Write + Send> {
    if shown {
        Box::new(target)
    } else {
        Box::new(io::sink())
    }
}

/// How a foreground client connects to a TTY workload.
#[derive(Clone)]
pub struct Client {
    pub detach_keys: String,
    pub sig_proxy: bool,
    /// Remove the container when the workload exits, even after a detach.
    pub auto_remove: bool,
    pub shown: Shown,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            detach_keys: DEFAULT_DETACH_KEYS.to_owned(),
            sig_proxy: true,
            auto_remove: false,
            shown: Shown::default(),
        }
    }
}

pub enum Launched {
    Exited(ExitStatus),
    /// The foreground client left the workload running.
    Detached,
}

impl Launched {
    pub fn status(self) -> ExitStatus {
        match self {
            Self::Exited(status) => status,
            Self::Detached => ExitStatus::from_raw(0),
        }
    }
}

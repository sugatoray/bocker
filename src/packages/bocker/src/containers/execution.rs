use std::{
    fs,
    io::{ErrorKind, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use crate::{ports::Relay, status_code, store::Store};

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const START_TIMEOUT: Duration = Duration::from_secs(15);

fn read_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_atomic(path: &Path, data: &str) -> Result<()> {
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

fn new_execution(bundle: &Path) -> Result<PathBuf> {
    let executions = bundle.join("executions");
    fs::create_dir_all(&executions)?;
    let path = tempfile::Builder::new()
        .prefix("run-")
        .tempdir_in(executions)?
        .keep();
    write_atomic(
        &bundle.join("current-execution"),
        path.file_name()
            .and_then(|name| name.to_str())
            .context("missing execution ID")?,
    )?;
    Ok(path)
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
        relay: Option<Relay>,
    ) -> Result<ExitStatus> {
        // Check the bundled runtime before creating a new execution record.
        let _ = self.runtime()?;
        let execution = new_execution(bundle)?;
        let result = self.launch_execution(name, bundle, &execution, detach, interactive, relay);
        if result.is_err() && !execution.join("exit-code").exists() {
            write_atomic(&execution.join("exit-code"), "125").context("record failed launch")?;
        }
        result
    }

    fn launch_execution(
        &self,
        name: &str,
        bundle: &Path,
        execution: &Path,
        detach: bool,
        interactive: bool,
        relay: Option<Relay>,
    ) -> Result<ExitStatus> {
        if detach {
            let log = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(bundle.join("output.log"))?;
            let mut command = Command::new(std::env::current_exe()?);
            command
                .arg("internal-monitor")
                .arg(name)
                .arg(execution.file_name().context("missing execution ID")?)
                .env("BOCKER_HOME", &self.root)
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log);
            // Keep the monitor and runtime alive after the launching terminal closes.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 {
                        Err(std::io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
            return self.await_launch(name, execution, relay, command.spawn()?);
        }

        let mut command = self.execution_command(name, bundle, execution)?;
        if !interactive {
            command.stdin(Stdio::null());
        }
        let status = if let Some(relay) = relay {
            self.await_attached_ports(name, execution, relay, command.spawn()?)?
        } else {
            command.status()?
        };
        write_atomic(
            &execution.join("exit-code"),
            &status_code(status).to_string(),
        )?;
        Ok(status)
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

    pub fn monitor(&self, name: &str, id: &str) -> Result<i32> {
        let bundle = self.bundle(name)?;
        let execution = execution_path(&bundle, id)?;
        ensure!(execution.is_dir(), "missing container execution record");
        let status = self
            .execution_command(name, &bundle, &execution)?
            .status()?;
        let code = status_code(status);
        write_atomic(&execution.join("exit-code"), &code.to_string())?;
        Ok(code)
    }

    pub fn wait_exit(&self, name: &str) -> Result<i32> {
        let record = self.resolve_container(name)?;
        let name = record.key.as_str();
        let bundle = self.bundle(name)?;
        let mut execution = None;
        let mut stopped_at = None;
        loop {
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
        relay: Option<Relay>,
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
                self.connect_ports(name, relay, pid, &mut monitor)?;
                return Ok(ExitStatus::from_raw(0));
            }
            if let Some(status) = monitor.try_wait()? {
                if pid.is_some() && state == Some("stopped") {
                    // A short-lived command may finish before the first poll.
                    return Ok(ExitStatus::from_raw(0));
                }
                ensure!(
                    status.success() && pid.is_some(),
                    "container startup failed; see bocker logs {name}"
                );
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

    fn await_attached_ports(
        &self,
        name: &str,
        execution: &Path,
        relay: Relay,
        mut runtime: Child,
    ) -> Result<ExitStatus> {
        let began = Instant::now();
        loop {
            if let Some(pid) = read_pid(execution)? {
                self.connect_ports(name, Some(relay), pid, &mut runtime)?;
                return Ok(runtime.wait()?);
            }
            if let Some(status) = runtime.try_wait()? {
                return Ok(status);
            }
            if began.elapsed() >= START_TIMEOUT {
                let _ = runtime.kill();
                let _ = runtime.wait();
                bail!("container did not start publishing ports");
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn connect_ports(
        &self,
        name: &str,
        relay: Option<Relay>,
        pid: i32,
        process: &mut Child,
    ) -> Result<()> {
        if let Some(relay) = relay
            && let Err(error) = relay.activate(pid)
        {
            let _ = self.stop_with_signal(name, "TERM", Some(Duration::from_secs(1)));
            let _ = process.wait();
            return Err(error);
        }
        Ok(())
    }
}

//! Restart policies and health checks, run by a detached container's monitor.

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Seek},
    path::Path,
    process::Stdio,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store::{Store, read_json};

/// Written when a user stops or kills a container, so the monitor leaves it stopped.
const STOPPED_BY_USER: &str = "stopped-by-user";
const RESTART_STATE: &str = "restart.json";
const RESTART_LOCK: &str = "restart.lock";
const USER_RESTART_LOCK: &str = "user-restart.lock";
const HEALTH: &str = "health.json";
const FIRST_DELAY: Duration = Duration::from_millis(100);
const MAX_DELAY: Duration = Duration::from_secs(60);
// Docker resets its restart backoff after a run of at least ten seconds.
const STABLE_RUN: Duration = Duration::from_secs(10);
const HEALTH_LOG_ENTRIES: usize = 5;
const HEALTH_OUTPUT_LIMIT: u64 = 4096;
const DEFAULT_HEALTH_PERIOD: u64 = 30_000_000_000;
const DEFAULT_START_INTERVAL: u64 = 5_000_000_000;
const SHORTEST_START_INTERVAL: u64 = 1_000_000;
const DEFAULT_RETRIES: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartPolicy {
    No,
    OnFailure(Option<u32>),
    Always,
    UnlessStopped,
}

impl RestartPolicy {
    pub fn parse(text: &str) -> Result<Self> {
        let (name, count) = match text.split_once(':') {
            Some((name, count)) => (name, Some(count)),
            None => (text, None),
        };
        let policy = match name {
            "" | "no" => Self::No,
            "always" => Self::Always,
            "unless-stopped" => Self::UnlessStopped,
            "on-failure" => Self::OnFailure(
                count
                    .map(|count| {
                        count
                            .parse::<u32>()
                            .with_context(|| format!("invalid restart policy {text:?}"))
                    })
                    .transpose()?,
            ),
            _ => bail!("invalid restart policy {text:?}"),
        };
        if count.is_some() && !matches!(policy, Self::OnFailure(_)) {
            bail!("maximum retry count cannot be used with the restart policy '{name}'");
        }
        Ok(policy)
    }

    /// The stored form, or none when containers are never restarted.
    pub fn canonical(text: Option<&str>) -> Result<Option<String>> {
        Ok(match text.map(Self::parse).transpose()? {
            None | Some(Self::No) => None,
            Some(policy) => Some(policy.to_string()),
        })
    }

    fn restarts(self, code: i32, count: u32) -> bool {
        match self {
            Self::No => false,
            Self::Always | Self::UnlessStopped => true,
            Self::OnFailure(limit) => code != 0 && limit.is_none_or(|limit| count < limit),
        }
    }
}

impl std::fmt::Display for RestartPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::No => f.write_str("no"),
            Self::Always => f.write_str("always"),
            Self::UnlessStopped => f.write_str("unless-stopped"),
            Self::OnFailure(None) => f.write_str("on-failure"),
            Self::OnFailure(Some(count)) => write!(f, "on-failure:{count}"),
        }
    }
}

#[derive(clap::Args, Clone, Default)]
pub struct HealthOptions {
    /// Command to run inside the container to check its health
    #[arg(long, value_name = "COMMAND")]
    pub health_cmd: Option<String>,
    /// Time between health checks (for example 30s or 1m30s)
    #[arg(long, value_name = "DURATION")]
    pub health_interval: Option<String>,
    /// Longest time one health check may run
    #[arg(long, value_name = "DURATION")]
    pub health_timeout: Option<String>,
    /// Consecutive failures needed to report the container unhealthy
    #[arg(long, value_name = "COUNT", allow_negative_numbers = true)]
    pub health_retries: Option<u32>,
    /// Startup time during which failed checks do not count
    #[arg(long, value_name = "DURATION")]
    pub health_start_period: Option<String>,
    /// Time between health checks during the start period (default 5s)
    #[arg(long, value_name = "DURATION")]
    pub health_start_interval: Option<String>,
    /// Disable any health check the image defines
    #[arg(long)]
    pub no_healthcheck: bool,
    /// A complete `Test` list, as Compose files give it
    #[arg(skip)]
    pub test: Option<Vec<String>>,
}

impl HealthOptions {
    fn any_option(&self) -> bool {
        self.health_cmd.is_some()
            || self.test.is_some()
            || self.health_interval.is_some()
            || self.health_timeout.is_some()
            || self.health_retries.is_some()
            || self.health_start_period.is_some()
            || self.health_start_interval.is_some()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !(self.no_healthcheck && self.any_option()),
            "--no-healthcheck conflicts with health options"
        );
        if let Some(test) = &self.test {
            ensure!(
                command(&json!(test)).is_some() || test.as_slice() == ["NONE"],
                "healthcheck test must start with CMD, CMD-SHELL or NONE"
            );
        }
        for (name, value) in [
            ("interval", &self.health_interval),
            ("timeout", &self.health_timeout),
            ("start period", &self.health_start_period),
        ] {
            if let Some(value) = value {
                duration(name, value)?;
            }
        }
        if let Some(value) = &self.health_start_interval {
            let nanos = duration("start interval", value)?;
            ensure!(
                nanos == 0 || nanos >= SHORTEST_START_INTERVAL,
                "--health-start-interval cannot be less than 1ms"
            );
        }
        Ok(())
    }

    /// Merges these options over the image's `Healthcheck`, in Docker's form.
    pub fn healthcheck(&self, image: &Value) -> Result<Option<Value>> {
        self.validate()?;
        if self.no_healthcheck {
            return Ok(Some(json!({"Test": ["NONE"]})));
        }
        let mut check = match &image["Healthcheck"] {
            Value::Object(_) => image["Healthcheck"].clone(),
            _ => json!({}),
        };
        if let Some(command) = &self.health_cmd {
            check["Test"] = json!(["CMD-SHELL", command]);
        }
        if let Some(test) = &self.test {
            check["Test"] = json!(test);
        }
        for (name, key, value) in [
            ("interval", "Interval", &self.health_interval),
            ("timeout", "Timeout", &self.health_timeout),
            ("start period", "StartPeriod", &self.health_start_period),
            (
                "start interval",
                "StartInterval",
                &self.health_start_interval,
            ),
        ] {
            if let Some(value) = value {
                check[key] = json!(duration(name, value)?);
            }
        }
        if let Some(retries) = self.health_retries {
            check["Retries"] = json!(retries);
        }
        Ok(check.get("Test").is_some().then_some(check))
    }
}

fn duration(name: &str, value: &str) -> Result<u64> {
    crate::image::config::duration_nanos(value)
        .with_context(|| format!("invalid health {name} {value:?}"))
}

#[derive(Default, Deserialize, Serialize)]
struct RestartState {
    count: u32,
    delay_ms: u64,
}

#[derive(Deserialize, Serialize)]
struct Health {
    status: String,
    failing_streak: u64,
    log: Vec<Probe>,
}

#[derive(Deserialize, Serialize)]
struct Probe {
    start: String,
    end: String,
    exit_code: i64,
    output: String,
}

fn command(test: &Value) -> Option<Vec<String>> {
    let test: Vec<String> = serde_json::from_value(test.clone()).ok()?;
    match test.split_first()? {
        (kind, args) if kind == "CMD" && !args.is_empty() => Some(args.to_vec()),
        (kind, [script]) if kind == "CMD-SHELL" => {
            Some(vec!["/bin/sh".into(), "-c".into(), script.clone()])
        }
        _ => None,
    }
}

fn nanos(check: &Value, key: &str, default: u64) -> Duration {
    Duration::from_nanos(match check[key].as_u64() {
        Some(0) | None => default,
        Some(value) => value,
    })
}

fn write_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("missing directory")?)?;
    serde_json::to_writer(file.as_file_mut(), value)?;
    file.persist(path)?;
    Ok(())
}

fn read_optional<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn restart_lock(bundle: &Path) -> Result<fs::File> {
    open_lock(bundle, RESTART_LOCK)
}

fn open_lock(bundle: &Path, name: &str) -> Result<fs::File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(bundle.join(name))?)
}

/// Clears automatic-restart state and the last run's health before a user
/// starts a container.
pub(super) fn reset(bundle: &Path) -> Result<()> {
    remove_if_present(&bundle.join(HEALTH))?;
    remove_if_present(&bundle.join(STOPPED_BY_USER))?;
    remove_if_present(&bundle.join(RESTART_STATE))
}

/// Records a user stop. Waits for any automatic restart that is launching,
/// so that the caller then sees and stops the new run. Returns false if the
/// container is gone, as when `--rm` removes it at that moment.
pub(super) fn mark_stopped(bundle: &Path) -> Result<bool> {
    let mark = || -> Result<()> {
        fs::write(bundle.join(STOPPED_BY_USER), "")?;
        let lock = restart_lock(bundle)?;
        FileExt::lock_exclusive(&lock)?;
        FileExt::unlock(&lock)?;
        Ok(())
    };
    match mark() {
        Err(_) if !bundle.is_dir() => Ok(false),
        result => result.map(|()| true),
    }
}

/// Held while a user's restart stops the container and starts it again.
pub(super) fn user_restart(bundle: &Path) -> Result<fs::File> {
    let lock = open_lock(bundle, USER_RESTART_LOCK)?;
    FileExt::lock_exclusive(&lock)?;
    Ok(lock)
}

pub(crate) fn restarting_by_user(bundle: &Path) -> Result<bool> {
    // Without creating it: the container may be gone.
    match fs::File::open(bundle.join(USER_RESTART_LOCK)) {
        Ok(lock) => Ok(FileExt::try_lock_shared(&lock).is_err()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn restart_count(bundle: &Path) -> Result<u32> {
    Ok(read_optional::<RestartState>(&bundle.join(RESTART_STATE))?
        .unwrap_or_default()
        .count)
}

pub(super) fn health(bundle: &Path) -> Result<Value> {
    Ok(read_optional(&bundle.join(HEALTH))?.unwrap_or(Value::Null))
}

/// The `ps` suffix for a running container's health.
pub(super) fn health_suffix(bundle: &Path) -> Result<String> {
    Ok(match health(bundle)?["status"].as_str() {
        Some("starting") => " (health: starting)".into(),
        Some(status) => format!(" ({status})"),
        None => String::new(),
    })
}

/// Where a started container stands, for code that waits for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// With its health status, or none if it has no health check.
    Running {
        health: Option<String>,
    },
    /// It exited with this status, and its restart policy starts it again.
    Restarting(i32),
    Exited(i32),
}

impl Store {
    /// The progress of the container with this key, or none once it is gone.
    pub fn progress(&self, key: &str) -> Result<Option<Progress>> {
        let bundle = self.bundle(key)?;
        match self.read_progress(key, &bundle) {
            // It can be removed between any two reads.
            Err(_) if !bundle.join("container.json").exists() => Ok(None),
            result => result.map(Some),
        }
    }

    fn read_progress(&self, key: &str, bundle: &Path) -> Result<Progress> {
        let record: super::Container = read_json(&bundle.join("container.json"))?;
        let exit = |run: Option<(String, Option<i32>)>| run.and_then(|(_, code)| code);
        if exit(self.current_run(key)?).is_some() {
            // An automatic restart counts itself and then starts the new run,
            // all under this lock. Look again once neither can change.
            let lock = restart_lock(bundle)?;
            FileExt::lock_shared(&lock)?;
            if let Some(code) = exit(self.current_run(key)?) {
                let policy = match record.restart_policy.as_deref() {
                    Some(policy) => RestartPolicy::parse(policy)?,
                    None => RestartPolicy::No,
                };
                let restarts = policy.restarts(code, restart_count(bundle)?)
                    && !bundle.join(STOPPED_BY_USER).exists();
                return Ok(if restarts {
                    Progress::Restarting(code)
                } else {
                    Progress::Exited(code)
                });
            }
        }
        // The monitor records the exit status, so without one the runtime
        // tells whether the workload still runs. It can be between two runs
        // for a moment, when its state can't be read.
        let stopped = || {
            self.state(key)
                .is_ok_and(|state| state["status"] == "stopped")
        };
        if stopped() {
            let times = super::execution::run_times(bundle, true)?;
            if times.exited.is_some() {
                return self.read_progress(key, bundle);
            }
            ensure!(!stopped(), "exit status is unavailable for container {key}");
        }
        let checked = record
            .healthcheck
            .is_some_and(|check| command(&check["Test"]).is_some());
        let status = health(bundle)?["status"].as_str().map(str::to_owned);
        Ok(Progress::Running {
            health: checked.then(|| status.unwrap_or_else(|| "starting".into())),
        })
    }

    pub(super) fn has_restart_policy(&self, name: &str) -> Result<bool> {
        let record: super::Container = read_json(&self.bundle(name)?.join("container.json"))?;
        Ok(record.restart_policy.is_some())
    }

    /// Applies the container's restart policy after a detached run exits.
    pub(super) fn restart_after_exit(
        &self,
        name: &str,
        bundle: &Path,
        execution: &str,
        code: i32,
        ran_for: Duration,
    ) -> Result<()> {
        let record: super::Container = read_json(&bundle.join("container.json"))?;
        let Some(policy) = record.restart_policy.as_deref() else {
            return Ok(());
        };
        let policy = RestartPolicy::parse(policy)?;
        let state_path = bundle.join(RESTART_STATE);
        let mut state: RestartState = read_optional(&state_path)?.unwrap_or_default();
        if !policy.restarts(code, state.count) || bundle.join(STOPPED_BY_USER).exists() {
            return Ok(());
        }
        let delay = if ran_for >= STABLE_RUN || state.delay_ms == 0 {
            FIRST_DELAY
        } else {
            (Duration::from_millis(state.delay_ms) * 2).min(MAX_DELAY)
        };
        // The runtime refused this run, so another would fail as well.
        if !self
            .state(name)
            .is_ok_and(|state| state["status"] == "stopped")
        {
            return Ok(());
        }
        thread::sleep(delay);
        let current = bundle.join("current-execution");
        // A workload can exit before the command that started it is done and
        // lets go of the operation lock. Wait for that, but without the
        // restart lock, which a stop needs while it holds the other one.
        let (_restart, _operation) = loop {
            let lock = restart_lock(bundle)?;
            FileExt::lock_exclusive(&lock)?;
            if bundle.join(STOPPED_BY_USER).exists()
                // A user started the container again, or removed it.
                || fs::read_to_string(&current).map_or(true, |id| id.trim() != execution)
            {
                return Ok(());
            }
            let operation = super::open_operation_lock(bundle)?;
            if FileExt::try_lock_exclusive(&operation).is_ok() {
                break (lock, operation);
            }
            drop(lock);
            thread::sleep(super::execution::POLL_INTERVAL);
        };
        state.count += 1;
        state.delay_ms = delay.as_millis() as u64;
        write_atomic(&state_path, &state)?;
        remove_if_present(&bundle.join(HEALTH))?;
        self.start_locked(name, bundle, true, false, None)?;
        Ok(())
    }

    /// Runs health checks against a running workload until `stop` fires.
    pub(super) fn watch_health(
        &self,
        name: &str,
        bundle: &Path,
        stop: &Receiver<()>,
    ) -> Result<()> {
        let record: super::Container = read_json(&bundle.join("container.json"))?;
        let Some(check) = record.healthcheck else {
            return Ok(());
        };
        let Some(args) = command(&check["Test"]) else {
            return Ok(());
        };
        let interval = nanos(&check, "Interval", DEFAULT_HEALTH_PERIOD);
        let timeout = nanos(&check, "Timeout", DEFAULT_HEALTH_PERIOD);
        let start_period = nanos(&check, "StartPeriod", 0);
        let start_interval = nanos(&check, "StartInterval", DEFAULT_START_INTERVAL);
        let retries = match check["Retries"].as_u64() {
            Some(0) | None => DEFAULT_RETRIES,
            Some(retries) => retries,
        };
        let path = bundle.join(HEALTH);
        let mut health = Health {
            status: "starting".into(),
            failing_streak: 0,
            log: Vec::new(),
        };
        write_atomic(&path, &health)?;
        let began = Instant::now();
        loop {
            // Until the first success, the start period has its own interval.
            let starting = health.status == "starting" && began.elapsed() < start_period;
            match stop.recv_timeout(if starting { start_interval } else { interval }) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => return Ok(()),
            }
            let start = crate::image::config::timestamp();
            let Some((exit_code, output)) = self.probe(name, bundle, &args, timeout, stop)? else {
                return Ok(());
            };
            if exit_code == 0 {
                health.status = "healthy".into();
                health.failing_streak = 0;
            } else if began.elapsed() >= start_period {
                health.failing_streak += 1;
                if health.failing_streak >= retries {
                    health.status = "unhealthy".into();
                }
            }
            health.log.push(Probe {
                start,
                end: crate::image::config::timestamp(),
                exit_code,
                output,
            });
            let excess = health.log.len().saturating_sub(HEALTH_LOG_ENTRIES);
            health.log.drain(..excess);
            write_atomic(&path, &health)?;
        }
    }

    /// Runs one check. Returns none if the workload stopped meanwhile.
    fn probe(
        &self,
        name: &str,
        bundle: &Path,
        args: &[String],
        timeout: Duration,
        stop: &Receiver<()>,
    ) -> Result<Option<(i64, String)>> {
        let config: Value = read_json(&bundle.join("config.json"))?;
        let mut process = config["process"].clone();
        process["args"] = json!(args);
        process["terminal"] = json!(false);
        let mut process_file = tempfile::NamedTempFile::new_in(bundle)?;
        serde_json::to_writer(process_file.as_file_mut(), &process)?;
        let mut output = tempfile::tempfile_in(bundle)?;
        let mut child = self
            .runtime()?
            .args(["exec", "--process"])
            .arg(process_file.path())
            .arg(name)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output.try_clone()?)
            .spawn()?;
        let began = Instant::now();
        let code = loop {
            if let Some(status) = child.try_wait()? {
                break i64::from(crate::status_code(status));
            }
            let stopped = !matches!(stop.try_recv(), Err(TryRecvError::Empty));
            if stopped || began.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                if stopped {
                    return Ok(None);
                }
                let seconds = timeout.as_secs_f64();
                return Ok(Some((
                    -1,
                    format!("Health check exceeded timeout ({seconds}s)"),
                )));
            }
            thread::sleep(Duration::from_millis(10));
        };
        output.rewind()?;
        let mut bytes = Vec::new();
        output.take(HEALTH_OUTPUT_LIMIT).read_to_end(&mut bytes)?;
        Ok(Some((code, String::from_utf8_lossy(&bytes).into_owned())))
    }
}

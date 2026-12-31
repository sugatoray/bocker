//! Engine API endpoints that stream (slice E4): logs, attach, exec, pull and
//! events. They return an `Outcome` that streams or takes over the connection.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::Result;

use super::read::store;
use super::{ApiError, Outcome, Query};
use crate::bridge::http::Request;
use crate::containers::{Container, Follower, detach_keys, forward_from};
use crate::store::Store;

const POLL: Duration = Duration::from_millis(100);
pub(super) const MULTIPLEXED: &str = "application/vnd.docker.multiplexed-stream";
pub(super) const RAW: &str = "application/vnd.docker.raw-stream";

/// Routes streaming endpoints, or None for the others.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    _request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    let (id, action) = path
        .strip_prefix("/containers/")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(id, action)| !id.is_empty() && !action.contains('/'))?;
    let id = super::percent_decode(id);
    match (method, action) {
        ("GET", "logs") => Some(logs(root, &id, query)),
        ("POST", "attach") => Some(attach(root, &id, query)),
        ("POST", "wait") => Some(wait(root, &id, query)),
        _ => None,
    }
}

fn truthy(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "True" | "TRUE"))
}

pub(super) fn find_container(store: &Store, reference: &str) -> Result<Container> {
    store
        .resolve_container(reference)
        .map_err(|_| ApiError::new(404, format!("No such container: {reference}")).into())
}

pub(super) fn has_terminal(store: &Store, container: &Container) -> Result<bool> {
    let config: serde_json::Value =
        crate::store::read_json(&store.bundle(&container.key)?.join("config.json"))?;
    Ok(config["process"]["terminal"] == true)
}

/// Writes one chunk of container output: a Docker frame, or the bare bytes
/// on a terminal.
pub(super) fn emit(out: &mut dyn Write, tty: bool, stream: u8, payload: &[u8]) -> io::Result<()> {
    if payload.is_empty() {
        return Ok(());
    }
    if tty {
        return out.write_all(payload);
    }
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&[stream, 0, 0, 0]);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    out.write_all(&frame)
}

type Chunks = Arc<Mutex<Vec<(u8, Vec<u8>)>>>;

/// Collects what a `Follower` writes, keeping each stream's chunks in order.
struct Collect(u8, Chunks);

impl Write for Collect {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.1
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((self.0, data.to_vec()));
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads what arrived since the last call, as (stream, bytes) in file order.
pub(super) fn drain(follower: &mut Follower) -> io::Result<Vec<(u8, Vec<u8>)>> {
    let chunks = Chunks::default();
    follower.drain(
        &mut Collect(1, chunks.clone()),
        &mut Collect(2, chunks.clone()),
    )?;
    Ok(std::mem::take(
        &mut *chunks.lock().unwrap_or_else(|p| p.into_inner()),
    ))
}

/// Keeps the last `count` lines.
fn tail(chunks: Vec<(u8, Vec<u8>)>, count: usize) -> Vec<(u8, Vec<u8>)> {
    let lines: Vec<(u8, Vec<u8>)> = chunks
        .into_iter()
        .flat_map(|(stream, bytes)| {
            bytes
                .split_inclusive(|b| *b == b'\n')
                .map(|line| (stream, line.to_vec()))
                .collect::<Vec<_>>()
        })
        .collect();
    let skip = lines.len().saturating_sub(count);
    lines.into_iter().skip(skip).collect()
}

pub(super) fn running(store: &Store, key: &str) -> bool {
    store.state(key).is_ok_and(|state| {
        matches!(
            state["status"].as_str(),
            Some("running" | "paused" | "pausing")
        )
    })
}

/// `GET /containers/{id}/logs`
fn logs(root: &Path, reference: &str, query: &Query) -> Result<Outcome> {
    let (stdout, stderr) = (truthy(query.get("stdout")), truthy(query.get("stderr")));
    if !stdout && !stderr {
        return Err(
            ApiError::new(400, "Bad parameters: you must choose at least one stream").into(),
        );
    }
    let count = match query.get("tail").filter(|t| !t.is_empty() && *t != "all") {
        Some(text) => Some(
            text.parse::<usize>()
                .map_err(|_| ApiError::new(400, format!("invalid value for \"tail\": {text:?}")))?,
        ),
        None => None,
    };
    let follow = truthy(query.get("follow"));
    let store = store(root);
    let container = find_container(&store, reference)?;
    let tty = has_terminal(&store, &container)?;
    let bundle: PathBuf = store.bundle(&container.key)?;
    let key = container.key.clone();
    let wanted = move |stream: u8| if stream == 2 { stderr } else { stdout };
    Ok(Outcome::Stream {
        content_type: if tty { RAW } else { MULTIPLEXED },
        write: Box::new(move |out| {
            let Some(mut follower) = Follower::open(&bundle)? else {
                return Ok(());
            };
            let mut first: Vec<_> = drain(&mut follower)?
                .into_iter()
                .filter(|(stream, _)| wanted(*stream))
                .collect();
            if let Some(count) = count {
                first = tail(first, count);
            }
            for (stream, bytes) in first {
                emit(out, tty, stream, &bytes)?;
            }
            out.flush()?;
            if !follow {
                return Ok(());
            }
            loop {
                let done = !running(&store, &key);
                thread::sleep(POLL);
                for (stream, bytes) in drain(&mut follower)? {
                    if wanted(stream) {
                        emit(out, tty, stream, &bytes)?;
                    }
                }
                out.flush()?;
                if done {
                    break;
                }
            }
            Ok(())
        }),
    })
}

/// How often attach looks for new output and for the workload's exit.
const ATTACH_POLL: Duration = Duration::from_millis(20);

/// The execution a client follows: the current one if it has not exited,
/// else the next one to start.
#[derive(Clone)]
struct Target {
    key: String,
    current: Option<String>,
    previous: Option<String>,
}

enum Progress {
    Waiting,
    Running(String),
    Exited,
    Gone,
}

impl Target {
    fn new(store: &Store, key: &str) -> Result<Self> {
        let before = store.current_run(key)?;
        Ok(Self {
            key: key.to_owned(),
            current: match &before {
                Some((run, None)) => Some(run.clone()),
                _ => None,
            },
            previous: before.map(|(run, _)| run),
        })
    }

    fn progress(&self, store: &Store) -> Progress {
        match store.current_run(&self.key) {
            Err(_) => Progress::Gone,
            Ok(Some((run, code)))
                if self
                    .current
                    .as_ref()
                    .map_or(Some(&run) != self.previous.as_ref(), |c| *c == run) =>
            {
                if code.is_some() {
                    Progress::Exited
                } else {
                    Progress::Running(run)
                }
            }
            Ok(_) => Progress::Waiting,
        }
    }
}

/// `POST /containers/{id}/attach`
fn attach(root: &Path, reference: &str, query: &Query) -> Result<Outcome> {
    let wants = |name| truthy(query.get(name));
    let (stdin, stdout, stderr) = (wants("stdin"), wants("stdout"), wants("stderr"));
    let (stream, replay) = (wants("stream"), wants("logs"));
    let keys = detach_keys(query.get("detachKeys").unwrap_or("ctrl-p,ctrl-q"))
        .map_err(|e| ApiError::new(400, e.to_string()))?;
    let store = store(root);
    let container = find_container(&store, reference)?;
    let tty = has_terminal(&store, &container)?;
    let bundle = store.bundle(&container.key)?;
    let mut follower = match replay {
        true => Follower::open(&bundle)?.map_or_else(|| Follower::at_end(&bundle), Ok)?,
        false => Follower::at_end(&bundle)?,
    };
    let target = Target::new(&store, &container.key)?;
    let wanted = move |stream: u8| if stream == 2 { stderr } else { stdout };
    Ok(Outcome::Hijack {
        content_type: if tty { RAW } else { MULTIPLEXED },
        run: Box::new(move |input, mut socket| {
            let detached = Arc::new(AtomicBool::new(false));
            if stdin && stream {
                let (store, target, detached) = (store.clone(), target.clone(), detached.clone());
                let socket = socket.try_clone();
                thread::spawn(move || {
                    if let Ok(true) = send_input(&store, &target, input, &keys) {
                        detached.store(true, Ordering::SeqCst);
                        if let Ok(socket) = socket {
                            let _ = socket.shutdown(Shutdown::Both);
                        }
                    }
                });
            }
            let _ = send_output(
                &store,
                &target,
                &mut follower,
                &mut socket,
                tty,
                stream,
                &wanted,
                &detached,
            );
            let _ = socket.shutdown(Shutdown::Both);
        }),
    })
}

/// Copies the workload's output to the client until it exits, or only the
/// replay when the client does not stream.
#[allow(clippy::too_many_arguments)]
fn send_output(
    store: &Store,
    target: &Target,
    follower: &mut Follower,
    out: &mut UnixStream,
    tty: bool,
    stream: bool,
    wanted: &dyn Fn(u8) -> bool,
    detached: &AtomicBool,
) -> io::Result<()> {
    let copy = |follower: &mut Follower, out: &mut UnixStream| -> io::Result<()> {
        for (stream, bytes) in drain(follower)? {
            if wanted(stream) {
                emit(out, tty, stream, &bytes)?;
            }
        }
        out.flush()
    };
    copy(follower, out)?;
    while stream && !detached.load(Ordering::SeqCst) {
        let finished = matches!(target.progress(store), Progress::Exited | Progress::Gone);
        if finished {
            // Let the monitor write what the workload printed last.
            thread::sleep(POLL);
        }
        copy(follower, out)?;
        if finished {
            break;
        }
        thread::sleep(ATTACH_POLL);
    }
    Ok(())
}

/// Copies the client's input to the workload, watching for the detach keys.
/// True when the client detached.
fn send_input(
    store: &Store,
    target: &Target,
    mut input: Box<dyn Read + Send>,
    keys: &[u8],
) -> Result<bool> {
    let run = loop {
        match target.progress(store) {
            Progress::Running(run) => break run,
            Progress::Waiting => thread::sleep(ATTACH_POLL),
            Progress::Exited | Progress::Gone => return Ok(false),
        }
    };
    let Some(fifo) = open_input(store, target, &run)? else {
        // The workload does not read input; drop what the client sends.
        io::copy(&mut input, &mut io::sink())?;
        return Ok(false);
    };
    // Docker applies the detach keys to any attached input, terminal or not.
    let detached = forward_from(input, &fifo, keys)?;
    if !detached && store.stdin_once(&target.key)? {
        store.close_run_input(&target.key, &run)?;
    }
    Ok(detached)
}

/// Opens a run's input, or None when the workload does not read input. A run
/// is current before its input exists and has a reader, so wait for that.
fn open_input(store: &Store, target: &Target, run: &str) -> Result<Option<File>> {
    let record = store.bundle(&target.key)?.join("container.json");
    loop {
        if let Some(path) = store.run_input(&target.key, run)? {
            let opened = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path);
            match opened {
                Ok(fifo) => {
                    if unsafe { libc::fcntl(fifo.as_raw_fd(), libc::F_SETFL, 0) } < 0 {
                        return Err(io::Error::last_os_error().into());
                    }
                    return Ok(Some(fifo));
                }
                Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
                Err(error) => return Err(error.into()),
            }
        } else if crate::store::read_json::<serde_json::Value>(&record)?["interactive"] != true {
            return Ok(None);
        }
        if !matches!(target.progress(store), Progress::Running(_)) {
            return Ok(None);
        }
        thread::sleep(ATTACH_POLL);
    }
}

/// `POST /containers/{id}/wait`. Docker sends the response head at once,
/// so a client knows the wait is in place before it starts the container.
fn wait(root: &Path, reference: &str, query: &Query) -> Result<Outcome> {
    let condition = query.get("condition").unwrap_or("not-running").to_owned();
    if !matches!(
        condition.as_str(),
        "" | "not-running" | "next-exit" | "removed"
    ) {
        return Err(ApiError::new(400, format!("invalid condition: {condition:?}")).into());
    }
    let store = store(root);
    let container = find_container(&store, reference)?;
    let (key, id) = (container.key.clone(), container.id.clone());
    let started = store.current_run(&key)?.is_some();
    let is_running = running(&store, &key);
    let next = (condition == "next-exit")
        .then(|| Target::new(&store, &key))
        .transpose()?;
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            let code = match (condition.as_str(), next) {
                ("removed", _) => Ok(wait_removed(&store, &id)),
                (_, Some(target)) => Ok(wait_target(&store, &target, &id)),
                _ if !started && !is_running => Ok(0),
                _ => store.wait_exit(&id),
            };
            let body = match code {
                Ok(code) => serde_json::json!({ "StatusCode": code }),
                Err(error) => serde_json::json!({
                    "StatusCode": -1,
                    "Error": { "Message": format!("{error:#}") },
                }),
            };
            serde_json::to_writer(&mut *out, &body)?;
            out.write_all(b"\n")?;
            out.flush()
        }),
    })
}

/// Waits for the target execution to exit, or for the container's removal.
fn wait_target(store: &Store, target: &Target, id: &str) -> i32 {
    loop {
        match target.progress(store) {
            Progress::Exited => {
                if let Ok(Some((_, Some(code)))) = store.current_run(&target.key) {
                    return code;
                }
            }
            Progress::Gone => return store.removed_exit(id).unwrap_or(0),
            _ => {}
        }
        thread::sleep(ATTACH_POLL);
    }
}

/// Waits for the container to be removed and reports its last exit code.
fn wait_removed(store: &Store, id: &str) -> i32 {
    while store.resolve_container(id).is_ok() {
        thread::sleep(ATTACH_POLL);
    }
    store.removed_exit(id).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_lines() {
        let chunks = vec![
            (1, b"a\nb".to_vec()),
            (2, b"c\n".to_vec()),
            (1, b"d\n".to_vec()),
        ];
        assert_eq!(
            tail(chunks.clone(), 2),
            vec![(2, b"c\n".to_vec()), (1, b"d\n".to_vec())]
        );
        assert_eq!(tail(chunks.clone(), 0), vec![]);
        assert_eq!(tail(chunks, 9).len(), 4);
    }

    #[test]
    fn frames_unless_on_a_terminal() {
        let mut out = Vec::new();
        emit(&mut out, false, 2, b"hi").unwrap();
        assert_eq!(out, [2, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']);
        let mut raw = Vec::new();
        emit(&mut raw, true, 2, b"hi").unwrap();
        assert_eq!(raw, b"hi");
    }

    /// A run is current a moment before its input exists. A client that
    /// attaches in between must not take it for one without input.
    #[test]
    fn waits_for_the_input_of_a_run_that_is_starting() {
        use std::os::unix::ffi::OsStrExt;
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("containers/web");
        let run = bundle.join("executions/run-1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(bundle.join("current-execution"), "run-1").unwrap();
        let store = Store {
            root: root.path().to_owned(),
        };
        let target = Target::new(&store, "web").unwrap();
        let record = |interactive: bool| {
            let json = serde_json::json!({ "interactive": interactive });
            std::fs::write(bundle.join("container.json"), json.to_string()).unwrap();
        };
        record(false);
        assert!(open_input(&store, &target, "run-1").unwrap().is_none());

        record(true);
        let path = run.join("stdin");
        let starting = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            // The reader comes a moment after the FIFO.
            thread::sleep(Duration::from_millis(100));
            let mut options = OpenOptions::new();
            options.read(true).write(true).open(path).unwrap()
        });
        assert!(open_input(&store, &target, "run-1").unwrap().is_some());
        drop(starting.join().unwrap());

        // A run that failed to start ends the wait.
        std::fs::remove_file(run.join("stdin")).unwrap();
        std::fs::write(run.join("exit-code"), "125").unwrap();
        assert!(open_input(&store, &target, "run-1").unwrap().is_none());
    }
}

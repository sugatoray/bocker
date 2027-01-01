//! Exec instances (slice E4): `POST /containers/{id}/exec`, then
//! `POST /exec/{id}/start`, `GET /exec/{id}/json` and `POST /exec/{id}/resize`.
//! Instances live in the service's memory, as Docker keeps them in the
//! daemon's.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;

use anyhow::{Context, Result};
use serde_json::json;

use super::read::store;
use super::stream::{MULTIPLEXED, RAW, emit, find_container};
use super::write::{bad, conflict, parse_body, strings};
use super::{ApiError, Outcome, Query, Reply};
use crate::bridge::http::Request;
use crate::containers::{ExecEvent, ExecFiles, ExecSpec};
use crate::store::Store;

struct Exec {
    container_id: String,
    key: String,
    spec: ExecSpec,
    stdin: bool,
    stdout: bool,
    stderr: bool,
    detach_keys: String,
    started: bool,
    running: bool,
    exit_code: Option<i32>,
    pid: u32,
    terminal: Option<Arc<File>>,
}

static EXECS: LazyLock<Mutex<HashMap<String, Exec>>> = LazyLock::new(Default::default);

fn execs() -> std::sync::MutexGuard<'static, HashMap<String, Exec>> {
    EXECS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn no_such_exec(id: &str) -> anyhow::Error {
    ApiError::new(404, format!("No such exec instance: {id}")).into()
}

/// Routes exec endpoints, or None for the others.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    request: &Request,
    root: &Path,
) -> Option<Result<Outcome>> {
    if let Some(container) = path
        .strip_prefix("/containers/")
        .and_then(|rest| rest.strip_suffix("/exec"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
        && method == "POST"
    {
        let container = super::percent_decode(container);
        return Some(create(root, &container, &request.body).map(Outcome::from));
    }
    let (id, action) = path
        .strip_prefix("/exec/")
        .and_then(|rest| rest.split_once('/'))?;
    let id = super::percent_decode(id);
    match (method, action) {
        ("POST", "start") => Some(start(root, &id, &request.body)),
        ("GET", "json") => Some(inspect(&id).map(Outcome::from)),
        ("POST", "resize") => Some(resize(&id, query).map(Outcome::from)),
        _ => None,
    }
}

/// `POST /containers/{id}/exec`
fn create(root: &Path, reference: &str, body: &[u8]) -> Result<Reply> {
    let body = parse_body(body)?;
    let store = store(root);
    let container = find_container(&store, reference)?;
    match store.state(&container.key)?["status"].as_str() {
        Some("running") => {}
        Some("paused") => {
            return Err(conflict(format!(
                "Container {} is paused, unpause the container before exec",
                container.id
            )));
        }
        _ => {
            return Err(conflict(format!(
                "Container {} is not running",
                container.id
            )));
        }
    }
    let args = strings(&body["Cmd"]);
    if args.is_empty() {
        return Err(bad("No exec command specified"));
    }
    let text = |field: &str| {
        body[field]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    if let Some(keys) = text("DetachKeys") {
        crate::containers::detach_keys(&keys).map_err(|e| bad(e.to_string()))?;
    }
    let flag = |field: &str| body[field].as_bool() == Some(true);
    let spec = ExecSpec {
        args,
        tty: flag("Tty"),
        user: text("User"),
        env: strings(&body["Env"]),
        workdir: text("WorkingDir"),
        privileged: flag("Privileged"),
    };
    let id = crate::containers::identity::new_id()?;
    store.exec_event(&container.key, &id, ExecEvent::Create(&spec.args));
    execs().insert(
        id.clone(),
        Exec {
            container_id: container.id.clone(),
            key: container.key.clone(),
            spec,
            stdin: flag("AttachStdin"),
            stdout: flag("AttachStdout"),
            stderr: flag("AttachStderr"),
            detach_keys: text("DetachKeys").unwrap_or_default(),
            started: false,
            running: false,
            exit_code: None,
            pid: 0,
            terminal: None,
        },
    );
    Ok(Reply::json(201, json!({ "Id": id })))
}

/// `GET /exec/{id}/json`
fn inspect(id: &str) -> Result<Reply> {
    let execs = execs();
    let exec = execs.get(id).ok_or_else(|| no_such_exec(id))?;
    Ok(Reply::json(
        200,
        json!({
            "ID": id,
            "Running": exec.running,
            "ExitCode": exec.exit_code.unwrap_or(0),
            "ProcessConfig": {
                "tty": exec.spec.tty,
                "entrypoint": exec.spec.args[0],
                "arguments": exec.spec.args[1..],
                "privileged": exec.spec.privileged,
                "user": exec.spec.user.clone().unwrap_or_default(),
            },
            "OpenStdin": exec.stdin,
            "OpenStderr": exec.stderr,
            "OpenStdout": exec.stdout,
            "CanRemove": false,
            "ContainerID": exec.container_id,
            "DetachKeys": exec.detach_keys,
            "Pid": exec.pid,
        }),
    ))
}

/// `POST /exec/{id}/resize`
fn resize(id: &str, query: &Query) -> Result<Reply> {
    let size = |key| {
        query
            .get(key)
            .unwrap_or("0")
            .parse::<u16>()
            .map_err(|_| bad(format!("invalid {key}: {:?}", query.get(key))))
    };
    let (rows, columns) = (size("h")?, size("w")?);
    let execs = execs();
    let exec = execs.get(id).ok_or_else(|| no_such_exec(id))?;
    if !exec.running {
        return Err(conflict(format!("Exec {id} is not running")));
    }
    if let Some(terminal) = &exec.terminal {
        let window = libc::winsize {
            ws_row: rows,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &window) };
    }
    Ok(Reply {
        status: 200,
        ..super::write::no_content()
    })
}

/// Marks an exec instance started, or says why it cannot start.
fn claim(store: &Store, id: &str) -> Result<(String, ExecSpec, [bool; 3])> {
    let mut execs = execs();
    let exec = execs.get_mut(id).ok_or_else(|| no_such_exec(id))?;
    if exec.running {
        return Err(conflict(format!("Exec {id} is already running")));
    }
    if exec.started {
        return Err(conflict(format!("Exec {id} has already run")));
    }
    if !super::stream::running(store, &exec.key) {
        return Err(conflict(format!(
            "Container {} is not running",
            exec.container_id
        )));
    }
    exec.started = true;
    exec.running = true;
    Ok((
        exec.key.clone(),
        exec.spec.clone(),
        [exec.stdin, exec.stdout, exec.stderr],
    ))
}

fn finish(id: &str, code: i32) {
    if let Some(exec) = execs().get_mut(id) {
        exec.running = false;
        exec.exit_code = Some(code);
        exec.terminal = None;
    }
}

/// `POST /exec/{id}/start`
fn start(root: &Path, id: &str, body: &[u8]) -> Result<Outcome> {
    let body = parse_body(body)?;
    let store = store(root);
    let (key, spec, [stdin, stdout, stderr]) = claim(&store, id)?;
    store.exec_event(&key, id, ExecEvent::Start(&spec.args));
    let launch = |configure: &dyn Fn(&mut Command) -> Result<()>| -> Result<(Child, ExecFiles)> {
        let (mut command, files) = store.exec_command(&key, &spec)?;
        configure(&mut command)?;
        let child = command.spawn().context("start the runtime")?;
        Ok((child, files))
    };
    if body["Detach"].as_bool() == Some(true) {
        let launched = launch(&|command| {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            Ok(())
        });
        let (mut child, files) = match launched {
            Ok(launched) => launched,
            Err(error) => {
                finish(id, 126);
                return Err(error);
            }
        };
        set_pid(id, child.id(), None);
        let id = id.to_owned();
        thread::spawn(move || {
            let code = child.wait().map(crate::status_code).unwrap_or(126);
            let code = files.failure(code).map_or(code, |failure| failure.code);
            store.exec_event(&key, &id, ExecEvent::Die(code));
            finish(&id, code);
        });
        return Ok(Reply {
            status: 200,
            ..super::write::no_content()
        }
        .into());
    }
    let tty = spec.tty;
    let launched = if tty {
        terminal().and_then(|(master, slave)| {
            let (child, files) = launch(&|command| {
                command
                    .stdin(Stdio::from(slave.try_clone()?))
                    .stdout(Stdio::from(slave.try_clone()?))
                    .stderr(Stdio::from(slave.try_clone()?));
                // The command leads a session with the terminal as its own.
                unsafe {
                    command.pre_exec(|| {
                        if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
                Ok(())
            })?;
            drop(slave);
            Ok((child, files, Some(Arc::new(File::from(master)))))
        })
    } else {
        launch(&|command| {
            let pipe = |wanted: bool| {
                if wanted {
                    Stdio::piped()
                } else {
                    Stdio::null()
                }
            };
            command
                .stdin(pipe(stdin))
                .stdout(pipe(stdout))
                .stderr(pipe(stderr));
            Ok(())
        })
        .map(|(child, files)| (child, files, None))
    };
    let (mut child, files, terminal) = match launched {
        Ok(launched) => launched,
        Err(error) => {
            finish(id, 126);
            return Err(error);
        }
    };
    set_pid(id, child.id(), terminal.clone());
    let id = id.to_owned();
    Ok(Outcome::Hijack {
        content_type: if tty { RAW } else { MULTIPLEXED },
        run: Box::new(move |mut input, socket| {
            let writer = Arc::new(Mutex::new(socket.try_clone()));
            let mut pumps = Vec::new();
            let mut pump = |source: Box<dyn Read + Send>, stream: u8| {
                let writer = writer.clone();
                pumps.push(thread::spawn(move || {
                    copy_out(source, &writer, tty, stream)
                }));
            };
            match &terminal {
                Some(master) => {
                    if let Ok(reader) = master.try_clone() {
                        pump(Box::new(reader), 1);
                    }
                }
                None => {
                    if let Some(out) = child.stdout.take() {
                        pump(Box::new(out), 1);
                    }
                    if let Some(err) = child.stderr.take() {
                        pump(Box::new(err), 2);
                    }
                }
            }
            let sink: Option<Box<dyn Write + Send>> = match (&terminal, child.stdin.take()) {
                (Some(master), _) if stdin => master.try_clone().ok().map(|f| Box::new(f) as _),
                (None, Some(pipe)) => Some(Box::new(pipe)),
                _ => None,
            };
            if let Some(mut sink) = sink {
                thread::spawn(move || {
                    let _ = io::copy(&mut input, &mut sink);
                });
            }
            drop(terminal);
            let code = child.wait().map(crate::status_code).unwrap_or(126);
            for pump in pumps {
                let _ = pump.join();
            }
            let failure = files.failure(code);
            let code = failure.as_ref().map_or(code, |failure| failure.code);
            if let Some(failure) = failure {
                let message = io::Cursor::new(format!("exec failed: {failure}\r\n"));
                copy_out(Box::new(message), &writer, tty, 2);
            }
            store.exec_event(&key, &id, ExecEvent::Die(code));
            finish(&id, code);
            let _ = socket.shutdown(Shutdown::Both);
        }),
    })
}

fn set_pid(id: &str, pid: u32, terminal: Option<Arc<File>>) {
    if let Some(exec) = execs().get_mut(id) {
        exec.pid = pid;
        exec.terminal = terminal;
    }
}

/// Copies one output of the command to the client until it ends.
fn copy_out(
    mut source: Box<dyn Read + Send>,
    writer: &Mutex<io::Result<UnixStream>>,
    tty: bool,
    stream: u8,
) {
    let mut buffer = [0; 8192];
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(count) => count,
        };
        let mut writer = writer.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(out) = writer.as_mut() else { return };
        if emit(out, tty, stream, &buffer[..count]).is_err() {
            return;
        }
    }
}

/// A new terminal: the master for Bocker, the slave for the command.
fn terminal() -> Result<(OwnedFd, OwnedFd)> {
    let (mut master, mut slave) = (0, 0);
    if unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error()).context("open a terminal");
    }
    for fd in [master, slave] {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) })
}

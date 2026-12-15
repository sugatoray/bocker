//! `bocker buildkit serve`: BuildKit on demand. buildx dials BuildKit's
//! socket itself, so the Engine API's socket activation can't start
//! BuildKit. `serve` listens on BuildKit's socket instead (its own, or one
//! systemd passes), starts rootless `buildkitd` on a socket in the store on
//! the first connection, and relays each connection's bytes both ways
//! (BuildKit's gRPC passes through unchanged). With `--idle-timeout` it
//! stops `buildkitd` and exits once no connection has been open that long;
//! SIGTERM and SIGINT stop `buildkitd` too. A connection that sends nothing
//! (a probe) starts nothing. Design: docs/design/buildkit.md.

use crate::buildkit::{Place, launch, register, terminate};
use crate::engine_api::{Activity, activated_listener, bind, humantime_like, idle_timeout};
use anyhow::{Result, bail};
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// The `buildkitd` behind the front socket, started on demand.
struct Backend {
    place: Place,
    socket: PathBuf,
    child: Mutex<Option<Child>>,
}

impl Backend {
    /// Starts `buildkitd` unless it is already serving.
    fn ensure(&self) -> Result<()> {
        let mut slot = self.child.lock().unwrap();
        if let Some(child) = slot.as_mut() {
            if child.try_wait()?.is_none() {
                if UnixStream::connect(&self.socket).is_ok() {
                    return Ok(());
                }
                terminate(child.id() as i32);
                let _ = child.wait();
            }
            *slot = None;
        }
        self.place.clear(&self.socket);
        let child = launch(&self.place, &self.socket)?;
        eprintln!(
            "bocker: started buildkitd (PID {}) at unix://{}",
            child.id(),
            self.socket.display()
        );
        *slot = Some(child);
        Ok(())
    }

    fn stop(&self) {
        let mut slot = self.child.lock().unwrap();
        if let Some(mut child) = slot.take() {
            terminate(child.id() as i32);
            let _ = child.wait();
            self.place.clear(&self.socket);
        }
    }
}

/// Copies both ways until the backend is done, then hangs up on the client.
pub(crate) fn relay(client: UnixStream, backend: UnixStream) {
    let (Ok(mut client_in), Ok(mut backend_out)) = (client.try_clone(), backend.try_clone()) else {
        return;
    };
    let upstream = thread::spawn(move || {
        let _ = std::io::copy(&mut client_in, &mut backend_out);
        let _ = backend_out.shutdown(Shutdown::Write);
    });
    let (mut backend_in, mut client_out) = (backend, client);
    let _ = std::io::copy(&mut backend_in, &mut client_out);
    // Ends the upstream copy too if the client is still sending.
    let _ = client_out.shutdown(Shutdown::Both);
    let _ = upstream.join();
}

/// Blocks SIGTERM and SIGINT in every thread, then waits for them in one.
fn on_stop_signal(then: impl FnOnce() + Send + 'static) {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        thread::spawn(move || {
            let mut signal = 0;
            libc::sigwait(&set, &mut signal);
            then();
        });
    }
}

pub fn serve(idle: Option<&str>) -> Result<()> {
    let idle = idle.map(idle_timeout).transpose()?;
    let place = Place::open()?;
    let (listener, socket, owned) = match activated_listener() {
        Some(listener) => {
            let socket = listener
                .local_addr()
                .ok()
                .and_then(|address| address.as_pathname().map(Path::to_path_buf))
                .ok_or_else(|| {
                    anyhow::anyhow!("the socket systemd passed is not a Unix socket with a path")
                })?;
            (listener, socket, false)
        }
        None => {
            if let Some(front) = place.front() {
                bail!(
                    "bocker buildkit serve (PID {}) already serves unix://{}",
                    front.pid,
                    front.socket.display()
                );
            }
            if let Some(running) = place.running().filter(|r| r.socket == place.socket) {
                bail!(
                    "BuildKit is running (PID {}) from bocker buildkit start; stop it first: bocker buildkit stop",
                    running.pid
                );
            }
            (bind(&place.socket)?, place.socket.clone(), true)
        }
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&place.dir)?;
    fs::write(
        place.front_record(),
        serde_json::to_vec_pretty(&json!({ "pid": std::process::id(), "socket": socket }))?,
    )?;
    eprintln!(
        "bocker: BuildKit starts on demand at unix://{}{}",
        socket.display(),
        if owned { "" } else { " (socket activation)" }
    );
    let backend = Arc::new(Backend {
        socket: place.dir.join("daemon.sock"),
        place: Place::open()?,
        child: Mutex::new(None),
    });
    let front_record = place.front_record();
    let finish = {
        let backend = backend.clone();
        let socket = socket.clone();
        move |why: String| {
            backend.stop();
            if owned {
                let _ = fs::remove_file(&socket);
            }
            let _ = fs::remove_file(&front_record);
            eprintln!("bocker: {why}");
            std::process::exit(0);
        }
    };
    {
        let finish = finish.clone();
        on_stop_signal(move || finish("stopped buildkitd and exiting".into()));
    }
    // Under socket activation the units' installer registers the builder.
    if owned {
        let socket = socket.clone();
        thread::spawn(move || {
            if let Err(error) = register(&socket) {
                eprintln!("bocker: note: {error:#}");
            }
        });
    }
    let activity = Arc::new(Activity::new());
    if let Some(limit) = idle {
        let activity = activity.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(200));
                if activity.idle().is_some_and(|quiet| quiet >= limit) {
                    finish(format!(
                        "no BuildKit connections for {}; stopped buildkitd and exiting",
                        humantime_like(limit)
                    ));
                }
            }
        });
    }
    for client in listener.incoming() {
        let Ok(client) = client else { continue };
        activity.opened();
        let (activity, backend) = (activity.clone(), backend.clone());
        thread::spawn(move || {
            // Start buildkitd only for a client that sends something, not for
            // probes that connect and leave (start, info, systemd's own).
            let mut first = vec![0; 64 * 1024];
            let read = (&client).read(&mut first).unwrap_or(0);
            if read == 0 {
                activity.closed();
                return;
            }
            first.truncate(read);
            match backend.ensure() {
                Err(error) => eprintln!("bocker: could not start buildkitd: {error:#}"),
                Ok(()) => match UnixStream::connect(&backend.socket) {
                    Ok(mut upstream) => {
                        if upstream.write_all(&first).is_ok() {
                            relay(client, upstream);
                        }
                    }
                    Err(error) => eprintln!(
                        "bocker: could not reach buildkitd at {}: {error}",
                        backend.socket.display()
                    ),
                },
            }
            activity.closed();
        });
    }
    Ok(())
}

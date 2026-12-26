//! `bocker buildkit serve`: BuildKit on demand. buildx dials BuildKit's
//! socket itself, so the Engine API's socket activation can't start
//! BuildKit. `serve` listens on BuildKit's socket instead (its own, or one
//! systemd passes), starts rootless `buildkitd` on a socket in the store on
//! the first connection, and relays each connection's bytes both ways
//! (BuildKit's gRPC passes through unchanged). With `--idle-timeout` it
//! stops `buildkitd` and exits once no connection has been open that long;
//! SIGTERM and SIGINT stop `buildkitd` too. A connection that sends nothing
//! (a probe) starts nothing. Design: docs/design/buildkit.md.
//!
//! Through the Bocker VM: in the guest, `-H vsock://:2376` serves there (or
//! `-H unix:///PATH`), registering no builder; on the host, `--forward
//! ADDRESS` (the default with `BOCKER_HOST=vsock://CID:…`) relays each
//! connection to that BuildKit instead of starting one, so `docker build`
//! on the host builds in the guest, and the image loads into the guest's
//! store through the forwarded Engine API.

use crate::bridge::client::Address;
use crate::buildkit::{Place, launch, register, terminate};
use crate::engine_api::{
    Activity, activated_listener, bind, guest_address, humantime_like, idle_timeout, vsock_port,
};
use anyhow::{Context, Result, bail};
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

/// The guest's BuildKit port, as 2375 is its Engine API's.
pub const GUEST_PORT: u32 = 2376;

/// Where the bytes of a client that sent something go.
enum Upstream {
    /// `buildkitd` on this machine, started on demand.
    Local(Arc<Backend>),
    /// BuildKit in the guest.
    Guest(Address),
}

impl Upstream {
    fn connect(&self) -> Result<UnixStream> {
        match self {
            Upstream::Local(backend) => {
                backend.ensure().context("could not start buildkitd")?;
                UnixStream::connect(&backend.socket).with_context(|| {
                    format!("could not reach buildkitd at {}", backend.socket.display())
                })
            }
            Upstream::Guest(address) => address
                .connect()
                .with_context(|| format!("could not reach BuildKit at {address}")),
        }
    }

    fn stop(&self) {
        if let Upstream::Local(backend) = self {
            backend.stop();
        }
    }

    /// How an exit ends: "stopped buildkitd and exiting" or "exiting".
    fn exiting(&self) -> &'static str {
        match self {
            Upstream::Local(_) => "stopped buildkitd and exiting",
            Upstream::Guest(_) => "exiting",
        }
    }
}

type Accept = Box<dyn Fn() -> std::io::Result<UnixStream> + Send>;

pub fn serve(idle: Option<&str>, host: Option<&str>, forward: Option<&str>) -> Result<()> {
    let idle = idle.map(idle_timeout).transpose()?;
    let forward = guest_address(forward, GUEST_PORT, "BuildKit")?;
    let port = vsock_port(host)?;
    let host_socket = match (host, port) {
        (Some(host), None) => match host.strip_prefix("unix://") {
            Some(path) if path.starts_with('/') => Some(PathBuf::from(path)),
            _ => bail!("--host must be unix:///PATH or vsock://:PORT, not {host:?}"),
        },
        _ => None,
    };
    // A guest that isn't up is an error now, not a dead builder later. A
    // connection that sends nothing starts nothing there.
    if let Some(address) = &forward {
        address
            .connect()
            .map_err(|error| anyhow::anyhow!("BuildKit at {address} doesn't answer: {error}"))?;
    }
    let place = Place::open()?;
    // (accept, socket, owned, register, where)
    let (accept, socket, owned, register_builder, at): (
        Accept,
        Option<PathBuf>,
        bool,
        bool,
        String,
    ) = match (activated_listener(), port, host_socket) {
        (Some(listener), _, _) => {
            let socket = listener
                .local_addr()
                .ok()
                .and_then(|address| address.as_pathname().map(Path::to_path_buf))
                .context("the socket systemd passed is not a Unix socket with a path")?;
            let at = format!("at unix://{} (socket activation)", socket.display());
            // Under socket activation the units' installer registers the builder.
            (
                Box::new(move || listener.accept().map(|(stream, _)| stream)),
                Some(socket),
                false,
                false,
                at,
            )
        }
        (None, Some(port), _) => {
            let listener = crate::bridge::agent::Listener::bind(&format!("vsock:{port}"))?;
            (
                Box::new(move || listener.accept()),
                None,
                false,
                false,
                format!("on vsock port {port}"),
            )
        }
        (None, None, Some(socket)) => {
            let listener = bind(&socket)?;
            let at = format!("at unix://{}", socket.display());
            (
                Box::new(move || listener.accept().map(|(stream, _)| stream)),
                Some(socket),
                true,
                false,
                at,
            )
        }
        (None, None, None) => {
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
            let listener = bind(&place.socket)?;
            (
                Box::new(move || listener.accept().map(|(stream, _)| stream)),
                Some(place.socket.clone()),
                true,
                true,
                format!("at unix://{}", place.socket.display()),
            )
        }
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&place.dir)?;
    // `start` and `info` look for the serve on BuildKit's own socket.
    let front_record = (host.is_none()).then(|| place.front_record());
    if let (Some(record), Some(socket)) = (&front_record, &socket) {
        fs::write(
            record,
            serde_json::to_vec_pretty(&json!({ "pid": std::process::id(), "socket": socket }))?,
        )?;
    }
    match &forward {
        Some(address) => {
            eprintln!("bocker: BuildKit starts on demand {at}, forwarded to {address}")
        }
        None => eprintln!("bocker: BuildKit starts on demand {at}"),
    }
    let upstream = Arc::new(match forward {
        Some(address) => Upstream::Guest(address),
        None => Upstream::Local(Arc::new(Backend {
            socket: place.dir.join("daemon.sock"),
            place: Place::open()?,
            child: Mutex::new(None),
        })),
    });
    let finish = {
        let upstream = upstream.clone();
        let socket = socket.clone();
        move |why: String| {
            upstream.stop();
            if let (true, Some(socket)) = (owned, &socket) {
                let _ = fs::remove_file(socket);
            }
            if let Some(record) = &front_record {
                let _ = fs::remove_file(record);
            }
            eprintln!("bocker: {why}");
            std::process::exit(0);
        }
    };
    {
        let finish = finish.clone();
        let why = upstream.exiting().to_string();
        on_stop_signal(move || finish(why));
    }
    if let (true, Some(socket)) = (register_builder, socket.clone()) {
        thread::spawn(move || {
            if let Err(error) = register(&socket) {
                eprintln!("bocker: note: {error:#}");
            }
        });
    }
    let activity = Arc::new(Activity::new());
    if let Some(limit) = idle {
        let activity = activity.clone();
        let exiting = upstream.exiting();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(200));
                if activity.idle().is_some_and(|quiet| quiet >= limit) {
                    finish(format!(
                        "no BuildKit connections for {}; {exiting}",
                        humantime_like(limit)
                    ));
                }
            }
        });
    }
    loop {
        let Ok(client) = accept() else { continue };
        activity.opened();
        let (activity, upstream) = (activity.clone(), upstream.clone());
        thread::spawn(move || {
            // Start buildkitd (or dial the guest) only for a client that
            // sends something, not for probes that connect and leave
            // (start, info, systemd's own).
            let mut first = vec![0; 64 * 1024];
            let read = (&client).read(&mut first).unwrap_or(0);
            if read > 0 {
                first.truncate(read);
                match upstream.connect() {
                    Ok(mut backend) => {
                        if backend.write_all(&first).is_ok() {
                            relay(client, backend);
                        }
                    }
                    Err(error) => eprintln!("bocker: {error:#}"),
                }
            }
            activity.closed();
        });
    }
}

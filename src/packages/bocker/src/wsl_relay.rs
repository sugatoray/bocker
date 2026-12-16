//! The guest side of Docker tools under WSL. On Windows, each connection to
//! `bocker system service` or `bocker buildkit serve` runs
//! `wsl.exe --exec wsl-relay PORT SHARES`, and the guest script runs
//! `bocker internal-relay engine|buildkit`: this starts the guest's service
//! once, then carries one connection between its standard input and output
//! and the service's socket. No socket crosses the WSL boundary.
//!
//! Engine API connections go through the same forwarder that serves vfkit
//! on the host, here with the Windows shares (`BOCKER_SHARES`), so Windows
//! paths in requests become WSL's `/mnt/c/...` and replies show them as
//! Windows paths again.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;

use crate::bridge::client::{Address, pump};
use crate::bridge::paths::{Shares, Style};
use crate::engine_api::forward;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Service {
    /// The Docker Engine API (vsock port 2375 in the vfkit VM)
    Engine,
    /// BuildKit (vsock port 2376 in the vfkit VM)
    Buildkit,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Service::Engine => "engine",
            Service::Buildkit => "buildkit",
        }
    }

    fn socket(self) -> PathBuf {
        let (variable, default) = match self {
            Service::Engine => ("BOCKER_GUEST_DOCKER_SOCKET", forward::GUEST_DOCKER_SOCKET),
            Service::Buildkit => ("BOCKER_GUEST_BUILDKIT_SOCKET", GUEST_BUILDKIT_SOCKET),
        };
        std::env::var_os(variable)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default))
    }

    /// The arguments that serve this service on `socket`.
    fn command(self, socket: &Path) -> [String; 4] {
        let host = format!("unix://{}", socket.display());
        match self {
            Service::Engine => ["system".into(), "service".into(), "--host".into(), host],
            Service::Buildkit => ["buildkit".into(), "serve".into(), "--host".into(), host],
        }
    }
}

/// Where the WSL guest serves BuildKit.
pub const GUEST_BUILDKIT_SOCKET: &str = "/run/bocker/buildkit.sock";

/// How long a service gets to answer after it starts.
const START_TIMEOUT: Duration = Duration::from_secs(60);

pub fn run(service: Service) -> Result<i32> {
    let socket = service.socket();
    ensure_running(service, &socket)?;
    // Standard output, unbuffered: bytes go out as they come.
    let mut stdout = unsafe { File::from_raw_fd(1) };
    let stream = UnixStream::connect(&socket)
        .with_context(|| format!("connect to {}", socket.display()))?;
    stdout.write_all(&[crate::bridge::client::RELAY_READY])?;
    match service {
        Service::Engine => {
            let shares = std::env::var("BOCKER_SHARES")
                .ok()
                .filter(|spec| !spec.is_empty())
                .map(|spec| parse_shares(&spec))
                .transpose()?;
            let target = forward::Target {
                address: Address::Unix(socket.to_string_lossy().into_owned()),
                shares,
                sockets: forward::docker_sockets(&[]),
                guest_socket: socket.to_string_lossy().into_owned(),
            };
            // The forwarder dials the service itself.
            drop(stream);
            let (near, far) = UnixStream::pair()?;
            let handler = thread::spawn(move || forward::connection(far, &target));
            carry(near, stdout);
            let _ = handler.join();
        }
        Service::Buildkit => carry(stream, stdout),
    }
    Ok(0)
}

/// Windows shares (`C:\=/mnt/c;...`) on Windows, or POSIX ones.
fn parse_shares(spec: &str) -> Result<Shares> {
    Shares::parse(spec, Style::Windows)
        .or_else(|_| Shares::parse(spec, Style::Posix))
        .map_err(anyhow::Error::msg)
}

/// Carries standard input to `stream` and `stream` to `stdout`, passing on
/// the end of input, until the service closes the connection.
fn carry(stream: UnixStream, mut stdout: File) {
    if let Ok(mut writer) = stream.try_clone() {
        thread::spawn(move || {
            let _ = pump(&mut io::stdin().lock(), &mut writer);
            let _ = writer.shutdown(std::net::Shutdown::Write);
        });
    }
    let mut reader = &stream;
    let _ = pump(&mut reader, &mut stdout);
    let _ = stdout.flush();
}

/// Starts the service on `socket` unless it answers, one start at a time,
/// and waits until it answers.
fn ensure_running(service: Service, socket: &Path) -> Result<()> {
    if UnixStream::connect(socket).is_ok() {
        return Ok(());
    }
    let directory = socket.parent().context("the service socket's folder")?;
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(format!("{}.lock", service.name())))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    if UnixStream::connect(socket).is_ok() {
        return Ok(());
    }
    let log_path = directory.join(format!("{}.log", service.name()));
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(service.command(socket))
        .env_remove("BOCKER_SHARES")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // Its own session, so it outlives this connection.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("start the guest's {} service", service.name()))?;
    fs::write(
        directory.join(format!("{}.pid", service.name())),
        child.id().to_string(),
    )?;
    let started = Instant::now();
    while started.elapsed() < START_TIMEOUT {
        if UnixStream::connect(socket).is_ok() {
            // Reaped by init once this relay exits.
            std::mem::forget(child);
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            let log = fs::read_to_string(&log_path).unwrap_or_default();
            let tail: Vec<&str> = log.lines().rev().take(5).collect();
            bail!(
                "the guest's {} service exited ({status}): {}",
                service.name(),
                tail.into_iter().rev().collect::<Vec<_>>().join("\n")
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    bail!(
        "the guest's {} service didn't answer on {} within {}s",
        service.name(),
        socket.display(),
        START_TIMEOUT.as_secs()
    )
}

//! macOS: the guest's listening TCP ports, on the Mac. Docker Desktop makes a
//! published port reachable on the Mac's own address; the Bocker VM publishes
//! it in the guest (Bocker's port relay), so a forwarder beside vfkit asks the
//! guest agent which loopback and wildcard TCP ports listen there, listens on
//! the same address and port on the Mac, and relays each connection through
//! the agent socket (`Dial`). WSL forwards `localhost` itself, so it needs
//! none.
//!
//! The forwarder runs detached (`bocker internal-port-forwarder DIR`), with
//! its PID in `ports.pid`, what it forwards in `ports.json` and its messages
//! in `ports.log`. It exits once vfkit is gone.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::bridge::client::Address;
use crate::bridge::protocol::Frame;

/// How often the forwarder asks the guest what listens.
const POLL: Duration = Duration::from_millis(500);
const COMMAND: &str = "internal-port-forwarder";

/// The forwarder's PID, while it runs.
fn running(directory: &Path) -> Option<i32> {
    let pid: i32 = fs::read_to_string(directory.join("ports.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let ours = fs::read(format!("/proc/{pid}/cmdline"))
        .map(|line| line.split(|b| *b == 0).any(|arg| arg == COMMAND.as_bytes()))
        .unwrap_or(false);
    (super::vfkit::alive(pid) && ours).then_some(pid)
}

/// Starts the forwarder for the VM in `directory`, unless it runs already.
pub fn ensure(directory: &Path) -> Result<()> {
    if running(directory).is_some() {
        return Ok(());
    }
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("ports.log"))?;
    let child = Command::new(std::env::current_exe().context("find the bocker executable")?)
        .arg(COMMAND)
        .arg(directory)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()
        .context("start the port forwarder")?;
    super::write_atomically(directory, "ports.pid", child.id().to_string().as_bytes())?;
    Ok(())
}

/// Stops the forwarder and forgets what it forwarded.
pub fn stop(directory: &Path) {
    if let Some(pid) = running(directory) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let _ = fs::remove_file(directory.join("ports.pid"));
    let _ = fs::remove_file(directory.join("ports.json"));
}

/// The host addresses being forwarded, for `machine status`.
pub fn forwarded(directory: &Path) -> Vec<SocketAddr> {
    if running(directory).is_none() {
        return Vec::new();
    }
    fs::read(directory.join("ports.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Asks the agent which guest addresses to forward.
fn listening(agent: &Address) -> Result<Vec<SocketAddr>> {
    let mut stream = agent.connect().context("reach the guest agent")?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    Frame::Ports.write_to(&mut stream)?;
    match Frame::read_from(&mut stream)? {
        Some(Frame::Listening(addresses)) => Ok(addresses),
        Some(Frame::Error(message)) => bail!("{message}"),
        _ => bail!("the guest agent didn't list its ports"),
    }
}

/// Relays one connection to `address` in the guest.
fn relay(agent: &Address, address: SocketAddr, tcp: std::net::TcpStream) -> Result<()> {
    let mut unix = agent.connect().context("reach the guest agent")?;
    Frame::Dial(address).write_to(&mut unix)?;
    match Frame::read_from(&mut unix)? {
        Some(Frame::Connected) => {}
        Some(Frame::Error(message)) => bail!("{message}"),
        _ => bail!("the guest agent didn't connect"),
    }
    crate::bridge::splice::splice(unix.try_clone()?, unix, tcp);
    Ok(())
}

/// Accepts connections on `listener` until `closed` is set.
fn accept(agent: Address, address: SocketAddr, listener: TcpListener, closed: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    while !closed.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((tcp, _)) => {
                let _ = tcp.set_nonblocking(false);
                let agent = agent.clone();
                thread::spawn(move || {
                    if let Err(error) = relay(&agent, address, tcp) {
                        eprintln!("bocker: can't relay a connection to {address}: {error:#}");
                    }
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// `bocker internal-port-forwarder DIR`: forwards until vfkit is gone.
pub fn run(directory: PathBuf) -> Result<i32> {
    let agent = super::vfkit::agent(&directory);
    let mut open: BTreeMap<SocketAddr, Arc<AtomicBool>> = BTreeMap::new();
    let mut refused = BTreeSet::new();
    let mut last_error = None;
    let mut shown: Option<Vec<SocketAddr>> = None;
    while super::vfkit::running_pid(&directory).is_some() {
        match listening(&agent) {
            Ok(wanted) => {
                last_error = None;
                open.retain(|address, closed| {
                    let keep = wanted.contains(address);
                    if !keep {
                        closed.store(true, Ordering::SeqCst);
                        eprintln!("bocker: stopped forwarding {address}");
                    }
                    keep
                });
                refused.retain(|address| wanted.contains(address));
                for address in wanted {
                    if open.contains_key(&address) {
                        continue;
                    }
                    match TcpListener::bind(address) {
                        Ok(listener) => {
                            refused.remove(&address);
                            eprintln!("bocker: forwarding {address} to the Bocker VM");
                            let closed = Arc::new(AtomicBool::new(false));
                            open.insert(address, closed.clone());
                            let agent = agent.clone();
                            thread::spawn(move || accept(agent, address, listener, closed));
                        }
                        Err(error) => {
                            if refused.insert(address) {
                                eprintln!(
                                    "bocker: can't forward {address} from this computer: {error}"
                                );
                            }
                        }
                    }
                }
                let now: Vec<SocketAddr> = open.keys().copied().collect();
                if shown.as_ref() != Some(&now) {
                    super::write_atomically(&directory, "ports.json", &serde_json::to_vec(&now)?)?;
                    shown = Some(now);
                }
            }
            Err(error) => {
                let message = format!("{error:#}");
                if last_error.as_ref() != Some(&message) {
                    eprintln!("bocker: can't list the Bocker VM's ports: {message}");
                    last_error = Some(message);
                }
            }
        }
        thread::sleep(POLL);
    }
    let _ = fs::remove_file(directory.join("ports.json"));
    Ok(0)
}

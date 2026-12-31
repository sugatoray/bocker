//! macOS: the guest's listening TCP and UDP ports, on the Mac. Docker
//! Desktop makes a published port reachable on the Mac's own address; the
//! Bocker VM publishes it in the guest (Bocker's port relay), so a forwarder
//! beside vfkit asks the guest agent which loopback and wildcard ports listen
//! there, listens on the same address and port on the Mac, and relays each
//! TCP connection through the agent socket (`Dial`). For UDP, each client
//! address on the Mac gets its own agent connection (`DialUdp`), carrying
//! datagrams as frames both ways, closed after `UDP_IDLE` without a datagram
//! from the client, as Docker's own UDP proxy does. WSL forwards `localhost`
//! itself, so it needs none.
//!
//! All of this goes over one agent connection (`bridge/mux.rs`), because a
//! burst of connections can end vfkit's accept loop for good. The forwarder
//! also listens on `relay.sock`, so commands reach the agent the same way.
//!
//! The forwarder runs detached (`bocker internal-port-forwarder DIR`), with
//! its PID in `ports.pid`, what it forwards in `ports.json` and its messages
//! in `ports.log`. It exits once vfkit is gone.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::bridge::mux::Link;
use crate::bridge::protocol::Frame;
use crate::bridge::splice;

/// How often the forwarder asks the guest what listens.
const POLL: Duration = Duration::from_millis(500);
const COMMAND: &str = "internal-port-forwarder";
/// How long a UDP flow lasts without a datagram from its client.
const UDP_IDLE: Duration = Duration::from_secs(90);

/// TCP connections relayed at once. More wait in the listener's queue, so a
/// burst doesn't use up the open files of the guest agent (4096).
const MAX_RELAYS: usize = 400;
/// The Unix socket, beside vfkit's own, that leads to the agent through the
/// forwarder's connection.
pub(super) const RELAY: &str = "relay.sock";
/// How long the agent may send nothing, while the forwarder asks for its
/// ports, before the forwarder opens a new connection.
const SILENCE: Duration = Duration::from_secs(15);

/// A guest port to forward: its address, and whether it is UDP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Port {
    address: SocketAddr,
    udp: bool,
}

impl std::fmt::Display for Port {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.udp {
            write!(f, "{}/udp", self.address)
        } else {
            write!(f, "{}", self.address)
        }
    }
}

/// The forwarder's PID, while it runs.
fn running(directory: &Path) -> Option<i32> {
    let pid: i32 = fs::read_to_string(directory.join("ports.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (pid > 1 && super::vfkit::alive(pid) && owns_forwarder(pid, directory)).then_some(pid)
}

// macOS has no procfs, so ask ps. The executable isn't compared: another
// path to Bocker (a symlink, another Node version) still means this VM's
// forwarder.
#[cfg(target_os = "macos")]
fn owns_forwarder(pid: i32, directory: &Path) -> bool {
    super::vfkit::command_line(pid)
        .is_some_and(|line| line.ends_with(&format!(" {COMMAND} {}", directory.display())))
}

#[cfg(not(target_os = "macos"))]
fn owns_forwarder(pid: i32, directory: &Path) -> bool {
    let Ok(line) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let mut args = line.split(|byte| *byte == 0);
    args.nth(1) == Some(COMMAND.as_bytes())
        && args.next() == Some(directory.as_os_str().as_encoded_bytes())
        && args.next() == Some(&[][..])
        && args.next().is_none()
}

/// Whether the forwarder started in the last seconds, so that it may not
/// listen yet.
pub(super) fn started_lately(directory: &Path) -> bool {
    fs::metadata(directory.join("ports.pid"))
        .and_then(|file| file.modified())
        .is_ok_and(|started| {
            started
                .elapsed()
                .is_ok_and(|age| age < Duration::from_secs(5))
        })
}

/// Starts the forwarder for the VM in `directory`, unless it runs already.
pub fn ensure(directory: &Path) -> Result<()> {
    if running(directory).is_some() {
        return Ok(());
    }
    let program = std::env::current_exe().context("find the bocker executable")?;
    launch(Command::new(program), directory)
}

fn launch(mut command: Command, directory: &Path) -> Result<()> {
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("ports.log"))?;
    let mut child = command
        .arg(COMMAND)
        .arg(directory)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()
        .context("start the port forwarder")?;
    if let Err(error) =
        super::write_atomically(directory, "ports.pid", child.id().to_string().as_bytes())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    // A new process has no command line for some milliseconds. Wait until
    // the next command recognises it, or that command starts a second one.
    // The caller holds the start lock.
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(directory).is_none() && child.try_wait()?.is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Stops the forwarder and forgets what it forwarded.
pub fn stop(directory: &Path) {
    if let Some(pid) = running(directory) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let _ = fs::remove_file(directory.join("ports.pid"));
    let _ = fs::remove_file(directory.join("ports.json"));
    let _ = fs::remove_file(directory.join(RELAY));
}

/// The host addresses being forwarded (`ADDRESS` or `ADDRESS/udp`), for
/// `machine status`.
pub fn forwarded(directory: &Path) -> Vec<String> {
    if running(directory).is_none() {
        return Vec::new();
    }
    fs::read(directory.join("ports.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Asks the agent which guest TCP and UDP ports to forward.
fn listening(agent: &Link) -> Result<Vec<Port>> {
    let mut ports = Vec::new();
    for (request, udp) in [(Frame::Ports, false), (Frame::UdpPorts, true)] {
        let mut stream = agent.connect().context("reach the guest agent")?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        request.write_to(&mut stream)?;
        match Frame::read_from(&mut stream)? {
            Some(Frame::Listening(addresses)) => {
                ports.extend(addresses.into_iter().map(|address| Port { address, udp }))
            }
            Some(Frame::Error(message)) => bail!("{message}"),
            _ => bail!("the guest agent didn't list its ports"),
        }
    }
    Ok(ports)
}

/// Opens a UDP flow to `address` in the guest and sends its replies to
/// `peer` from `socket`, until the agent connection closes.
fn udp_flow(
    agent: &Link,
    address: SocketAddr,
    socket: &UdpSocket,
    peer: SocketAddr,
) -> Result<std::os::unix::net::UnixStream> {
    let mut unix = agent.connect().context("reach the guest agent")?;
    Frame::DialUdp(address).write_to(&mut unix)?;
    match Frame::read_from(&mut unix)? {
        Some(Frame::Connected) => {}
        Some(Frame::Error(message)) => bail!("{message}"),
        _ => bail!("the guest agent didn't open the UDP flow"),
    }
    let mut replies = unix.try_clone()?;
    let socket = socket.try_clone()?;
    thread::spawn(move || {
        while let Ok(Some(Frame::Datagram(data))) = Frame::read_from(&mut replies) {
            let _ = socket.send_to(&data, peer);
        }
    });
    Ok(unix)
}

/// Ends a UDP flow. vfkit doesn't tell the guest that this side closed, so
/// the guest needs a frame that says so.
fn end_flow(flow: &std::os::unix::net::UnixStream) {
    let _ = flow.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = Frame::End.write_to(flow);
    let _ = flow.shutdown(std::net::Shutdown::Both);
}

/// Relays datagrams arriving on `socket` until `closed` is set: each client
/// address gets its own flow, closed after `UDP_IDLE` without a datagram.
fn serve_udp(agent: Arc<Link>, address: SocketAddr, socket: UdpSocket, closed: Arc<AtomicBool>) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
    let mut flows: HashMap<SocketAddr, (std::os::unix::net::UnixStream, Instant)> = HashMap::new();
    let mut buffer = vec![0u8; 65536];
    while !closed.load(Ordering::SeqCst) {
        if let Ok((read, peer)) = socket.recv_from(&mut buffer) {
            if let Entry::Vacant(slot) = flows.entry(peer) {
                match udp_flow(&agent, address, &socket, peer) {
                    Ok(flow) => {
                        slot.insert((flow, Instant::now()));
                    }
                    Err(error) => {
                        eprintln!("bocker: can't relay UDP from {peer} to {address}: {error:#}");
                        continue;
                    }
                }
            }
            if let Some((flow, last)) = flows.get_mut(&peer) {
                *last = Instant::now();
                if Frame::Datagram(buffer[..read].to_vec())
                    .write_to(&*flow)
                    .is_err()
                {
                    flows.remove(&peer);
                }
            }
        }
        flows.retain(|_, (flow, last)| {
            let keep = last.elapsed() < UDP_IDLE;
            if !keep {
                end_flow(flow);
            }
            keep
        });
    }
    for (flow, _) in flows.values() {
        end_flow(flow);
    }
}

/// Relays one connection to `address` in the guest.
fn relay(agent: &Link, address: SocketAddr, tcp: std::net::TcpStream) -> Result<()> {
    let mut unix = agent.connect().context("reach the guest agent")?;
    Frame::Dial(address).write_to(&mut unix)?;
    match Frame::read_from(&mut unix)? {
        Some(Frame::Connected) => {}
        Some(Frame::Error(message)) => bail!("{message}"),
        _ => bail!("the guest agent didn't connect"),
    }
    let reader = splice::Incoming(unix.try_clone()?);
    splice::framed(reader, unix, tcp);
    Ok(())
}

/// Accepts connections on `listener` until `closed` is set.
fn accept(
    agent: Arc<Link>,
    relays: Arc<AtomicUsize>,
    address: SocketAddr,
    listener: TcpListener,
    closed: Arc<AtomicBool>,
) {
    let _ = listener.set_nonblocking(true);
    while !closed.load(Ordering::SeqCst) {
        if relays.load(Ordering::SeqCst) >= MAX_RELAYS {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        match listener.accept() {
            Ok((tcp, _)) => {
                let _ = tcp.set_nonblocking(false);
                let (agent, running) = (agent.clone(), relays.clone());
                relays.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    if let Err(error) = relay(&agent, address, tcp) {
                        eprintln!("bocker: can't relay a connection to {address}: {error:#}");
                    }
                    running.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Lets commands reach the agent through `relay.sock`.
fn serve_relay(directory: &Path, agent: Arc<Link>) -> Result<()> {
    let path = directory.join(RELAY);
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).context("listen for commands")?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    thread::spawn(move || {
        for stream in listener.incoming() {
            let result = stream.and_then(|stream| agent.attach(stream));
            if let Err(error) = result {
                eprintln!("bocker: can't relay a command to the Bocker VM: {error}");
                thread::sleep(Duration::from_millis(10));
            }
        }
    });
    Ok(())
}

/// Allows this process as many open files as the system lets it: each
/// connection takes several, and macOS starts programs with 256.
fn raise_open_files() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            // macOS refuses "unlimited" and more than 10240 (OPEN_MAX).
            let wanted = limit.rlim_max.min(10240);
            if limit.rlim_cur < wanted {
                limit.rlim_cur = wanted;
                libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            }
        }
    }
}

/// `bocker internal-port-forwarder DIR`: forwards until vfkit is gone.
pub fn run(directory: PathBuf) -> Result<i32> {
    raise_open_files();
    let agent = Arc::new(Link::new(super::vfkit::agent(&directory)));
    let relays = Arc::new(AtomicUsize::new(0));
    let mut open: BTreeMap<Port, Arc<AtomicBool>> = BTreeMap::new();
    let mut refused = BTreeSet::new();
    let mut last_error = None;
    let mut shown: Option<Vec<String>> = None;
    let Some(vm_pid) = super::vfkit::running_pid(&directory) else {
        return Ok(0);
    };
    // The ports still work without it, and commands then go to vfkit.
    if let Err(error) = serve_relay(&directory, agent.clone()) {
        eprintln!("bocker: {error:#}");
    }
    // Whose PID it is was checked above; twice a second, a look at the file
    // is enough.
    while super::vfkit::recorded_pid(&directory) == Some(vm_pid) {
        match listening(&agent) {
            Ok(wanted) => {
                last_error = None;
                open.retain(|port, closed| {
                    let keep = wanted.contains(port);
                    if !keep {
                        closed.store(true, Ordering::SeqCst);
                        eprintln!("bocker: stopped forwarding {port}");
                    }
                    keep
                });
                refused.retain(|port| wanted.contains(port));
                for port in wanted {
                    if open.contains_key(&port) {
                        continue;
                    }
                    let closed = Arc::new(AtomicBool::new(false));
                    let (agent, relays) = (agent.clone(), relays.clone());
                    let started = if port.udp {
                        UdpSocket::bind(port.address).map(|socket| {
                            let closed = closed.clone();
                            thread::spawn(move || serve_udp(agent, port.address, socket, closed));
                        })
                    } else {
                        TcpListener::bind(port.address).map(|listener| {
                            let closed = closed.clone();
                            thread::spawn(move || {
                                accept(agent, relays, port.address, listener, closed)
                            });
                        })
                    };
                    match started {
                        Ok(()) => {
                            refused.remove(&port);
                            eprintln!("bocker: forwarding {port} to the Bocker VM");
                            open.insert(port, closed);
                        }
                        Err(error) => {
                            if refused.insert(port) {
                                eprintln!(
                                    "bocker: can't forward {port} from this computer: {error}"
                                );
                            }
                        }
                    }
                }
                let now: Vec<String> = open.keys().map(ToString::to_string).collect();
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
                // The PID may belong to another program by now.
                if super::vfkit::running_pid(&directory) != Some(vm_pid) {
                    break;
                }
                agent.drop_silent(SILENCE);
            }
        }
        thread::sleep(POLL);
    }
    let _ = fs::remove_file(directory.join("ports.json"));
    let _ = fs::remove_file(directory.join(RELAY));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_forwarder_is_recognised_at_once() {
        for _ in 0..100 {
            let temp = tempfile::tempdir().unwrap();
            // A script with the command's name, which stops until it is killed.
            // Don't use `yes`: on macOS it changes its own arguments.
            fs::write(temp.path().join(COMMAND), "kill -STOP $$\n").unwrap();
            let mut command = Command::new("/bin/bash");
            command.current_dir(temp.path());
            launch(command, temp.path()).unwrap();
            let seen = running(temp.path());
            let pid = fs::read_to_string(temp.path().join("ports.pid")).unwrap();
            unsafe {
                libc::kill(pid.parse().unwrap(), libc::SIGKILL);
                libc::waitpid(pid.parse().unwrap(), std::ptr::null_mut(), 0);
            }
            assert!(seen.is_some(), "another command would start a second one");
        }
    }

    #[test]
    fn a_closed_udp_port_ends_its_flows_with_a_frame() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent.sock");
        let agent = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap();
        let closed = Arc::new(AtomicBool::new(false));
        let link = Arc::new(Link::new(crate::bridge::client::Address::Unix(
            path.to_string_lossy().into_owned(),
        )));
        let server = {
            let closed = closed.clone();
            thread::spawn(move || serve_udp(link, port, socket, closed))
        };
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.send_to(b"hello", port).unwrap();
        // The agent of an older VM can't share a connection.
        let (mut refused, _) = agent.accept().unwrap();
        assert_eq!(Frame::read_from(&mut refused).unwrap(), Some(Frame::Mux));
        Frame::Error("unknown frame kind 14".into())
            .write_to(&mut refused)
            .unwrap();
        let (mut flow, _) = agent.accept().unwrap();
        flow.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        assert_eq!(
            Frame::read_from(&mut flow).unwrap(),
            Some(Frame::DialUdp(port))
        );
        Frame::Connected.write_to(&mut flow).unwrap();
        assert_eq!(
            Frame::read_from(&mut flow).unwrap(),
            Some(Frame::Datagram(b"hello".to_vec()))
        );
        closed.store(true, Ordering::SeqCst);
        assert_eq!(Frame::read_from(&mut flow).unwrap(), Some(Frame::End));
        server.join().unwrap();
    }
}

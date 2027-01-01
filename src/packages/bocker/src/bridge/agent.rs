//! `bocker guest-agent`: runs each client's command line in the guest. It
//! listens on vsock in the VM (`vsock:PORT`) or on a Unix socket
//! (`unix:PATH`). Every connection carries one command, which runs as the
//! agent's user, in its own process group, with pipes or with a terminal of
//! the client's size.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{Context, Result, bail};

use super::client::{Address, CLIENT_HOME, CLIENT_VERSION, TERMINAL_INPUT, forwarded};
use super::protocol::{Frame, Hello, Size, VERSION};

/// The only `BOCKER_` variables that a client can send.
const FROM_CLIENT: [&str; 3] = [CLIENT_HOME, CLIENT_VERSION, TERMINAL_INPUT];

/// Where frames to the client go; each frame is flushed as a whole.
type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

fn write_frame(writer: &Writer, frame: &Frame) -> io::Result<()> {
    let mut writer = writer.lock().unwrap();
    frame.write_to(&mut *writer)?;
    writer.flush()
}

pub(crate) enum Listener {
    Unix(UnixListener),
    Vsock(OwnedFd),
}

impl Listener {
    pub(crate) fn bind(address: &str) -> Result<Self> {
        if let Some(path) = address.strip_prefix("unix:") {
            let path = Path::new(path);
            if std::fs::symlink_metadata(path)
                .is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()))
            {
                std::fs::remove_file(path)
                    .with_context(|| format!("remove the old socket {}", path.display()))?;
            }
            let listener = UnixListener::bind(path)
                .with_context(|| format!("listen on {}", path.display()))?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            return Ok(Listener::Unix(listener));
        }
        if let Some(port) = address.strip_prefix("vsock:") {
            let port: u32 = port
                .parse()
                .with_context(|| format!("invalid vsock port {port:?}"))?;
            return vsock_listen(port)
                .map(Listener::Vsock)
                .with_context(|| format!("listen on vsock port {port}"));
        }
        bail!("--listen takes unix:PATH or vsock:PORT, not {address:?}")
    }

    pub(crate) fn accept(&self) -> io::Result<UnixStream> {
        match self {
            Listener::Unix(listener) => listener.accept().map(|(stream, _)| stream),
            Listener::Vsock(socket) => {
                let fd = unsafe {
                    libc::accept4(
                        socket.as_raw_fd(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        libc::SOCK_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) }))
            }
        }
    }
}

fn vsock_listen(port: u32) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut address: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
    address.svm_family = libc::AF_VSOCK as libc::sa_family_t;
    address.svm_cid = libc::VMADDR_CID_ANY;
    address.svm_port = port;
    let size = std::mem::size_of::<libc::sockaddr_vm>() as libc::socklen_t;
    if unsafe { libc::bind(fd, (&address as *const libc::sockaddr_vm).cast(), size) } < 0
        || unsafe { libc::listen(fd, 1024) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
}

/// Allows the agent as many open files as the system lets it, and returns the
/// limit it had, which its commands keep.
fn raise_open_files() -> Option<libc::rlimit> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            return None;
        }
        let raised = libc::rlimit {
            rlim_cur: limit.rlim_max,
            ..limit
        };
        (libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0).then_some(limit)
    }
}

struct Agent {
    /// The limit on open files that commands get.
    open_files: Option<libc::rlimit>,
    program: PathBuf,
    /// Where each service of the guest listens, by its vsock port.
    services: BTreeMap<u32, Address>,
    /// The named pipe through which root in the guest is asked to power it off.
    power: Option<PathBuf>,
    /// Commands from an unshared client directory run here.
    empty: tempfile::TempDir,
}

/// `PORT=ADDRESS`, as `--service` takes it.
fn service(spec: &str) -> Result<(u32, Address)> {
    spec.split_once('=')
        .and_then(|(port, address)| Some((port.parse().ok()?, Address::parse(address).ok()?)))
        .with_context(|| {
            format!("--service takes PORT=unix:///PATH or PORT=vsock://CID:PORT, not {spec:?}")
        })
}

fn agent(exec: Option<PathBuf>, services: &[String], power: Option<PathBuf>) -> Result<Agent> {
    let services = services
        .iter()
        .map(|spec| service(spec))
        .collect::<Result<_>>()?;
    let program = match exec {
        Some(program) => program,
        None => std::env::current_exe().context("find the bocker executable")?,
    };
    let empty = tempfile::Builder::new()
        .prefix("bocker-unshared-")
        .tempdir()?;
    std::fs::set_permissions(empty.path(), std::fs::Permissions::from_mode(0o555))?;
    Ok(Agent {
        open_files: None,
        program,
        services,
        power,
        empty,
    })
}

/// How long a client may take to say what it wants. vfkit doesn't tell the
/// guest that a client left, so without a limit each one that connects and
/// leaves would keep its connection open for good.
const REQUEST_TIMEOUT_MS: i32 = 30_000;

fn sends_something(stream: &UnixStream, timeout_ms: i32) -> bool {
    let mut poll = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut poll, 1, timeout_ms) != 0 }
}

/// Serves until the listener fails.
pub fn serve(
    listen: &str,
    exec: Option<PathBuf>,
    services: &[String],
    power: Option<PathBuf>,
) -> Result<i32> {
    let listener = Listener::bind(listen)?;
    let mut agent = agent(exec, services, power)?;
    agent.open_files = raise_open_files();
    let agent = Arc::new(agent);
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            // One client that left, or too many open files for a moment,
            // must not end the commands that run.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ECONNABORTED | libc::EINTR | libc::EMFILE | libc::ENFILE)
                ) =>
            {
                eprintln!("bocker: accept a connection: {error}");
                thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            Err(error) => return Err(error).context("accept a connection"),
        };
        serve_connection(&agent, stream, true);
    }
}

/// How long the shared connection may be silent. The port forwarder asks for
/// the ports twice a second, and vfkit doesn't tell the guest that it left.
const MUX_SILENCE: std::time::Duration = std::time::Duration::from_secs(300);

/// Serves one connection on its own thread. `can_share` is false for a stream
/// of a shared connection.
fn serve_connection(agent: &Arc<Agent>, stream: UnixStream, can_share: bool) {
    let agent = agent.clone();
    let started = thread::Builder::new().spawn(move || {
        if !sends_something(&stream, REQUEST_TIMEOUT_MS) {
            return;
        }
        let (Ok(reader), Ok(writer)) = (stream.try_clone(), stream.try_clone()) else {
            return;
        };
        let writer: Writer = Arc::new(Mutex::new(Box::new(writer)));
        match agent.handle(reader, &writer, true) {
            Ok(Handled::Done) => {}
            Ok(Handled::Dialed(tcp, reader)) => {
                if let Ok(unix) = stream.try_clone() {
                    super::splice::framed(reader, unix, tcp);
                }
            }
            Ok(Handled::Service(service, reader)) => {
                if let Ok(unix) = stream.try_clone() {
                    super::splice::framed(reader, unix, service);
                }
            }
            Ok(Handled::Datagrams(udp, reader)) => relay_datagrams(udp, reader, &writer),
            Ok(Handled::Shared(reader)) if can_share => {
                let _ = stream.set_read_timeout(Some(MUX_SILENCE));
                if let Ok(connection) = stream.try_clone()
                    && write_frame(&writer, &Frame::Connected).is_ok()
                {
                    super::mux::Mux::new(connection).run(
                        reader,
                        Some(&|stream| serve_connection(&agent, stream, false)),
                    );
                }
            }
            Ok(Handled::Shared(_)) => {
                let message = "a shared connection can't carry another one".to_owned();
                let _ = write_frame(&writer, &Frame::Error(message));
            }
            Err(error) => {
                let _ = write_frame(&writer, &Frame::Error(format!("{error:#}")));
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Both);
    });
    // Too many threads for a moment must not end the commands that run.
    if let Err(error) = started {
        eprintln!("bocker: serve a connection: {error}");
    }
}

/// Serves one command on standard input and output, as wsl.exe connects
/// Bocker on Windows to its WSL distribution. The descriptors are duplicated
/// close-on-exec, so commands and the processes they leave running don't
/// hold the client's pipes open.
pub fn serve_stdio(exec: Option<PathBuf>) -> Result<i32> {
    let duplicate = |fd: i32| -> Result<File> {
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        if copy < 0 {
            return Err(io::Error::last_os_error()).context("use standard input and output");
        }
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(copy) }))
    };
    let (input, output) = (duplicate(0)?, duplicate(1)?);
    // The originals go to /dev/null, so nothing else writes into the frames.
    let null = File::options().read(true).write(true).open("/dev/null")?;
    unsafe {
        libc::dup2(null.as_raw_fd(), 0);
        libc::dup2(null.as_raw_fd(), 1);
    }
    let agent = agent(exec, &[], None)?;
    let writer: Writer = Arc::new(Mutex::new(Box::new(output)));
    if let Err(error) = agent.handle(input, &writer, false) {
        let _ = write_frame(&writer, &Frame::Error(format!("{error:#}")));
    }
    Ok(0)
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

fn signal_group(leader: i32, number: i32, finished: &AtomicBool) {
    if !finished.load(Ordering::SeqCst) {
        unsafe { libc::kill(-leader, number) };
    }
}

fn set_cloexec(fd: i32) {
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
}

fn pump(
    mut source: impl Read + Send + 'static,
    writer: Writer,
    frame: fn(Vec<u8>) -> Frame,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = vec![0; 32 * 1024];
        loop {
            match source.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if write_frame(&writer, &frame(buffer[..n].to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
    })
}

/// Gives `command` its side of the connection for `credentials::adopt`.
fn inherit(command: &mut Command, side: &UnixStream) {
    let fd = side.as_raw_fd();
    command.env(crate::credentials::CHANNEL, fd.to_string());
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
}

/// What a connection asked for, once its first request is answered.
enum Handled<R> {
    Done,
    /// A guest TCP connection, whose bytes travel as frames.
    Dialed(std::net::TcpStream, io::BufReader<R>),
    /// A connection to a service of the guest, carried the same way.
    Service(UnixStream, io::BufReader<R>),
    /// A UDP socket connected to a guest port, whose datagrams travel as
    /// frames on the client's connection.
    Datagrams(std::net::UdpSocket, io::BufReader<R>),
    /// Many connections over this one.
    Shared(io::BufReader<R>),
}

/// Sends each `Datagram` frame from the client to the guest port, and each
/// reply back as a frame, until the client hangs up.
fn relay_datagrams<R: Read>(
    udp: std::net::UdpSocket,
    mut reader: io::BufReader<R>,
    writer: &Writer,
) {
    let done = Arc::new(AtomicBool::new(false));
    let Ok(receiving) = udp.try_clone() else {
        return;
    };
    let _ = receiving.set_read_timeout(Some(std::time::Duration::from_millis(250)));
    let (writer, finished) = (writer.clone(), done.clone());
    let back = thread::spawn(move || {
        let mut buffer = vec![0u8; 65536];
        while !finished.load(Ordering::SeqCst) {
            // Errors include timeouts and the ICMP refusal of a port that
            // closed; the flow lasts until the client ends it.
            if let Ok(read) = receiving.recv(&mut buffer)
                && write_frame(&writer, &Frame::Datagram(buffer[..read].to_vec())).is_err()
            {
                return;
            }
        }
    });
    while let Ok(Some(Frame::Datagram(data))) = Frame::read_from(&mut reader) {
        let _ = udp.send(&data);
    }
    done.store(true, Ordering::SeqCst);
    let _ = back.join();
}

/// The guest's bound, unconnected UDP sockets that the host can forward:
/// those on loopback or on every address, from `/proc/net/udp` and `udp6`.
fn udp_listening() -> Vec<std::net::SocketAddr> {
    let mut addresses: Vec<_> = ["/proc/net/udp", "/proc/net/udp6"]
        .iter()
        .flat_map(|path| parse_udp(&std::fs::read_to_string(path).unwrap_or_default()))
        .filter(|address| address.ip().is_loopback() || address.ip().is_unspecified())
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}

/// Bound UDP sockets with no peer (state `07`, remote address all zeros)
/// in a `/proc/net/udp` or `udp6` table: servers, not clients.
fn parse_udp(table: &str) -> Vec<std::net::SocketAddr> {
    let unconnected = |line: &&str| {
        line.split_whitespace()
            .nth(2)
            .is_some_and(|remote| remote.bytes().all(|b| b == b'0' || b == b':'))
    };
    let lines: Vec<&str> = table
        .lines()
        .take(1)
        .chain(table.lines().skip(1).filter(unconnected))
        .collect();
    parse_sockets(&lines.join("\n"), "07")
}

/// The guest's listening TCP addresses that the host can forward: those on
/// loopback or on every address, from `/proc/net/tcp` and `tcp6`.
fn listening() -> Vec<std::net::SocketAddr> {
    let mut addresses: Vec<_> = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .flat_map(|path| parse_listening(&std::fs::read_to_string(path).unwrap_or_default()))
        .filter(|address| address.ip().is_loopback() || address.ip().is_unspecified())
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}

/// Listening sockets (state `0A`) in a `/proc/net/tcp` or `tcp6` table.
fn parse_listening(table: &str) -> Vec<std::net::SocketAddr> {
    parse_sockets(table, "0A")
}

/// Local addresses of sockets in `state` in a `/proc/net` table. The kernel
/// prints each 32-bit word of the address in the machine's own byte order,
/// and the port in hex.
fn parse_sockets(table: &str, state: &str) -> Vec<std::net::SocketAddr> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.get(3) != Some(&state) {
                return None;
            }
            let (address, port) = fields.get(1)?.split_once(':')?;
            let port = u16::from_str_radix(port, 16).ok()?;
            let words = address
                .as_bytes()
                .chunks(8)
                .map(|word| {
                    u32::from_str_radix(std::str::from_utf8(word).ok()?, 16)
                        .ok()
                        .map(u32::to_ne_bytes)
                })
                .collect::<Option<Vec<_>>>()?;
            let ip: std::net::IpAddr = match words.as_slice() {
                [one] => std::net::Ipv4Addr::from(*one).into(),
                [_, _, _, _] => {
                    let bytes: [u8; 16] = words.concat().try_into().ok()?;
                    std::net::Ipv6Addr::from(bytes).into()
                }
                _ => return None,
            };
            Some(std::net::SocketAddr::new(ip, port))
        })
        .collect()
}

/// The agent isn't root, so the guest's `power` script waits at the other end
/// of this pipe. Without a reader, opening it fails at once.
fn request_power_off(pipe: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut pipe = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(pipe)?;
    pipe.write_all(b"off\n")
}

impl Agent {
    fn handle<R: Read + Send + 'static>(
        &self,
        reader: R,
        writer: &Writer,
        can_dial: bool,
    ) -> Result<Handled<R>> {
        let mut reader = io::BufReader::new(reader);
        let hello = match Frame::read_from(&mut reader)? {
            Some(Frame::Hello(hello)) => hello,
            Some(Frame::Ports) => {
                write_frame(writer, &Frame::Listening(listening()))?;
                return Ok(Handled::Done);
            }
            Some(Frame::Dial(address)) => {
                if !can_dial {
                    bail!("this connection carries only Bocker commands, not ports");
                }
                if !listening().contains(&address) {
                    bail!("nothing in the Bocker VM listens on {address}");
                }
                let target = match address.ip() {
                    std::net::IpAddr::V4(ip) if ip.is_unspecified() => {
                        std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, address.port()))
                    }
                    std::net::IpAddr::V6(ip) if ip.is_unspecified() => {
                        std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, address.port()))
                    }
                    _ => address,
                };
                let tcp = std::net::TcpStream::connect(target)
                    .with_context(|| format!("connect to {target} in the Bocker VM"))?;
                write_frame(writer, &Frame::Connected)?;
                return Ok(Handled::Dialed(tcp, reader));
            }
            Some(Frame::Service(port)) => {
                if !can_dial {
                    bail!("this connection carries only Bocker commands, not services");
                }
                let address = self
                    .services
                    .get(&port)
                    .with_context(|| format!("the Bocker VM has no service on port {port}"))?;
                let service = address
                    .connect()
                    .with_context(|| format!("reach the service at {address}"))?;
                write_frame(writer, &Frame::Connected)?;
                return Ok(Handled::Service(service, reader));
            }
            Some(Frame::UdpPorts) => {
                write_frame(writer, &Frame::Listening(udp_listening()))?;
                return Ok(Handled::Done);
            }
            Some(Frame::DialUdp(address)) => {
                if !can_dial {
                    bail!("this connection carries only Bocker commands, not ports");
                }
                if !udp_listening().contains(&address) {
                    bail!("nothing in the Bocker VM listens on UDP {address}");
                }
                let (target, local): (std::net::SocketAddr, std::net::SocketAddr) =
                    match address.ip() {
                        std::net::IpAddr::V4(ip) => (
                            (
                                if ip.is_unspecified() {
                                    std::net::Ipv4Addr::LOCALHOST
                                } else {
                                    ip
                                },
                                address.port(),
                            )
                                .into(),
                            (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                        ),
                        std::net::IpAddr::V6(ip) => (
                            (
                                if ip.is_unspecified() {
                                    std::net::Ipv6Addr::LOCALHOST
                                } else {
                                    ip
                                },
                                address.port(),
                            )
                                .into(),
                            (std::net::Ipv6Addr::LOCALHOST, 0).into(),
                        ),
                    };
                let udp = std::net::UdpSocket::bind(local)
                    .and_then(|udp| udp.connect(target).map(|()| udp))
                    .with_context(|| format!("reach UDP {target} in the Bocker VM"))?;
                write_frame(writer, &Frame::Connected)?;
                return Ok(Handled::Datagrams(udp, reader));
            }
            Some(Frame::PowerOff) => {
                let power = self
                    .power
                    .as_ref()
                    .context("this guest agent can't power the Bocker VM off")?;
                request_power_off(power).with_context(|| {
                    format!("ask for the power-off through {}", power.display())
                })?;
                write_frame(writer, &Frame::Connected)?;
                return Ok(Handled::Done);
            }
            Some(Frame::Mux) => {
                if !can_dial {
                    bail!("this connection carries only one Bocker command");
                }
                return Ok(Handled::Shared(reader));
            }
            Some(_) => bail!("the client didn't start with a command"),
            None => return Ok(Handled::Done),
        };
        if hello.version != VERSION {
            bail!(
                "this Bocker VM speaks bridge protocol {VERSION}, but the client speaks {}. Install the same Bocker version in both.",
                hello.version
            );
        }
        let mut command = self.command(&hello)?;
        let finished = Arc::new(AtomicBool::new(false));
        let credentials = if hello.credentials {
            let (near, far) = UnixStream::pair().context("open a connection for credentials")?;
            inherit(&mut command, &far);
            Some((near, far))
        } else {
            None
        };
        let (mut child, mut input, pumps) = match &hello.tty {
            None => self.spawn_with_pipes(&mut command, writer)?,
            Some(size) => self.spawn_with_terminal(command, size, writer)?,
        };
        if let Some((near, far)) = credentials {
            // Only the command holds its side now, so the relay ends with it.
            drop(far);
            input.credentials = Some(near.try_clone()?);
            let writer = writer.clone();
            thread::spawn(move || {
                while let Ok(Some(question @ Frame::Credentials(_))) = Frame::read_from(&near) {
                    if write_frame(&writer, &question).is_err() {
                        return;
                    }
                }
            });
        }
        let leader = child.id() as i32;
        let input_finished = finished.clone();
        thread::spawn(move || relay_input(reader, input, leader, &input_finished));
        let status = child.wait()?;
        for pump in pumps {
            let _ = pump.join();
        }
        finished.store(true, Ordering::SeqCst);
        write_frame(writer, &Frame::Exit(exit_code(status)))?;
        Ok(Handled::Done)
    }

    fn command(&self, hello: &Hello) -> Result<Command> {
        let mut command = Command::new(&self.program);
        command.args(&hello.argv);
        if let Some(limit) = self.open_files {
            unsafe {
                command.pre_exec(move || {
                    if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == 0 {
                        Ok(())
                    } else {
                        Err(io::Error::last_os_error())
                    }
                });
            }
        }
        let env: BTreeMap<_, _> = hello
            .env
            .iter()
            .filter(|(name, _)| forwarded(name) || FROM_CLIENT.contains(&name.as_str()))
            .collect();
        command.envs(env);
        match &hello.cwd {
            Some(dir) if Path::new(dir).is_dir() => command.current_dir(dir),
            Some(dir) => bail!("the working directory {dir} doesn't exist in the Bocker VM"),
            None => command.current_dir(self.empty.path()),
        };
        Ok(command)
    }

    fn spawn_with_pipes(
        &self,
        command: &mut Command,
        writer: &Writer,
    ) -> Result<(Child, Input, Vec<thread::JoinHandle<()>>)> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let mut child = command
            .spawn()
            .with_context(|| format!("run {}", self.program.display()))?;
        let pumps = vec![
            pump(child.stdout.take().unwrap(), writer.clone(), Frame::Stdout),
            pump(child.stderr.take().unwrap(), writer.clone(), Frame::Stderr),
        ];
        let stdin = child
            .stdin
            .take()
            .map(|stdin| Box::new(stdin) as Box<dyn Write + Send>);
        Ok((
            child,
            Input {
                stdin,
                terminal: None,
                credentials: None,
            },
            pumps,
        ))
    }

    fn spawn_with_terminal(
        &self,
        mut command: Command,
        size: &Size,
        writer: &Writer,
    ) -> Result<(Child, Input, Vec<thread::JoinHandle<()>>)> {
        let (mut master, mut slave) = (0, 0);
        let window = libc::winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &window,
            )
        } != 0
        {
            return Err(io::Error::last_os_error()).context("open a terminal");
        }
        set_cloexec(master);
        set_cloexec(slave);
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        command
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // The command leads a new session with the terminal as its own, so
        // keyboard signals and SIGWINCH reach it as they would locally.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command
            .spawn()
            .with_context(|| format!("run {}", self.program.display()))?;
        drop(command);
        let output = File::from(master.try_clone()?);
        let pumps = vec![pump(output, writer.clone(), Frame::Stdout)];
        let terminal = File::from(master);
        Ok((
            child,
            Input {
                stdin: None,
                terminal: Some(terminal),
                credentials: None,
            },
            pumps,
        ))
    }
}

struct Input {
    stdin: Option<Box<dyn Write + Send>>,
    terminal: Option<File>,
    /// Where the client's answers about registry logins go.
    credentials: Option<UnixStream>,
}

fn relay_input(mut reader: impl Read, mut input: Input, leader: i32, finished: &AtomicBool) {
    loop {
        match Frame::read_from(&mut reader) {
            Ok(Some(Frame::Stdin(data))) => {
                if let Some(terminal) = &mut input.terminal {
                    let _ = terminal.write_all(&data);
                } else if let Some(stdin) = &mut input.stdin
                    && stdin.write_all(&data).and_then(|()| stdin.flush()).is_err()
                {
                    input.stdin = None;
                }
            }
            Ok(Some(Frame::StdinEof)) => input.stdin = None,
            Ok(Some(Frame::Resize(size))) => {
                if let Some(terminal) = &input.terminal {
                    let window = libc::winsize {
                        ws_row: size.rows,
                        ws_col: size.cols,
                        ws_xpixel: 0,
                        ws_ypixel: 0,
                    };
                    unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &window) };
                }
            }
            Ok(Some(Frame::Signal(number))) => signal_group(leader, number as i32, finished),
            Ok(Some(answer @ Frame::CredentialsAnswer(_))) => {
                if let Some(command) = &input.credentials {
                    let _ = answer.write_to(command);
                }
            }
            Ok(Some(_)) => {}
            // The client went away: hang up, as a closed terminal would.
            Ok(None) | Err(_) => {
                signal_group(leader, libc::SIGHUP, finished);
                if let Some(command) = &input.credentials {
                    let _ = command.shutdown(std::net::Shutdown::Both);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_that_says_nothing_is_dropped() {
        let (client, server) = UnixStream::pair().unwrap();
        assert!(!sends_something(&server, 50));
        (&client).write_all(b"x").unwrap();
        assert!(sends_something(&server, 50));
    }

    #[test]
    fn listening_sockets_come_from_proc_net_tcp() {
        // 127.0.0.1:5000 listening, 0.0.0.0:8080 listening, one connection.
        let word = |ip: [u8; 4]| format!("{:08X}", u32::from_ne_bytes(ip));
        let table = format!(
            "  sl  local_address rem_address   st\n\
             0: {}:1388 00000000:0000 0A 0\n\
             1: {}:1F90 00000000:0000 0A 0\n\
             2: {}:1388 {}:C350 01 0\n",
            word([127, 0, 0, 1]),
            word([0, 0, 0, 0]),
            word([127, 0, 0, 1]),
            word([127, 0, 0, 1]),
        );
        assert_eq!(
            parse_listening(&table),
            vec![
                "127.0.0.1:5000".parse().unwrap(),
                "0.0.0.0:8080".parse().unwrap()
            ]
        );
        let loopback6: String = std::net::Ipv6Addr::LOCALHOST
            .octets()
            .chunks(4)
            .map(|chunk| word(chunk.try_into().unwrap()))
            .collect();
        let table6 = format!(
            "  sl  local_address\n   0: {loopback6}:0050 {}:0000 0A 0\n",
            "0".repeat(32)
        );
        assert_eq!(parse_listening(&table6), vec!["[::1]:80".parse().unwrap()]);
    }

    #[test]
    fn udp_listeners_are_unconnected_sockets_in_proc_net_udp() {
        // 127.0.0.1:53 and 0.0.0.0:5353 bound, one socket connected to a
        // peer (a client, not a server).
        let word = |ip: [u8; 4]| format!("{:08X}", u32::from_ne_bytes(ip));
        let table = format!(
            "  sl  local_address rem_address   st\n\
             0: {}:0035 00000000:0000 07 0\n\
             1: {}:14E9 00000000:0000 07 0\n\
             2: {}:C350 {}:0035 01 0\n",
            word([127, 0, 0, 1]),
            word([0, 0, 0, 0]),
            word([127, 0, 0, 1]),
            word([8, 8, 8, 8]),
        );
        assert_eq!(
            parse_udp(&table),
            vec![
                "127.0.0.1:53".parse().unwrap(),
                "0.0.0.0:5353".parse().unwrap()
            ]
        );
    }
}

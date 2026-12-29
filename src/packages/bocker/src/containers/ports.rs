use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Tcp,
    Udp,
}

impl Protocol {
    pub fn parse(text: &str) -> Result<Self> {
        match text.to_ascii_lowercase().as_str() {
            "tcp" => Ok(Self::Tcp),
            "udp" => Ok(Self::Udp),
            _ => bail!("unsupported protocol {text:?}: use tcp or udp"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

fn is_zero(value: &u16) -> bool {
    *value == 0
}

/// One published port. `published` 0 asks for any free host port; a nonzero
/// `published_end` asks for the first free port in `published..=published_end`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Publish {
    host: IpAddr,
    published: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    published_end: u16,
    target: u16,
    #[serde(default)]
    protocol: Protocol,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Binding {
    pub address: SocketAddr,
    pub target: u16,
    #[serde(default)]
    pub protocol: Protocol,
}

/// The listen address for `-p` without an IP and for `-P`: loopback unless
/// `BOCKER_PUBLISH_ADDRESS` names another address, such as `0.0.0.0`.
pub fn default_host() -> Result<IpAddr> {
    match std::env::var("BOCKER_PUBLISH_ADDRESS") {
        Ok(value) if !value.is_empty() => {
            let value = value.trim();
            value
                .strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
                .unwrap_or(value)
                .parse()
                .with_context(|| {
                    format!("invalid BOCKER_PUBLISH_ADDRESS {value:?}: expected an IP address")
                })
        }
        _ => Ok(Ipv4Addr::LOCALHOST.into()),
    }
}

/// A `-p` value, which expands to one rule per port in a range.
#[derive(Clone, Debug)]
pub struct PortSpec(pub Vec<Publish>);

/// Splits `PORT[/PROTOCOL]`, defaulting to TCP.
pub fn port_and_protocol(text: &str) -> Result<(&str, Protocol)> {
    Ok(match text.rsplit_once('/') {
        Some((port, protocol)) => (port, Protocol::parse(protocol)?),
        None => (text, Protocol::Tcp),
    })
}

fn range(text: &str, what: &str) -> Result<(u16, u16)> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let first: u16 = first
        .parse()
        .with_context(|| format!("invalid {what} {text:?}"))?;
    let last: u16 = last
        .parse()
        .with_context(|| format!("invalid {what} {text:?}"))?;
    ensure!(first <= last, "invalid port range {text:?}");
    Ok((first, last))
}

impl FromStr for PortSpec {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let (port, protocol) = port_and_protocol(text)?;
        let mut fields = port.rsplitn(3, ':');
        let (first, last) = range(fields.next().unwrap_or_default(), "container port")?;
        ensure!(first != 0, "invalid container port: expected 1-65535");
        let published = fields
            .next()
            .filter(|field| !field.is_empty())
            .map(|field| range(field, "published host port"))
            .transpose()?;
        let host = fields
            .next()
            .map(|field| {
                field
                    .strip_prefix('[')
                    .and_then(|value| value.strip_suffix(']'))
                    .unwrap_or(field)
                    .parse()
            })
            .transpose()
            .context("invalid host IP address")?;
        let host = match host {
            Some(host) => host,
            None => default_host()?,
        };
        let rule = |target, published, published_end| Publish {
            host,
            published,
            published_end,
            target,
            protocol,
        };
        let rules = match published {
            None => (first..=last).map(|target| rule(target, 0, 0)).collect(),
            Some((host_first, host_last)) if host_first == host_last && first == last => {
                vec![rule(first, host_first, 0)]
            }
            Some((host_first, host_last)) => {
                ensure!(
                    host_first != 0,
                    "invalid port range {port:?}: host ports start at 1"
                );
                if first == last {
                    vec![rule(first, host_first, host_last)]
                } else {
                    ensure!(
                        host_last - host_first == last - first,
                        "invalid port range {port:?}: host and container ranges differ in size"
                    );
                    (first..=last)
                        .zip(host_first..)
                        .map(|(target, published)| rule(target, published, 0))
                        .collect()
                }
            }
        };
        Ok(Self(rules))
    }
}

/// Expands `-p` values and, with `-P`, adds every exposed port that no `-p`
/// already publishes. Exposed SCTP ports are skipped.
pub fn rules(
    specs: &[PortSpec],
    publish_all: bool,
    expose: &[String],
    config: &serde_json::Value,
) -> Result<Vec<Publish>> {
    let mut rules: Vec<Publish> = specs.iter().flat_map(|spec| spec.0.clone()).collect();
    let mut exposed = serde_json::json!({"ExposedPorts": config["ExposedPorts"].clone()});
    for spec in expose {
        crate::image::config::expose(&mut exposed, spec)?;
    }
    if publish_all && let Some(ports) = exposed["ExposedPorts"].as_object() {
        let host = default_host()?;
        for key in ports.keys() {
            let Ok((port, protocol)) = port_and_protocol(key) else {
                continue;
            };
            let Ok(target) = port.parse::<u16>() else {
                continue;
            };
            if !rules
                .iter()
                .any(|rule| rule.target == target && rule.protocol == protocol)
            {
                rules.push(Publish {
                    host,
                    published: 0,
                    published_end: 0,
                    target,
                    protocol,
                });
            }
        }
    }
    Ok(rules)
}

/// Binds the first free host port the rule allows.
fn bind_rule<T>(rule: &Publish, bind: impl Fn(SocketAddr) -> io::Result<T>) -> Result<T> {
    let last = rule.published_end.max(rule.published);
    let mut error = None;
    for port in rule.published..=last {
        match bind(SocketAddr::new(rule.host, port)) {
            Ok(socket) => return Ok(socket),
            Err(e) => error = Some(e),
        }
    }
    let range = if last == rule.published {
        rule.published.to_string()
    } else {
        format!("{}-{last}", rule.published)
    };
    Err(error.expect("a port range is never empty"))
        .with_context(|| format!("publish {} {}:{range}", rule.protocol.as_str(), rule.host))
}

/// Relays datagrams between host clients and a container UDP port. Each
/// client gets its own upstream socket, so replies return to their sender.
/// Sessions end after `idle` without replies.
pub(crate) struct UdpRelay {
    socket: Arc<UdpSocket>,
    target: SocketAddr,
    idle: Duration,
    sessions: Arc<Mutex<HashMap<SocketAddr, Arc<UdpSocket>>>>,
}

const MAX_SESSIONS: usize = 128;

impl UdpRelay {
    pub(crate) fn new(socket: UdpSocket, target: SocketAddr, idle: Duration) -> Self {
        Self {
            socket: Arc::new(socket),
            target,
            idle,
            sessions: Arc::default(),
        }
    }

    /// Forwards one waiting datagram, if any. Upstream sockets are created on
    /// the calling thread, so call it from inside the container namespace.
    pub(crate) fn receive(&self) -> Result<()> {
        let mut buffer = vec![0u8; 65535];
        let (size, client) = match self.socket.recv_from(&mut buffer) {
            Ok(received) => received,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let upstream = {
            let mut sessions = self.sessions.lock().unwrap();
            match sessions.get(&client) {
                Some(upstream) => Arc::clone(upstream),
                None => {
                    if sessions.len() >= MAX_SESSIONS {
                        return Ok(());
                    }
                    let upstream = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
                    upstream.connect(self.target)?;
                    upstream.set_read_timeout(Some(self.idle))?;
                    let upstream = Arc::new(upstream);
                    sessions.insert(client, Arc::clone(&upstream));
                    let reply = Arc::clone(&upstream);
                    let host = Arc::clone(&self.socket);
                    let sessions = Arc::clone(&self.sessions);
                    thread::spawn(move || {
                        let mut buffer = vec![0u8; 65535];
                        while let Ok(size) = reply.recv(&mut buffer) {
                            let _ = host.send_to(&buffer[..size], client);
                        }
                        sessions.lock().unwrap().remove(&client);
                    });
                    upstream
                }
            }
        };
        let _ = upstream.send(&buffer[..size]);
        Ok(())
    }
}

fn io_ok(status: libc::c_int) -> Result<()> {
    if status == -1 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

/// Whether root in a user namespace with this `uid_map` is one unprivileged
/// user outside it. Other lines map subordinate IDs.
fn rootless(uid_map: &str) -> bool {
    uid_map.lines().any(|line| {
        let mut fields = line.split_whitespace().map(str::parse::<u32>);
        matches!(
            (fields.next(), fields.next(), fields.next()),
            (Some(Ok(0)), Some(Ok(outside)), Some(Ok(1))) if outside != 0
        )
    })
}

pub fn loopback_up() -> Result<()> {
    ensure!(
        rootless(&fs::read_to_string("/proc/self/uid_map")?),
        "loopback setup requires a rootless user namespace"
    );
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // ifreq consists of a zero-terminated interface name and an ioctl-specific union.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    request.ifr_name[0] = b'l' as libc::c_char;
    request.ifr_name[1] = b'o' as libc::c_char;
    let fd = socket.as_raw_fd();
    unsafe {
        io_ok(libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &mut request))?;
        request.ifr_ifru.ifru_flags |= libc::IFF_UP as libc::c_short;
        io_ok(libc::ioctl(fd, libc::SIOCSIFFLAGS as _, &mut request))
    }
    .context("bring up container loopback")
}

pub struct Relay {
    child: Child,
    output: BufReader<ChildStdout>,
    bundle: std::path::PathBuf,
    active: bool,
}

impl Relay {
    pub fn reserve(bundle: &Path) -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("internal-port-proxy")
            .arg(bundle)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(bundle.join("ports.log"))?)
            .process_group(0)
            .spawn()?;
        let output = BufReader::new(child.stdout.take().context("missing relay output")?);
        let mut relay = Self {
            child,
            output,
            bundle: bundle.to_owned(),
            active: false,
        };
        relay.message("reserved")?;
        Ok(relay)
    }

    fn message(&mut self, expected: &str) -> Result<()> {
        let mut line = String::new();
        self.output.read_line(&mut line)?;
        ensure!(
            line.trim_end() == expected,
            "port relay failed: {}",
            fs::read_to_string(self.bundle.join("ports.log"))
                .unwrap_or_default()
                .trim()
        );
        Ok(())
    }

    pub fn activate(mut self, pid: i32) -> Result<()> {
        let mut input = self.child.stdin.take().context("missing relay input")?;
        writeln!(input, "{pid}")?;
        drop(input);
        self.message("ready")?;
        self.active = true;
        Ok(())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if !self.active {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn namespace_files(pid: i32) -> Result<(File, File)> {
    let path = std::path::PathBuf::from(format!("/proc/{pid}/ns"));
    let start = Instant::now();
    loop {
        match File::open(path.join("user"))
            .and_then(|user| File::open(path.join("net")).map(|net| (user, net)))
        {
            Ok(namespaces) => return Ok(namespaces),
            Err(error) if start.elapsed() >= Duration::from_secs(3) => {
                return Err(error).context("open container network namespaces");
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

pub fn proxy(bundle: &Path) -> Result<()> {
    let publish: Vec<Publish> = serde_json::from_reader(File::open(bundle.join("publish.json"))?)?;
    let mut listeners = Vec::with_capacity(publish.len());
    let mut bindings = Vec::with_capacity(publish.len());
    for rule in publish {
        let (listener, address) = match rule.protocol {
            Protocol::Tcp => {
                let listener = bind_rule(&rule, TcpListener::bind)?;
                let address = listener.local_addr()?;
                (Listener::Tcp(listener), address)
            }
            Protocol::Udp => {
                let socket = bind_rule(&rule, UdpSocket::bind)?;
                let address = socket.local_addr()?;
                (Listener::Udp(socket), address)
            }
        };
        bindings.push(Binding {
            address,
            target: rule.target,
            protocol: rule.protocol,
        });
        listeners.push(listener);
    }
    for listener in &listeners {
        match listener {
            Listener::Tcp(listener) => listener.set_nonblocking(true)?,
            Listener::Udp(socket) => socket.set_nonblocking(true)?,
        }
    }

    println!("reserved");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let pid: i32 = line.trim().parse().context("invalid container PID")?;
    ensure!(pid > 0, "invalid container PID");

    // Listeners remain in the host namespace after setns. The pidfd tells the
    // relay when to close them, even if the container was killed externally.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as libc::c_int;
    io_ok(raw).context("open container process handle")?;
    let process = unsafe { File::from_raw_fd(raw) };
    let (user, net) = namespace_files(pid)?;
    let mut liveness = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let status = unsafe { libc::poll(&mut liveness, 1, 0) };
    io_ok(status)?;
    ensure!(
        status == 0,
        "container exited before the relay could connect"
    );
    io_ok(unsafe { libc::setns(user.as_raw_fd(), libc::CLONE_NEWUSER) })
        .context("join container user namespace")?;
    io_ok(unsafe { libc::setns(net.as_raw_fd(), libc::CLONE_NEWNET) })
        .context("join container network namespace")?;
    drop((user, net));
    let mut file = tempfile::NamedTempFile::new_in(bundle)?;
    serde_json::to_writer(file.as_file_mut(), &bindings)?;
    file.persist(bundle.join("ports.json"))?;
    println!("ready");
    io::stdout().flush()?;

    let active = Arc::new(AtomicUsize::new(0));
    // UDP sessions open upstream sockets on this thread, inside the container.
    let listeners: Vec<_> = listeners
        .into_iter()
        .zip(&bindings)
        .map(|(listener, binding)| match listener {
            Listener::Tcp(listener) => Active::Tcp(listener),
            Listener::Udp(socket) => Active::Udp(UdpRelay::new(
                socket,
                SocketAddr::from((Ipv4Addr::LOCALHOST, binding.target)),
                UDP_IDLE,
            )),
        })
        .collect();
    let mut poll = Vec::with_capacity(listeners.len() + 1);
    poll.push(libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    });
    poll.extend(listeners.iter().map(|listener| libc::pollfd {
        fd: listener.raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }));
    loop {
        let ready = unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as libc::nfds_t, -1) };
        if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        io_ok(ready)?;
        if poll[0].revents != 0 {
            // Release the published addresses before dropping in-flight workers.
            return Ok(());
        }
        for ((listener, binding), event) in listeners.iter().zip(&bindings).zip(&poll[1..]) {
            if event.revents & libc::POLLIN == 0 {
                continue;
            }
            let listener = match listener {
                Active::Udp(relay) => {
                    let _ = relay.receive();
                    continue;
                }
                Active::Tcp(listener) => listener,
            };
            let Ok((client, _)) = listener.accept() else {
                continue;
            };
            if active.load(Ordering::Relaxed) >= 128 {
                continue;
            }
            active.fetch_add(1, Ordering::Relaxed);
            let active = Arc::clone(&active);
            let target = binding.target;
            thread::spawn(move || {
                let _ = forward(client, target);
                active.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }
}

/// Docker's userland proxy keeps idle UDP flows for 90 seconds.
const UDP_IDLE: Duration = Duration::from_secs(90);

enum Listener {
    Tcp(TcpListener),
    Udp(UdpSocket),
}

enum Active {
    Tcp(TcpListener),
    Udp(UdpRelay),
}

impl Active {
    fn raw_fd(&self) -> libc::c_int {
        match self {
            Self::Tcp(listener) => listener.as_raw_fd(),
            Self::Udp(relay) => relay.socket.as_raw_fd(),
        }
    }
}

fn forward(mut client: TcpStream, target: u16) -> Result<()> {
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, target));
    let mut server = TcpStream::connect_timeout(&target, Duration::from_secs(5))?;
    let mut upload = client.try_clone()?;
    let mut destination = server.try_clone()?;
    thread::scope(|scope| {
        scope.spawn(|| {
            let _ = io::copy(&mut upload, &mut destination);
            let _ = destination.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut server, &mut client);
        let _ = client.shutdown(Shutdown::Write);
    });
    Ok(())
}

/// The published ports as requested, in Docker's `HostConfig.PortBindings`
/// form. An empty `HostPort` asks for any free port.
pub fn requested(bundle: &Path) -> Result<serde_json::Value> {
    use serde_json::json;
    let path = bundle.join("publish.json");
    let rules: Vec<Publish> = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        Vec::new()
    };
    let mut map = json!({});
    for rule in rules {
        let port = match (rule.published, rule.published_end) {
            (0, _) => String::new(),
            (first, 0) => first.to_string(),
            (first, last) => format!("{first}-{last}"),
        };
        let entry = &mut map[format!("{}/{}", rule.target, rule.protocol.as_str())];
        if entry.is_null() {
            *entry = json!([]);
        }
        entry
            .as_array_mut()
            .context("port bindings")?
            .push(json!({ "HostIp": rule.host.to_string(), "HostPort": port }));
    }
    Ok(map)
}

pub fn bindings(bundle: &Path) -> Result<Vec<Binding>> {
    let path = bundle.join("ports.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rootless_namespaces_map_their_root_to_an_unprivileged_user() {
        assert!(rootless("         0       1000          1\n"));
        // With subordinate IDs: for `--user`, and in the network holder.
        assert!(rootless("0 1000 1\n1 100000 65536\n"));
        assert!(rootless("1 100000 999\n0 1000 1\n"));
        // The host's own namespace, a rootful one, and one without a root.
        assert!(!rootless("0 0 4294967295\n"));
        assert!(!rootless("0 0 1\n1 100000 65536\n"));
        assert!(!rootless("1000 1000 1\n"));
        assert!(!rootless(""));
    }

    #[test]
    fn udp_relay_returns_replies_to_each_client() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let target = server.local_addr().unwrap();
        thread::spawn(move || {
            let mut buffer = [0u8; 64];
            while let Ok((size, peer)) = server.recv_from(&mut buffer) {
                let mut reply = b"echo:".to_vec();
                reply.extend_from_slice(&buffer[..size]);
                server.send_to(&reply, peer).unwrap();
            }
        });
        let host = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        host.set_nonblocking(true).unwrap();
        let address = host.local_addr().unwrap();
        let relay = UdpRelay::new(host, target, Duration::from_secs(5));
        let clients: Vec<_> = (0..2)
            .map(|_| {
                let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                client
            })
            .collect();
        for (client, text) in clients.iter().zip(["one", "two"]) {
            client.send_to(text.as_bytes(), address).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while relay.sessions.lock().unwrap().len() < 2 && Instant::now() < deadline {
            relay.receive().unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        for (client, text) in clients.iter().zip(["one", "two"]) {
            let mut buffer = [0u8; 64];
            let size = client.recv(&mut buffer).unwrap();
            assert_eq!(&buffer[..size], format!("echo:{text}").as_bytes());
        }
    }

    #[test]
    fn ranges_expand_or_reserve_a_host_range() {
        let spec: PortSpec = "8000-8001:80-81/udp".parse().unwrap();
        let pairs: Vec<_> = spec.0.iter().map(|r| (r.published, r.target)).collect();
        assert_eq!(pairs, [(8000, 80), (8001, 81)]);
        assert!(spec.0.iter().all(|r| r.protocol == Protocol::Udp));
        let spec: PortSpec = "7000-7010:22".parse().unwrap();
        assert_eq!((spec.0[0].published, spec.0[0].published_end), (7000, 7010));
    }
}

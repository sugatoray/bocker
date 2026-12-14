//! Slice B3: outbound TCP and UDP for members of networks that are not
//! internal.
//!
//! Bocker has no privilege on the host, so it cannot route or masquerade a
//! container's packets there. Instead, an nftables rule in the holder's
//! namespace redirects TCP connections that arrive on a bridge with a way
//! out, and are not for any Bocker subnet, to a listener of the holder's.
//! The holder reads each connection's original destination and hands it to
//! a thread that stayed in the host's network namespace, which connects
//! there and relays the bytes. Seen from outside, the connection comes from
//! the host, as Docker's masquerading makes it. UDP takes a transparent
//! proxy route instead (see `udp`). See `docs/design/networks-b3.md` and
//! `docs/design/networks-b3-udp.md`.

use std::{
    io::{self, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};

mod udp;
pub use udp::FlowEnd;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TABLE: &str = "ip bocker";
/// `SO_ORIGINAL_DST` from `linux/netfilter_ipv4.h`.
const SO_ORIGINAL_DST: libc::c_int = 80;

/// Work for the thread in the host's network namespace.
enum Job {
    /// Connect to the destination and relay the TCP connection.
    Relay(SocketAddrV4, TcpStream),
    /// Open a UDP socket in the host's namespace, connected to the
    /// destination, and send it back.
    Udp(SocketAddrV4, mpsc::Sender<io::Result<std::net::UdpSocket>>),
}

/// Where traffic goes to leave: a thread in the host's network namespace.
pub struct HostSide(mpsc::Sender<Job>);

impl HostSide {
    /// A UDP socket in the host's namespace, connected to `destination`.
    fn udp_socket(&self, destination: SocketAddrV4) -> io::Result<std::net::UdpSocket> {
        let (sender, receiver) = mpsc::channel();
        self.0
            .send(Job::Udp(destination, sender))
            .map_err(|_| io::Error::other("the host-side thread is gone"))?;
        receiver
            .recv()
            .map_err(|_| io::Error::other("the host-side thread is gone"))?
    }
}

fn host_udp_socket(destination: SocketAddrV4) -> io::Result<std::net::UdpSocket> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
    socket.connect(destination)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// Starts the host-side thread. Call it while the holder is still in the
/// host's network namespace: the thread stays there, and so do the relay
/// threads it starts and the sockets it opens.
pub fn host_side() -> HostSide {
    let (sender, receiver) = mpsc::channel::<Job>();
    thread::spawn(move || {
        for job in receiver {
            match job {
                Job::Relay(destination, client) => {
                    thread::spawn(move || relay(destination, client));
                }
                Job::Udp(destination, reply) => {
                    let _ = reply.send(host_udp_socket(destination));
                }
            }
        }
    });
    HostSide(sender)
}

/// Resets rather than closes, so a refused or unreachable destination ends
/// the container's connection with an error instead of a clean end of file.
fn reset(stream: &TcpStream) {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const linger).cast(),
            size_of::<libc::linger>() as libc::socklen_t,
        );
    }
}

fn relay(destination: SocketAddrV4, client: TcpStream) {
    let server = match TcpStream::connect_timeout(&destination.into(), CONNECT_TIMEOUT) {
        Ok(server) => server,
        Err(_) => return reset(&client),
    };
    let (Ok(mut client_reader), Ok(mut server_reader)) = (client.try_clone(), server.try_clone())
    else {
        return reset(&client);
    };
    let upload = thread::spawn(move || {
        let mut server = server;
        let _ = io::copy(&mut client_reader, &mut server);
        let _ = server.shutdown(Shutdown::Write);
    });
    let mut client = client;
    let _ = io::copy(&mut server_reader, &mut client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = upload.join();
}

/// The address a redirected connection was meant for.
fn original_destination(stream: &TcpStream) -> io::Result<SocketAddrV4> {
    let mut address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut length = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_IP,
            SO_ORIGINAL_DST,
            (&raw mut address).cast(),
            &mut length,
        )
    };
    if status < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(SocketAddrV4::new(
        Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)),
        u16::from_be(address.sin_port),
    ))
}

/// `nft`, looked for on `PATH` and then where distributions install it, as
/// a user's `PATH` often leaves out the `sbin` directories.
fn find_nft() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/sbin", "/usr/bin", "/bin"].map(PathBuf::from))
        .map(|directory| directory.join("nft"))
        .find(|candidate| candidate.is_file())
        .context("nft (nftables) is not installed")
}

fn run(nft: &Path, script: &str) -> Result<()> {
    let mut child = Command::new(nft)
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("run {}", nft.display()))?;
    child.stdin.take().unwrap().write_all(script.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "nft: {}",
            String::from_utf8_lossy(&output.stderr)
                .trim()
                .replace('\n', "; ")
        );
    }
    Ok(())
}

/// The way out, as set up in the holder's network namespace.
pub struct Outbound {
    pub listener: TcpListener,
    pub udp: udp::Relay,
    nft: PathBuf,
    host: HostSide,
}

impl Outbound {
    /// Creates the listener and the redirect. Run in the holder's network
    /// namespace, which must not have the table yet.
    pub fn new(host: HostSide) -> Result<Self> {
        let nft = find_nft()?;
        let listener = TcpListener::bind("0.0.0.0:0").context("listen for outbound connections")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let udp = udp::Relay::new()?;
        let udp_port = udp.port()?;
        run(
            &nft,
            &format!(
                "table {TABLE} {{
  set outbound {{ type ifname; }}
  set subnets {{ type ipv4_addr; flags interval; }}
  chain prerouting {{
    type nat hook prerouting priority dstnat; policy accept;
    iifname @outbound ip daddr != @subnets meta l4proto tcp redirect to :{port}
  }}
  chain transparent {{
    type filter hook prerouting priority mangle; policy accept;
    iifname @outbound ip daddr != @subnets meta l4proto udp tproxy to :{udp_port} meta mark set {mark} accept
  }}
}}
",
                mark = udp::MARK
            ),
        )
        .context("set up outbound access")?;
        Ok(Self {
            listener,
            udp,
            nft,
            host,
        })
    }

    fn bridge_script(verb: &str, bridge: &str, subnet: &str, internal: bool) -> String {
        let mut script = format!("{verb} element {TABLE} subnets {{ {subnet} }}\n");
        if !internal {
            script += &format!("{verb} element {TABLE} outbound {{ \"{bridge}\" }}\n");
        }
        script
    }

    /// Lets a new bridge's members out, unless its network is internal, and
    /// keeps every member from reaching its subnet through the way out.
    pub fn add_bridge(&self, bridge: &str, subnet: &str, internal: bool) -> Result<()> {
        run(
            &self.nft,
            &Self::bridge_script("add", bridge, subnet, internal),
        )
    }

    pub fn remove_bridge(&self, bridge: &str, subnet: &str, internal: bool) -> Result<()> {
        run(
            &self.nft,
            &Self::bridge_script("delete", bridge, subnet, internal),
        )
    }

    /// Takes the waiting connections. Any meant for an address inside
    /// Bocker's subnets, such as a gateway's, is refused: the way out never
    /// leads to another network.
    pub fn accept(&self, inside: impl Fn(Ipv4Addr) -> bool) {
        while let Ok((stream, _)) = self.listener.accept() {
            let destination = match original_destination(&stream) {
                Ok(destination) if !inside(*destination.ip()) => destination,
                _ => {
                    reset(&stream);
                    continue;
                }
            };
            if stream.set_nonblocking(false).is_ok() {
                let _ = self.host.0.send(Job::Relay(destination, stream));
            }
        }
    }

    /// Takes waiting UDP datagrams, opening a flow for each new pair of
    /// container and destination. Destinations inside Bocker's subnets are
    /// dropped.
    pub fn receive_udp(&mut self, inside: impl Fn(Ipv4Addr) -> bool) {
        self.udp.receive(&self.host, inside);
    }
}

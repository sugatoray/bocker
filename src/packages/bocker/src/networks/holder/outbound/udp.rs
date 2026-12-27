//! Outbound UDP: a transparent proxy in the holder's namespace.
//!
//! An nftables `tproxy` rule marks UDP from bridges with a way out and hands
//! it to `Relay`'s listener without rewriting it. A policy rule sends marked
//! packets to a table where every address is local. The listener reads each
//! datagram's original destination (`IP_ORIGDSTADDR`) and opens a flow:
//! - one socket in the holder's namespace, bound transparently to the
//!   destination and connected to the container, which receives the flow's
//!   later datagrams and sends replies that seem to come from the
//!   destination;
//! - one in the host's namespace, connected to the destination.
//!
//! A flow closes after it has been idle for 30 seconds, or 120 seconds once
//! it has seen a reply, as Linux's connection tracking does.

use std::{
    collections::BTreeMap,
    io,
    mem::size_of,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    os::fd::{AsRawFd, FromRawFd, RawFd},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::HostSide;
use crate::networks::netlink;

/// The firewall mark and routing table for transparently proxied packets.
pub const MARK: u32 = 1;
const TABLE: u8 = 100;
/// `IP_TRANSPARENT` and `IP_RECVORIGDSTADDR` (`IP_ORIGDSTADDR` in cmsgs).
const IP_TRANSPARENT: libc::c_int = 19;
const IP_RECVORIGDSTADDR: libc::c_int = 20;
const UNREPLIED_IDLE: Duration = Duration::from_secs(30);
const REPLIED_IDLE: Duration = Duration::from_secs(120);
/// More flows than this are refused until some close.
const MAX_FLOWS: usize = 4096;
const DATAGRAM: usize = 65536;

/// How long a flow may stay idle: `BOCKER_UDP_FLOW_IDLE_MS` for both cases
/// (tests), or connection tracking's defaults.
fn idle_limit(replied: bool) -> Duration {
    if let Some(limit) = std::env::var("BOCKER_UDP_FLOW_IDLE_MS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return Duration::from_millis(limit);
    }
    if replied {
        REPLIED_IDLE
    } else {
        UNREPLIED_IDLE
    }
}

fn os_result(status: libc::c_int) -> io::Result<libc::c_int> {
    if status < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(status)
    }
}

fn sockaddr(address: SocketAddrV4) -> libc::sockaddr_in {
    libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: address.port().to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from(*address.ip()).to_be(),
        },
        sin_zero: [0; 8],
    }
}

fn from_sockaddr(address: &libc::sockaddr_in) -> SocketAddrV4 {
    SocketAddrV4::new(
        Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)),
        u16::from_be(address.sin_port),
    )
}

fn enable(fd: RawFd, level: libc::c_int, option: libc::c_int) -> io::Result<()> {
    let on: libc::c_int = 1;
    os_result(unsafe {
        libc::setsockopt(
            fd,
            level,
            option,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    })
    .map(drop)
}

/// A non-blocking UDP socket that may bind any address, bound to `local`.
fn transparent_socket(local: SocketAddrV4, original_destinations: bool) -> io::Result<UdpSocket> {
    let fd = os_result(unsafe {
        libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    })?;
    // Owned from here, so an error closes it.
    let socket = unsafe { UdpSocket::from_raw_fd(fd) };
    enable(fd, libc::SOL_IP, IP_TRANSPARENT)?;
    if original_destinations {
        enable(fd, libc::SOL_IP, IP_RECVORIGDSTADDR)?;
    } else {
        // Several containers may talk to the same destination.
        enable(fd, libc::SOL_SOCKET, libc::SO_REUSEADDR)?;
    }
    let address = sockaddr(local);
    os_result(unsafe {
        libc::bind(
            fd,
            (&raw const address).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    })?;
    Ok(socket)
}

/// With `br_netfilter` loaded on the host, a new namespace runs the IP
/// prerouting hooks for bridged frames at the bridge, and IP input then
/// drops the socket `tproxy` attached, so the datagram finds no socket.
/// Traffic within a network has no business with those hooks anyway. The
/// files exist only while the module is loaded.
fn bridged_traffic_skips_ip_hooks() -> Result<()> {
    for family in ["iptables", "ip6tables", "arptables"] {
        let path = format!("/proc/sys/net/bridge/bridge-nf-call-{family}");
        if std::path::Path::new(&path).exists() {
            std::fs::write(&path, "0").with_context(|| format!("turn off {path}"))?;
        }
    }
    Ok(())
}

/// One datagram from the listener: payload length, sender and the address
/// it was sent to.
fn receive_original(
    socket: &UdpSocket,
    buffer: &mut [u8],
) -> io::Result<(usize, SocketAddrV4, Option<SocketAddrV4>)> {
    let mut source: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut control = [0u64; 16];
    let mut vector = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_name = (&raw mut source).cast();
    message.msg_namelen = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    message.msg_iov = &raw mut vector;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = size_of::<[u64; 16]>() as _;
    let size = unsafe { libc::recvmsg(socket.as_raw_fd(), &raw mut message, 0) };
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut destination = None;
    let mut header = unsafe { libc::CMSG_FIRSTHDR(&raw const message) };
    while !header.is_null() {
        let (level, kind) = unsafe { ((*header).cmsg_level, (*header).cmsg_type) };
        if level == libc::SOL_IP && kind == IP_RECVORIGDSTADDR {
            let data = unsafe { libc::CMSG_DATA(header) }.cast::<libc::sockaddr_in>();
            destination = Some(from_sockaddr(&unsafe { data.read_unaligned() }));
        }
        header = unsafe { libc::CMSG_NXTHDR(&raw const message, header) };
    }
    Ok((size as usize, from_sockaddr(&source), destination))
}

/// Which side of a flow has data waiting.
#[derive(Clone, Copy)]
pub enum FlowEnd {
    /// The socket in the holder's namespace, facing the container.
    Container,
    /// The socket in the host's namespace, facing the destination.
    Destination,
}

struct Flow {
    container: UdpSocket,
    destination: UdpSocket,
    last: Instant,
    replied: bool,
}

pub struct Relay {
    pub listener: UdpSocket,
    flows: BTreeMap<u64, Flow>,
    by_pair: BTreeMap<(SocketAddrV4, SocketAddrV4), u64>,
    next: u64,
    buffer: Vec<u8>,
}

impl Relay {
    /// Binds the listener and routes marked packets to it. Run in the
    /// holder's network namespace.
    pub fn new() -> Result<Self> {
        bridged_traffic_skips_ip_hooks()?;
        let listener = transparent_socket(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0), true)
            .context("listen for outbound UDP")?;
        let mut socket = netlink::Socket::open()?;
        socket.run(
            &netlink::fwmark_rule(MARK, TABLE),
            "route marked packets to the UDP relay",
        )?;
        socket.run(
            &netlink::local_default_route(TABLE, netlink::index("lo")?),
            "deliver marked packets locally",
        )?;
        Ok(Self {
            listener,
            flows: BTreeMap::new(),
            by_pair: BTreeMap::new(),
            next: 0,
            buffer: vec![0; DATAGRAM],
        })
    }

    pub fn port(&self) -> Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }

    pub fn flow_count(&self) -> usize {
        self.flows.len()
    }

    /// The flows' sockets, for the holder's poll loop.
    pub fn watched(&self) -> Vec<(u64, FlowEnd, RawFd)> {
        self.flows
            .iter()
            .flat_map(|(id, flow)| {
                [
                    (*id, FlowEnd::Container, flow.container.as_raw_fd()),
                    (*id, FlowEnd::Destination, flow.destination.as_raw_fd()),
                ]
            })
            .collect()
    }

    pub(super) fn receive(&mut self, host: &HostSide, inside: impl Fn(Ipv4Addr) -> bool) {
        loop {
            let (size, source, destination) =
                match receive_original(&self.listener, &mut self.buffer) {
                    Ok((size, source, Some(destination))) => (size, source, destination),
                    Ok(_) => continue,
                    Err(_) => return,
                };
            if inside(*destination.ip()) {
                continue;
            }
            let id = match self.by_pair.get(&(source, destination)) {
                Some(id) => *id,
                None => match self.open(host, source, destination) {
                    Ok(id) => id,
                    Err(error) => {
                        eprintln!("bocker network holder: UDP to {destination}: {error:#}");
                        continue;
                    }
                },
            };
            let flow = self.flows.get_mut(&id).unwrap();
            flow.last = Instant::now();
            let _ = flow.destination.send(&self.buffer[..size]);
        }
    }

    fn open(
        &mut self,
        host: &HostSide,
        source: SocketAddrV4,
        destination: SocketAddrV4,
    ) -> Result<u64> {
        anyhow::ensure!(self.flows.len() < MAX_FLOWS, "too many UDP flows");
        let container = transparent_socket(destination, false)?;
        container.connect(source)?;
        let outside = host.udp_socket(destination)?;
        let id = self.next;
        self.next += 1;
        self.flows.insert(
            id,
            Flow {
                container,
                destination: outside,
                last: Instant::now(),
                replied: false,
            },
        );
        self.by_pair.insert((source, destination), id);
        Ok(id)
    }

    /// Moves waiting datagrams across one flow. A flow whose destination
    /// refuses (an ICMP error on the host side) closes.
    pub fn forward(&mut self, id: u64, end: FlowEnd) {
        let Some(flow) = self.flows.get_mut(&id) else {
            return;
        };
        let (from, to) = match end {
            FlowEnd::Container => (&flow.container, &flow.destination),
            FlowEnd::Destination => (&flow.destination, &flow.container),
        };
        let mut failed = false;
        loop {
            match from.recv(&mut self.buffer) {
                Ok(size) => {
                    let _ = to.send(&self.buffer[..size]);
                    flow.last = Instant::now();
                    flow.replied |= matches!(end, FlowEnd::Destination);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            self.close(id);
        }
    }

    fn close(&mut self, id: u64) {
        self.flows.remove(&id);
        self.by_pair.retain(|_, flow| *flow != id);
    }

    /// Closes flows idle for longer than their limit.
    pub fn expire(&mut self) {
        let idle: Vec<u64> = self
            .flows
            .iter()
            .filter(|(_, flow)| flow.last.elapsed() > idle_limit(flow.replied))
            .map(|(id, _)| *id)
            .collect();
        for id in idle {
            self.close(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_addresses_survive_the_round_trip_through_sockaddr_in() {
        let address = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 9), 123);
        let raw = sockaddr(address);
        assert_eq!(raw.sin_port, 123_u16.to_be());
        assert_eq!(from_sockaddr(&raw), address);
    }
}

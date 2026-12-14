//! The embedded resolver: UDP and TCP sockets on `127.0.0.11:53` inside each
//! member's endpoint namespace, answered from the holder's event loop.
//!
//! A query is answered from the members that share a network with the
//! querying container: their names, network-scoped aliases and short IDs.
//! Anything else is forwarded to the host's resolvers through a socket the
//! holder opened in the host's network namespace before it left it.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use super::{Holder, in_namespace};
use crate::networks::dns::{self, Record};

pub(super) const ADDRESS: &str = "127.0.0.11:53";
/// How long a forwarded query waits for the upstream reply.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Resolver {
    pub udp: UdpSocket,
    pub tcp: TcpListener,
}

/// Binds the resolver's sockets inside an endpoint namespace.
pub(super) fn bind(namespace: &File) -> Result<Resolver> {
    in_namespace(namespace, |_| {
        let udp = UdpSocket::bind(ADDRESS).context("bind the resolver's UDP socket")?;
        let tcp = TcpListener::bind(ADDRESS).context("bind the resolver's TCP socket")?;
        udp.set_nonblocking(true)?;
        tcp.set_nonblocking(true)?;
        Ok(Resolver { udp, tcp })
    })
}

pub(super) struct Upstream {
    pub socket: UdpSocket,
    servers: Vec<SocketAddr>,
}

/// The host's IPv4 resolvers: `BOCKER_DNS_UPSTREAM` (`IP:PORT`, comma
/// separated), or the `nameserver` lines of `/etc/resolv.conf`.
fn upstream_servers() -> Vec<SocketAddr> {
    if let Ok(list) = std::env::var("BOCKER_DNS_UPSTREAM") {
        return list
            .split(',')
            .filter_map(|entry| entry.trim().parse().ok())
            .collect();
    }
    let text = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next() == Some("nameserver"))
                .then(|| fields.next()?.parse::<IpAddr>().ok())
                .flatten()
        })
        .filter(IpAddr::is_ipv4)
        .map(|ip| SocketAddr::new(ip, 53))
        .collect()
}

/// Opens the forwarding socket. Call it while still in the host's network
/// namespace.
pub(super) fn upstream() -> Option<Upstream> {
    // Opened even without host resolvers: members can bring their own.
    let servers = upstream_servers();
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_nonblocking(true).ok()?;
    Some(Upstream { socket, servers })
}

pub(super) enum ReplyTo {
    Udp { container: String, to: SocketAddr },
    Tcp(TcpStream),
}

/// A container's `--dns` entry: `IP` (port 53) or `IP:PORT`.
pub(super) fn server(text: &str) -> anyhow::Result<SocketAddr> {
    text.parse::<SocketAddr>()
        .or_else(|_| text.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, 53)))
        .map_err(|_| anyhow::anyhow!("invalid DNS server {text:?}"))
}

pub(super) struct Pending {
    id: u16,
    /// The server asked; only its reply counts.
    server: SocketAddr,
    reply_to: ReplyTo,
    since: Instant,
}

fn write_framed(mut stream: &TcpStream, message: &[u8]) {
    let mut framed = (message.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(message);
    let _ = stream.write_all(&framed);
}

impl Holder {
    /// The links on networks `container` is on, in other members included.
    fn visible_links(&self, container: &str) -> impl Iterator<Item = &super::Link> {
        let bridges: Vec<&str> = self
            .members
            .get(container)
            .map(|member| {
                member
                    .links
                    .iter()
                    .map(|link| link.bridge.as_str())
                    .collect()
            })
            .unwrap_or_default();
        self.members
            .values()
            .flat_map(|member| &member.links)
            .filter(move |link| bridges.contains(&link.bridge.as_str()))
    }

    /// The local answer to `query`, or `None` to forward it.
    fn answer(&self, container: &str, query: &dns::Query) -> Option<Vec<Record>> {
        if query.class != 1 {
            return None;
        }
        if query.kind == dns::PTR {
            let address = dns::reverse_address(&query.name)?;
            let link = self
                .visible_links(container)
                .find(|link| link.address == address && !link.names.is_empty())?;
            return Some(vec![Record::Ptr(link.names[0].clone())]);
        }
        let mut addresses: Vec<Ipv4Addr> = self
            .visible_links(container)
            .filter(|link| link.names.contains(&query.name))
            .map(|link| link.address)
            .collect();
        if addresses.is_empty() {
            return None;
        }
        addresses.dedup();
        // A known name gets its addresses, and an empty answer for other types.
        Some(if query.kind == dns::A {
            addresses.into_iter().map(Record::A).collect()
        } else {
            Vec::new()
        })
    }

    /// Answers locally, or forwards and returns `None`.
    fn resolve(&mut self, container: &str, message: &[u8], reply_to: ReplyTo) -> Option<Vec<u8>> {
        let Ok(query) = dns::parse(message) else {
            return None;
        };
        if let Some(records) = self.answer(container, &query) {
            return Some(dns::reply(&query, dns::NOERROR, &records));
        }
        let failed = || Some(dns::reply(&query, dns::SERVFAIL, &[]));
        // A member with only internal networks has no way out, as in
        // Docker, and a forwarded query would be one.
        let has_way_out = self
            .members
            .get(container)
            .is_some_and(|member| member.links.iter().any(|link| !link.internal));
        let (true, Some(upstream)) = (has_way_out, &self.upstream) else {
            return failed();
        };
        let own = self.members.get(container).map(|member| &member.dns);
        let Some(&server) = own
            .filter(|servers| !servers.is_empty())
            .unwrap_or(&upstream.servers)
            .iter()
            .find(|server| server.is_ipv4())
        else {
            return failed();
        };
        let mut id = self.next_id;
        while self.pending.contains_key(&id) {
            id = id.wrapping_add(1);
        }
        self.next_id = id.wrapping_add(1);
        if upstream
            .socket
            .send_to(&dns::with_id(message, id), server)
            .is_err()
        {
            return failed();
        }
        self.pending.insert(
            id,
            Pending {
                id: query.id,
                server,
                reply_to,
                since: Instant::now(),
            },
        );
        None
    }

    pub(super) fn on_udp(&mut self, container: &str) {
        let mut buffer = [0u8; 4096];
        loop {
            let Some(resolver) = self
                .members
                .get(container)
                .and_then(|m| m.resolver.as_ref())
            else {
                return;
            };
            let (size, from) = match resolver.udp.recv_from(&mut buffer) {
                Ok(received) => received,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(_) => return,
            };
            let reply_to = ReplyTo::Udp {
                container: container.to_string(),
                to: from,
            };
            if let Some(reply) = self.resolve(container, &buffer[..size], reply_to)
                && let Some(resolver) = self
                    .members
                    .get(container)
                    .and_then(|m| m.resolver.as_ref())
            {
                let _ = resolver.udp.send_to(&reply, from);
            }
        }
    }

    pub(super) fn on_tcp(&mut self, container: &str) {
        let Some(resolver) = self
            .members
            .get(container)
            .and_then(|m| m.resolver.as_ref())
        else {
            return;
        };
        let Ok((mut stream, _)) = resolver.tcp.accept() else {
            return;
        };
        // One query per connection, read with a short bound.
        let read = (|| -> std::io::Result<Vec<u8>> {
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut length = [0u8; 2];
            stream.read_exact(&mut length)?;
            let mut message = vec![0u8; usize::from(u16::from_be_bytes(length))];
            stream.read_exact(&mut message)?;
            Ok(message)
        })();
        let Ok(message) = read else {
            return;
        };
        let Ok(reply_stream) = stream.try_clone() else {
            return;
        };
        if let Some(reply) = self.resolve(container, &message, ReplyTo::Tcp(reply_stream)) {
            write_framed(&stream, &reply);
        }
    }

    pub(super) fn on_upstream(&mut self) {
        let mut buffer = [0u8; 4096];
        loop {
            let Some(upstream) = &self.upstream else {
                return;
            };
            let (size, from) = match upstream.socket.recv_from(&mut buffer) {
                Ok(received) => received,
                Err(_) => return,
            };
            let Some(id) = dns::id(&buffer[..size])
                .filter(|id| self.pending.get(id).is_some_and(|p| p.server == from))
            else {
                continue;
            };
            let pending = self.pending.remove(&id).unwrap();
            let reply = dns::with_id(&buffer[..size], pending.id);
            match pending.reply_to {
                ReplyTo::Udp { container, to } => {
                    if let Some(resolver) = self
                        .members
                        .get(&container)
                        .and_then(|m| m.resolver.as_ref())
                    {
                        let _ = resolver.udp.send_to(&reply, to);
                    }
                }
                ReplyTo::Tcp(stream) => write_framed(&stream, &reply),
            }
        }
    }

    /// Drops forwarded queries that got no reply in time.
    pub(super) fn expire(&mut self) {
        self.pending
            .retain(|_, pending| pending.since.elapsed() < FORWARD_TIMEOUT);
    }
}

pub(super) type PendingQueries = BTreeMap<u16, Pending>;

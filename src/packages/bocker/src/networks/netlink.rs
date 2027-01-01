//! A small synchronous rtnetlink client: just the six requests the network
//! holder needs (bridges, veth pairs, link state, addresses, default routes
//! and link removal). Hand-written to avoid a large dependency tree.
//!
//! A netlink socket belongs to the network namespace of the thread that
//! opened it, so a socket opened after `setns` configures that namespace.

use std::{
    ffi::CString,
    io,
    net::Ipv4Addr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

use anyhow::{Context, Result};

const RTM_NEWLINK: u16 = 16;
const RTM_DELLINK: u16 = 17;
const RTM_NEWADDR: u16 = 20;
const RTM_NEWROUTE: u16 = 24;
const RTM_NEWRULE: u16 = 32;
const NLMSG_ERROR: u16 = 2;

const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_ACK: u16 = 0x4;
const NLM_F_REPLACE: u16 = 0x100;
const NLM_F_EXCL: u16 = 0x200;
const NLM_F_CREATE: u16 = 0x400;

const IFLA_ADDRESS: u16 = 1;
const IFLA_IFNAME: u16 = 3;
const IFLA_MASTER: u16 = 10;
const IFLA_LINKINFO: u16 = 18;
const IFLA_NET_NS_FD: u16 = 28;
const IFLA_INFO_KIND: u16 = 1;
const IFLA_INFO_DATA: u16 = 2;
const VETH_INFO_PEER: u16 = 1;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;
const RTA_OIF: u16 = 4;
const RTA_GATEWAY: u16 = 5;

const IFF_UP: u32 = 0x1;
const AF_INET: u8 = 2;
const RT_TABLE_MAIN: u8 = 254;
const RTPROT_BOOT: u8 = 3;
const RTN_UNICAST: u8 = 1;
const RTN_LOCAL: u8 = 2;
const RT_SCOPE_HOST: u8 = 254;
const FRA_FWMARK: u16 = 10;
const FRA_TABLE: u16 = 15;
const FR_ACT_TO_TBL: u8 = 1;

/// One request: its message type, extra header flags and body.
#[derive(Debug, PartialEq)]
pub struct Request {
    kind: u16,
    flags: u16,
    body: Vec<u8>,
}

fn align(buffer: &mut Vec<u8>) {
    while !buffer.len().is_multiple_of(4) {
        buffer.push(0);
    }
}

fn attribute(buffer: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    let length = u16::try_from(4 + payload.len()).expect("netlink attribute too long");
    buffer.extend_from_slice(&length.to_ne_bytes());
    buffer.extend_from_slice(&kind.to_ne_bytes());
    buffer.extend_from_slice(payload);
    align(buffer);
}

fn nested(buffer: &mut Vec<u8>, kind: u16, fill: impl FnOnce(&mut Vec<u8>)) {
    let start = buffer.len();
    buffer.extend_from_slice(&[0; 4]);
    fill(buffer);
    let length = u16::try_from(buffer.len() - start).expect("netlink attribute too long");
    buffer[start..start + 2].copy_from_slice(&length.to_ne_bytes());
    buffer[start + 2..start + 4].copy_from_slice(&kind.to_ne_bytes());
}

fn name(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

/// `struct ifinfomsg`: family, padding, type, index, flags, change.
fn link_header(buffer: &mut Vec<u8>, flags: u32, change: u32) {
    buffer.extend_from_slice(&[0, 0, 0, 0]);
    buffer.extend_from_slice(&0_i32.to_ne_bytes());
    buffer.extend_from_slice(&flags.to_ne_bytes());
    buffer.extend_from_slice(&change.to_ne_bytes());
}

pub fn new_bridge(bridge: &str) -> Request {
    let mut body = Vec::new();
    link_header(&mut body, 0, 0);
    attribute(&mut body, IFLA_IFNAME, &name(bridge));
    nested(&mut body, IFLA_LINKINFO, |info| {
        attribute(info, IFLA_INFO_KIND, b"bridge");
    });
    Request {
        kind: RTM_NEWLINK,
        flags: NLM_F_CREATE | NLM_F_EXCL,
        body,
    }
}

/// A veth pair whose `peer` end is created in the namespace `peer_namespace`.
/// The kernel chooses the MAC address of `peer` if there is none.
pub fn new_veth(host: &str, peer: &str, peer_namespace: i32, mac: Option<[u8; 6]>) -> Request {
    let mut body = Vec::new();
    link_header(&mut body, 0, 0);
    attribute(&mut body, IFLA_IFNAME, &name(host));
    nested(&mut body, IFLA_LINKINFO, |info| {
        attribute(info, IFLA_INFO_KIND, b"veth");
        nested(info, IFLA_INFO_DATA, |data| {
            nested(data, VETH_INFO_PEER, |peer_info| {
                link_header(peer_info, 0, 0);
                attribute(peer_info, IFLA_IFNAME, &name(peer));
                if let Some(mac) = mac {
                    attribute(peer_info, IFLA_ADDRESS, &mac);
                }
                attribute(peer_info, IFLA_NET_NS_FD, &peer_namespace.to_ne_bytes());
            });
        });
    });
    Request {
        kind: RTM_NEWLINK,
        flags: NLM_F_CREATE | NLM_F_EXCL,
        body,
    }
}

/// Brings the named link up, optionally enslaving it to `master` first.
pub fn link_up(link: &str, master: Option<u32>) -> Request {
    let mut body = Vec::new();
    link_header(&mut body, IFF_UP, IFF_UP);
    attribute(&mut body, IFLA_IFNAME, &name(link));
    if let Some(master) = master {
        attribute(&mut body, IFLA_MASTER, &master.to_ne_bytes());
    }
    Request {
        kind: RTM_NEWLINK,
        flags: 0,
        body,
    }
}

pub fn delete_link(link: &str) -> Request {
    let mut body = Vec::new();
    link_header(&mut body, 0, 0);
    attribute(&mut body, IFLA_IFNAME, &name(link));
    Request {
        kind: RTM_DELLINK,
        flags: 0,
        body,
    }
}

pub fn add_address(index: u32, address: Ipv4Addr, prefix: u8) -> Request {
    // struct ifaddrmsg: family, prefix length, flags, scope, index.
    let mut body = vec![AF_INET, prefix, 0, 0];
    body.extend_from_slice(&index.to_ne_bytes());
    attribute(&mut body, IFA_LOCAL, &address.octets());
    attribute(&mut body, IFA_ADDRESS, &address.octets());
    Request {
        kind: RTM_NEWADDR,
        flags: NLM_F_CREATE | NLM_F_EXCL,
        body,
    }
}

/// Sets the default route, in place of the one that is there.
pub fn default_route(gateway: Ipv4Addr, index: u32) -> Request {
    // struct rtmsg: family, dst_len, src_len, tos, table, protocol, scope, type, flags.
    let mut body = vec![AF_INET, 0, 0, 0, RT_TABLE_MAIN, RTPROT_BOOT, 0, RTN_UNICAST];
    body.extend_from_slice(&0_u32.to_ne_bytes());
    attribute(&mut body, RTA_GATEWAY, &gateway.octets());
    attribute(&mut body, RTA_OIF, &index.to_ne_bytes());
    Request {
        kind: RTM_NEWROUTE,
        flags: NLM_F_CREATE | NLM_F_REPLACE,
        body,
    }
}

/// Treats every IPv4 destination as local in `table`, through `lo`: packets
/// marked for transparent proxying are delivered to the holder's sockets.
pub fn local_default_route(table: u8, lo: u32) -> Request {
    let mut body = vec![
        AF_INET,
        0,
        0,
        0,
        table,
        RTPROT_BOOT,
        RT_SCOPE_HOST,
        RTN_LOCAL,
    ];
    body.extend_from_slice(&0_u32.to_ne_bytes());
    attribute(&mut body, RTA_OIF, &lo.to_ne_bytes());
    Request {
        kind: RTM_NEWROUTE,
        flags: NLM_F_CREATE | NLM_F_EXCL,
        body,
    }
}

/// Looks up `table` for packets carrying firewall mark `mark`.
pub fn fwmark_rule(mark: u32, table: u8) -> Request {
    // struct fib_rule_hdr: family, dst_len, src_len, tos, table, two
    // reserved bytes, action, flags.
    let mut body = vec![AF_INET, 0, 0, 0, table, 0, 0, FR_ACT_TO_TBL];
    body.extend_from_slice(&0_u32.to_ne_bytes());
    attribute(&mut body, FRA_FWMARK, &mark.to_ne_bytes());
    attribute(&mut body, FRA_TABLE, &u32::from(table).to_ne_bytes());
    Request {
        kind: RTM_NEWRULE,
        flags: NLM_F_CREATE | NLM_F_EXCL,
        body,
    }
}

/// The index of a link in the calling thread's network namespace.
pub fn index(link: &str) -> Result<u32> {
    let text = CString::new(link)?;
    let index = unsafe { libc::if_nametoindex(text.as_ptr()) };
    if index == 0 {
        return Err(io::Error::last_os_error()).with_context(|| format!("find link {link}"));
    }
    Ok(index)
}

pub struct Socket {
    fd: OwnedFd,
    sequence: u32,
}

impl Socket {
    /// Opens a route socket in the calling thread's network namespace.
    pub fn open() -> Result<Self> {
        let raw = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error()).context("open a netlink socket");
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        let status = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&raw const address).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if status < 0 {
            return Err(io::Error::last_os_error()).context("bind a netlink socket");
        }
        Ok(Self { fd, sequence: 0 })
    }

    /// Sends one request and waits for the kernel's acknowledgement.
    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        self.sequence += 1;
        let mut message = Vec::with_capacity(16 + request.body.len());
        let length = u32::try_from(16 + request.body.len()).expect("netlink message too long");
        message.extend_from_slice(&length.to_ne_bytes());
        message.extend_from_slice(&request.kind.to_ne_bytes());
        message.extend_from_slice(&(NLM_F_REQUEST | NLM_F_ACK | request.flags).to_ne_bytes());
        message.extend_from_slice(&self.sequence.to_ne_bytes());
        message.extend_from_slice(&0_u32.to_ne_bytes());
        message.extend_from_slice(&request.body);
        let sent = unsafe {
            libc::send(
                self.fd.as_raw_fd(),
                message.as_ptr().cast(),
                message.len(),
                0,
            )
        };
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut reply = [0_u8; 8192];
        loop {
            let received = unsafe {
                libc::recv(
                    self.fd.as_raw_fd(),
                    reply.as_mut_ptr().cast(),
                    reply.len(),
                    0,
                )
            };
            if received < 0 {
                return Err(io::Error::last_os_error());
            }
            if let Some(result) = acknowledgement(&reply[..received as usize], self.sequence) {
                return result;
            }
        }
    }

    /// Like `send`, naming the operation in the error.
    pub fn run(&mut self, request: &Request, what: &str) -> Result<()> {
        self.send(request).with_context(|| what.to_string())
    }
}

/// Finds the acknowledgement for `sequence` in a batch of replies.
fn acknowledgement(mut replies: &[u8], sequence: u32) -> Option<io::Result<()>> {
    while replies.len() >= 16 {
        let length = u32::from_ne_bytes(replies[0..4].try_into().unwrap()) as usize;
        let kind = u16::from_ne_bytes(replies[4..6].try_into().unwrap());
        let number = u32::from_ne_bytes(replies[8..12].try_into().unwrap());
        if length < 16 || length > replies.len() {
            return Some(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated netlink reply",
            )));
        }
        if kind == NLMSG_ERROR && number == sequence && length >= 20 {
            let code = i32::from_ne_bytes(replies[16..20].try_into().unwrap());
            return Some(if code == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(-code))
            });
        }
        replies = &replies[(length + 3) & !3..];
    }
    None
}

/// Treats "no such device" as success, for removing links that may be gone.
pub fn ignore_missing(result: io::Result<()>) -> Result<()> {
    match result {
        Err(error) if error.raw_os_error() == Some(libc::ENODEV) => Ok(()),
        other => Ok(other?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(bytes: &[u8]) -> Vec<u16> {
        bytes
            .chunks(2)
            .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
            .collect()
    }

    #[test]
    fn attributes_are_padded_and_nested_lengths_cover_their_children() {
        let request = new_bridge("bk-0123456789ab");
        assert_eq!(request.kind, RTM_NEWLINK);
        assert_eq!(request.flags, NLM_F_CREATE | NLM_F_EXCL);
        let body = &request.body;
        // 16-byte ifinfomsg, then IFLA_IFNAME: 4 + 16 bytes ("bk-" + 12 + NUL).
        assert_eq!(words(&body[16..20]), [20, IFLA_IFNAME]);
        assert_eq!(&body[20..36], b"bk-0123456789ab\0");
        // IFLA_LINKINFO holds IFLA_INFO_KIND "bridge": 4 + (4 + 6, padded to 12).
        assert_eq!(words(&body[36..40]), [16, IFLA_LINKINFO]);
        assert_eq!(words(&body[40..44]), [10, IFLA_INFO_KIND]);
        assert_eq!(&body[44..50], b"bridge");
        assert_eq!(body.len(), 52);
    }

    #[test]
    fn a_veth_names_its_peer_and_the_peer_namespace() {
        let body = new_veth("vbaaaaaaaaaa0", "eth0", 7, None).body;
        let peer = body
            .windows(5)
            .position(|window| window == b"eth0\0")
            .unwrap();
        // The peer's IFLA_IFNAME is preceded by its own ifinfomsg and followed by the namespace fd.
        assert_eq!(words(&body[peer - 4..peer]), [9, IFLA_IFNAME]);
        assert_eq!(words(&body[peer + 8..peer + 12]), [8, IFLA_NET_NS_FD]);
        assert_eq!(&body[peer + 12..peer + 16], &7_i32.to_ne_bytes());
        assert_eq!(body.len(), peer + 16);
    }

    #[test]
    fn addresses_and_routes_carry_ipv4_octets() {
        let address = add_address(3, Ipv4Addr::new(172, 30, 0, 2), 16).body;
        assert_eq!(&address[..4], &[AF_INET, 16, 0, 0]);
        assert_eq!(&address[4..8], &3_u32.to_ne_bytes());
        assert_eq!(&address[12..16], &[172, 30, 0, 2]);
        let route = default_route(Ipv4Addr::new(172, 30, 0, 1), 3).body;
        assert_eq!(route[4], RT_TABLE_MAIN);
        assert_eq!(words(&route[12..16]), [8, RTA_GATEWAY]);
        assert_eq!(&route[16..20], &[172, 30, 0, 1]);
    }

    #[test]
    fn the_transparent_proxy_rule_and_route_name_their_table() {
        let route = local_default_route(100, 1);
        assert_eq!(route.kind, RTM_NEWROUTE);
        assert_eq!(
            &route.body[..8],
            &[AF_INET, 0, 0, 0, 100, RTPROT_BOOT, RT_SCOPE_HOST, RTN_LOCAL]
        );
        assert_eq!(words(&route.body[12..16]), [8, RTA_OIF]);
        let rule = fwmark_rule(1, 100);
        assert_eq!(rule.kind, RTM_NEWRULE);
        assert_eq!(
            &rule.body[..8],
            &[AF_INET, 0, 0, 0, 100, 0, 0, FR_ACT_TO_TBL]
        );
        assert_eq!(words(&rule.body[12..16]), [8, FRA_FWMARK]);
        assert_eq!(&rule.body[16..20], &1_u32.to_ne_bytes());
        assert_eq!(words(&rule.body[20..24]), [8, FRA_TABLE]);
        assert_eq!(&rule.body[24..28], &100_u32.to_ne_bytes());
    }

    #[test]
    fn acknowledgements_report_kernel_errors_for_the_matching_sequence() {
        let reply = |sequence: u32, code: i32| {
            let mut message = 36_u32.to_ne_bytes().to_vec();
            message.extend_from_slice(&NLMSG_ERROR.to_ne_bytes());
            message.extend_from_slice(&0_u16.to_ne_bytes());
            message.extend_from_slice(&sequence.to_ne_bytes());
            message.extend_from_slice(&0_u32.to_ne_bytes());
            message.extend_from_slice(&code.to_ne_bytes());
            message.extend_from_slice(&[0; 16]);
            message
        };
        assert!(acknowledgement(&reply(4, 0), 4).unwrap().is_ok());
        let error = acknowledgement(&reply(4, -libc::EEXIST), 4)
            .unwrap()
            .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EEXIST));
        assert!(acknowledgement(&reply(3, 0), 4).is_none());
    }
}

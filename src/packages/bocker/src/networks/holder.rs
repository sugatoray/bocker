//! The per-store network holder: a helper process that owns the shared user
//! namespace, a network namespace with one bridge per active network, and an
//! endpoint network namespace per attached container. See
//! `docs/design/networks-b2.md` for the design.
//!
//! Clients talk to it over `<store>/network/holder.sock` with one JSON line
//! per connection. It exits after a period with no attached containers.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::Ipv4Addr,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::{DirBuilderExt, OpenOptionsExt},
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    mac::Mac,
    netlink::{self, Socket},
};

mod outbound;
mod resolver;
use crate::containers::users;

/// How long a process that is not in its member's namespace has to show as exited.
const EXIT_GRACE: Duration = Duration::from_millis(250);
/// How long a workload may take to run its program after the runtime says that
/// it started. This takes milliseconds, but an emulated CPU can need 300.
const START_GRACE: Duration = Duration::from_secs(5);
const DEFAULT_IDLE: Duration = Duration::from_secs(60);

/// How an error about an unknown container ends; clients match on it.
pub const NOT_ATTACHED: &str = "is not attached";

/// One network a container joins, as the client sends it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Attachment {
    pub network_id: String,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    pub gateway: Ipv4Addr,
    /// Names the container answers to on this network: its name, aliases
    /// and short ID.
    #[serde(default)]
    pub names: Vec<String>,
    /// An internal network has no way out of the holder.
    #[serde(default)]
    pub internal: bool,
    /// The network's name, and its priority as the way out.
    #[serde(default)]
    pub network: String,
    #[serde(default)]
    pub gw_priority: i64,
    /// None lets the kernel choose.
    #[serde(default)]
    pub mac: Option<Mac>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    /// Creates the container's endpoint namespace and links. With `pid`, the
    /// links go into that running process's namespace instead (re-attach).
    Attach {
        container: String,
        endpoints: Vec<Attachment>,
        #[serde(default)]
        pid: Option<i32>,
        /// The container's own DNS servers (`--dns`), as `IP` or `IP:PORT`.
        /// Names the holder doesn't know go there instead of the host's.
        #[serde(default)]
        dns: Vec<String>,
    },
    Detach {
        container: String,
    },
    /// The member's workload is running as `pid`, inside its endpoint
    /// namespace. The holder detaches the member when that process exits.
    Started {
        container: String,
        pid: i32,
    },
    /// Adds a network to a running member.
    Connect {
        container: String,
        endpoint: Attachment,
    },
    /// Removes a network from a running member.
    Disconnect {
        container: String,
        network_id: String,
    },
    Status,
}

/// One veth pair to create: `host` in the holder's namespace on `bridge`,
/// `peer` in the container's endpoint namespace.
#[derive(Clone, Debug, PartialEq)]
struct Link {
    bridge: String,
    host: String,
    peer: String,
    address: Ipv4Addr,
    prefix_len: u8,
    gateway: Ipv4Addr,
    default_route: bool,
    /// Lowercase, without a trailing dot.
    names: Vec<String>,
    internal: bool,
    network: String,
    gw_priority: i64,
    mac: Option<Mac>,
}

impl Link {
    /// N in the container's `ethN`.
    fn number(&self) -> usize {
        self.peer[3..].parse().unwrap_or(usize::MAX)
    }
}

fn is_hex(text: &str, shortest: usize) -> bool {
    text.len() >= shortest
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `bk-` and the first 12 hex digits of the network ID: 15 characters, the
/// longest interface name Linux allows.
fn bridge_name(network_id: &str) -> String {
    format!("bk-{}", &network_id[..12])
}

fn check_network_id(network_id: &str) -> Result<()> {
    ensure!(is_hex(network_id, 12), "invalid network ID {network_id:?}");
    Ok(())
}

/// The link for `endpoint` as the container's interface number `index`.
fn link(container: &str, index: usize, endpoint: &Attachment) -> Result<Link> {
    ensure!(is_hex(container, 12), "invalid container ID {container:?}");
    ensure!(index < 1000, "too many networks");
    check_network_id(&endpoint.network_id)?;
    ensure!(
        (1..=30).contains(&endpoint.prefix_len),
        "invalid prefix length {}",
        endpoint.prefix_len
    );
    let mask = u32::MAX << (32 - u32::from(endpoint.prefix_len));
    let (address, gateway) = (u32::from(endpoint.address), u32::from(endpoint.gateway));
    ensure!(
        address & mask == gateway & mask && address != gateway,
        "address {} is not a host on gateway {}'s subnet",
        endpoint.address,
        endpoint.gateway
    );
    Ok(Link {
        bridge: bridge_name(&endpoint.network_id),
        host: format!("vb{}{index}", &container[..10]),
        peer: format!("eth{index}"),
        address: endpoint.address,
        prefix_len: endpoint.prefix_len,
        gateway: endpoint.gateway,
        default_route: false,
        names: endpoint
            .names
            .iter()
            .map(|name| name.trim_end_matches('.').to_ascii_lowercase())
            .filter(|name| !name.is_empty())
            .collect(),
        internal: endpoint.internal,
        network: endpoint.network.clone(),
        gw_priority: endpoint.gw_priority,
        mac: endpoint.mac,
    })
}

/// Marks the link that carries the default route, and returns it if that is
/// a change. As in Docker, it is the one with the highest gateway priority,
/// then the first by network name. An internal network has no way out, so it
/// never is.
fn choose_route(links: &mut [Link]) -> Option<Link> {
    let chosen = links
        .iter()
        .enumerate()
        .filter(|(_, link)| !link.internal)
        // A Bocker from before the priorities sends no names: then the route
        // stays where it is.
        .min_by_key(|(_, link)| {
            (
                Reverse(link.gw_priority),
                link.network.clone(),
                !link.default_route,
            )
        })
        .map(|(index, _)| index)?;
    if links[chosen].default_route {
        return None;
    }
    for (index, link) in links.iter_mut().enumerate() {
        link.default_route = index == chosen;
    }
    Some(links[chosen].clone())
}

/// Names and routes for a container's links.
fn plan(container: &str, endpoints: &[Attachment]) -> Result<Vec<Link>> {
    ensure!(is_hex(container, 12), "invalid container ID {container:?}");
    ensure!(!endpoints.is_empty(), "attach needs at least one network");
    let mut seen = BTreeSet::new();
    let mut links = endpoints
        .iter()
        .enumerate()
        .map(|(index, endpoint)| {
            let link = link(container, index, endpoint)?;
            ensure!(
                seen.insert(link.bridge.clone()),
                "network {} is listed twice",
                endpoint.network_id
            );
            Ok(link)
        })
        .collect::<Result<Vec<_>>>()?;
    choose_route(&mut links);
    Ok(links)
}

/// Whether `pid` lives in the network namespace `namespace` refers to.
fn in_same_namespace(namespace: &File, pid: i32) -> Result<bool> {
    let theirs = match fs::metadata(format!("/proc/{pid}/ns/net")) {
        Ok(theirs) => theirs,
        // A process outside the shared user namespace is hidden from the
        // holder, so it cannot be a member's workload.
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return Ok(false),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("find the network namespace of process {pid}"));
        }
    };
    let ours = namespace.metadata()?;
    use std::os::unix::fs::MetadataExt;
    Ok(theirs.dev() == ours.dev() && theirs.ino() == ours.ino())
}

/// Kernel flags of a process (`linux/sched.h`): it has begun to exit, and it
/// has not run a program since its fork.
const PF_EXITING: u32 = 0x4;
const PF_FORKNOEXEC: u32 = 0x40;

/// Where a process stands, from the text of `/proc/PID/stat`.
#[derive(Debug, PartialEq)]
enum Stage {
    /// Still the runtime's own code, which is hidden from the holder.
    Starting,
    Running,
    /// Gone, a zombie that its parent hasn't reaped, or about to be one. An
    /// exiting process gives up its namespaces before it shows as a zombie.
    Exited,
}

fn stage(pid: i32) -> Stage {
    fs::read_to_string(format!("/proc/{pid}/stat")).map_or(Stage::Exited, |stat| stage_in(&stat))
}

fn stage_in(stat: &str) -> Stage {
    // The command name before the state can hold any character.
    let mut fields = stat
        .rsplit_once(") ")
        .map_or("", |(_, rest)| rest)
        .split(' ');
    let state = fields.next();
    // The flags are the sixth field after the state.
    let flags = fields.nth(5).and_then(|flags| flags.parse().ok());
    let flags: u32 = flags.unwrap_or_default();
    if matches!(state, Some("Z" | "X")) || flags & PF_EXITING != 0 {
        Stage::Exited
    } else if flags & PF_FORKNOEXEC != 0 {
        Stage::Starting
    } else {
        Stage::Running
    }
}

/// A file descriptor that becomes readable when process `pid` exits.
fn pidfd(pid: i32) -> Result<OwnedFd> {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("watch process {pid}"));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

/// Brings up `lo` and gives each link its address, state and route, inside
/// the member's namespace.
fn configure(namespace: &File, links: &[Link]) -> Result<()> {
    in_namespace(namespace, |socket| {
        socket.run(&netlink::link_up("lo", None), "bring up lo")?;
        for link in links {
            let index = netlink::index(&link.peer)?;
            socket.run(
                &netlink::add_address(index, link.address, link.prefix_len),
                &format!("address {}", link.peer),
            )?;
            socket.run(
                &netlink::link_up(&link.peer, None),
                &format!("bring up {}", link.peer),
            )?;
            if link.default_route {
                socket.run(
                    &netlink::default_route(link.gateway, index),
                    &format!("route through {}", link.gateway),
                )?;
            }
        }
        Ok(())
    })
}

/// Moves the default route to another of the member's links when the rule
/// says so.
fn reroute(member: &mut Member) -> Result<()> {
    let Some(link) = choose_route(&mut member.links) else {
        return Ok(());
    };
    in_namespace(&member.namespace, |socket| {
        socket.run(
            &netlink::default_route(link.gateway, netlink::index(&link.peer)?),
            &format!("route through {}", link.gateway),
        )
    })
}

/// Runs `work` on a thread that has joined `namespace`, with a netlink socket
/// opened there.
fn in_namespace<T: Send>(
    namespace: &File,
    work: impl FnOnce(&mut Socket) -> Result<T> + Send,
) -> Result<T> {
    let fd = namespace.as_raw_fd();
    thread::scope(|scope| {
        scope
            .spawn(move || {
                if unsafe { libc::setns(fd, libc::CLONE_NEWNET) } < 0 {
                    return Err(std::io::Error::last_os_error())
                        .context("enter an endpoint namespace");
                }
                work(&mut Socket::open()?)
            })
            .join()
            .map_err(|_| anyhow!("an endpoint namespace thread panicked"))?
    })
}

/// A new network namespace, kept only by the returned file.
fn new_namespace() -> Result<File> {
    thread::spawn(|| {
        if unsafe { libc::unshare(libc::CLONE_NEWNET) } < 0 {
            return Err(std::io::Error::last_os_error()).context("create an endpoint namespace");
        }
        Ok(File::open("/proc/thread-self/ns/net")?)
    })
    .join()
    .map_err(|_| anyhow!("the namespace thread panicked"))?
}

struct Member {
    namespace: File,
    /// Links whose veth pair exists, each holding a use of its bridge.
    links: Vec<Link>,
    /// Exits when the member's workload does, once `started` names it.
    workload: Option<OwnedFd>,
    /// The resolver's sockets in the member's namespace.
    resolver: Option<resolver::Resolver>,
    /// Where its forwarded queries go; empty for the host's resolvers.
    dns: Vec<std::net::SocketAddr>,
}

/// A bridge, how many links use it, and what the way out needs to know.
struct Bridge {
    users: usize,
    /// `address/prefix` of the network's subnet.
    subnet: String,
    network: u32,
    mask: u32,
    internal: bool,
}

struct Holder {
    pid: u32,
    netlink: Socket,
    members: BTreeMap<String, Member>,
    bridges: BTreeMap<String, Bridge>,
    /// Outbound TCP for networks that are not internal, when nftables works.
    outbound: Option<outbound::Outbound>,
    /// Forwards names the holder doesn't know to the host's resolvers.
    upstream: Option<resolver::Upstream>,
    pending: resolver::PendingQueries,
    next_id: u16,
}

impl Holder {
    fn handle(&mut self, request: Result<Request>) -> Value {
        let result = request.and_then(|request| match request {
            Request::Attach {
                container,
                endpoints,
                pid,
                dns,
            } => self.attach(&container, &endpoints, pid, &dns),
            Request::Detach { container } => self.detach(&container),
            Request::Started { container, pid } => self.started(&container, pid),
            Request::Connect {
                container,
                endpoint,
            } => self.connect(&container, &endpoint),
            Request::Disconnect {
                container,
                network_id,
            } => self.disconnect(&container, &network_id),
            Request::Status => Ok(self.status()),
        });
        result.unwrap_or_else(|error| json!({"ok": false, "error": format!("{error:#}")}))
    }

    fn paths(&self, container: &str) -> Value {
        let fd = self.members[container].namespace.as_raw_fd();
        json!({
            "ok": true,
            "netns_path": format!("/proc/{}/fd/{fd}", self.pid),
            "userns_path": format!("/proc/{}/ns/user", self.pid),
        })
    }

    fn attach(
        &mut self,
        container: &str,
        endpoints: &[Attachment],
        pid: Option<i32>,
        dns: &[String],
    ) -> Result<Value> {
        if self.members.contains_key(container) {
            return Ok(self.paths(container));
        }
        let links = plan(container, endpoints)?;
        let dns = dns
            .iter()
            .map(|server| resolver::server(server))
            .collect::<Result<Vec<_>>>()?;
        let namespace = match pid {
            Some(pid) => {
                ensure!(pid > 0, "invalid process ID {pid}");
                File::open(format!("/proc/{pid}/ns/net"))
                    .with_context(|| format!("open the network namespace of process {pid}"))?
            }
            None => new_namespace()?,
        };
        let mut member = Member {
            namespace,
            links: Vec::new(),
            workload: None,
            resolver: None,
            dns,
        };
        let wired = self.wire(&mut member, links).and_then(|()| {
            member.resolver = Some(resolver::bind(&member.namespace)?);
            Ok(())
        });
        if let Err(error) = wired {
            self.unwire(&member);
            return Err(error);
        }
        self.members.insert(container.to_string(), member);
        Ok(self.paths(container))
    }

    fn wire(&mut self, member: &mut Member, links: Vec<Link>) -> Result<()> {
        // A reused namespace may still hold links from a holder that died.
        in_namespace(&member.namespace, |socket| {
            for link in &links {
                netlink::ignore_missing(socket.send(&netlink::delete_link(&link.peer)))?;
            }
            Ok(())
        })?;
        for link in links {
            self.add_link(member, link)?;
        }
        configure(&member.namespace, &member.links)
    }

    /// Creates the veth pair for `link` on its bridge and records it.
    fn add_link(&mut self, member: &mut Member, link: Link) -> Result<()> {
        self.retain_bridge(&link)?;
        let created = (|| {
            let request = netlink::new_veth(
                &link.host,
                &link.peer,
                member.namespace.as_raw_fd(),
                link.mac.map(|mac| mac.0),
            );
            self.netlink
                .run(&request, &format!("create link {}", link.host))?;
            let master = netlink::index(&link.bridge)?;
            self.netlink.run(
                &netlink::link_up(&link.host, Some(master)),
                &format!("connect {} to {}", link.host, link.bridge),
            )
        })();
        if let Err(error) = created {
            self.remove_link(&link);
            return Err(error);
        }
        member.links.push(link);
        member.links.sort_by_key(Link::number);
        Ok(())
    }

    /// Deletes a link's holder end, which removes the pair, and releases its
    /// bridge.
    fn remove_link(&mut self, link: &Link) {
        if let Err(error) =
            netlink::ignore_missing(self.netlink.send(&netlink::delete_link(&link.host)))
        {
            eprintln!("bocker network holder: remove {}: {error:#}", link.host);
        }
        self.release_bridge(&link.bridge);
    }

    fn retain_bridge(&mut self, link: &Link) -> Result<()> {
        if let Some(bridge) = self.bridges.get_mut(&link.bridge) {
            bridge.users += 1;
            return Ok(());
        }
        let created = (|| {
            self.netlink.run(
                &netlink::new_bridge(&link.bridge),
                &format!("create bridge {}", link.bridge),
            )?;
            let index = netlink::index(&link.bridge)?;
            self.netlink.run(
                &netlink::add_address(index, link.gateway, link.prefix_len),
                &format!("address bridge {}", link.bridge),
            )?;
            self.netlink.run(
                &netlink::link_up(&link.bridge, None),
                &format!("bring up {}", link.bridge),
            )
        })();
        if let Err(error) = created {
            let _ = self.netlink.send(&netlink::delete_link(&link.bridge));
            return Err(error);
        }
        let mask = u32::MAX << (32 - u32::from(link.prefix_len));
        let network = u32::from(link.gateway) & mask;
        let bridge = Bridge {
            users: 1,
            subnet: format!("{}/{}", Ipv4Addr::from(network), link.prefix_len),
            network,
            mask,
            internal: link.internal,
        };
        if let Some(outbound) = &self.outbound
            && let Err(error) = outbound.add_bridge(&link.bridge, &bridge.subnet, bridge.internal)
        {
            eprintln!(
                "bocker network holder: outbound access for {}: {error:#}",
                link.bridge
            );
        }
        self.bridges.insert(link.bridge.clone(), bridge);
        Ok(())
    }

    /// Whether `address` is inside any active network's subnet.
    fn inside(&self, address: Ipv4Addr) -> bool {
        let address = u32::from(address);
        self.bridges
            .values()
            .any(|bridge| address & bridge.mask == bridge.network)
    }

    fn on_outbound(&self) {
        if let Some(outbound) = &self.outbound {
            outbound.accept(|address| self.inside(address));
        }
    }

    fn on_udp_outbound(&mut self) {
        let subnets: Vec<(u32, u32)> = self
            .bridges
            .values()
            .map(|bridge| (bridge.network, bridge.mask))
            .collect();
        if let Some(outbound) = &mut self.outbound {
            outbound.receive_udp(|address| {
                let address = u32::from(address);
                subnets
                    .iter()
                    .any(|(network, mask)| address & mask == *network)
            });
        }
    }

    fn release_bridge(&mut self, bridge: &str) {
        let Some(entry) = self.bridges.get_mut(bridge) else {
            return;
        };
        entry.users -= 1;
        if entry.users == 0 {
            let entry = self.bridges.remove(bridge).unwrap();
            if let Some(outbound) = &self.outbound
                && let Err(error) = outbound.remove_bridge(bridge, &entry.subnet, entry.internal)
            {
                eprintln!("bocker network holder: outbound access for {bridge}: {error:#}");
            }
            if let Err(error) =
                netlink::ignore_missing(self.netlink.send(&netlink::delete_link(bridge)))
            {
                eprintln!("bocker network holder: remove {bridge}: {error:#}");
            }
        }
    }

    /// Removes a member's links.
    fn unwire(&mut self, member: &Member) {
        for link in &member.links {
            self.remove_link(link);
        }
    }

    fn member(&mut self, container: &str) -> Result<&mut Member> {
        self.members
            .get_mut(container)
            .with_context(|| format!("container {container} {NOT_ATTACHED}"))
    }

    fn detach(&mut self, container: &str) -> Result<Value> {
        let member = self
            .members
            .remove(container)
            .with_context(|| format!("container {container} {NOT_ATTACHED}"))?;
        self.unwire(&member);
        Ok(json!({"ok": true}))
    }

    fn started(&mut self, container: &str, pid: i32) -> Result<Value> {
        ensure!(pid > 0, "invalid process ID {pid}");
        let member = self.member(container)?;
        let began = Instant::now();
        let mut deadline = began + EXIT_GRACE;
        loop {
            let stage = stage(pid);
            // The workload already exited, so the member is done.
            if stage == Stage::Exited {
                return self.detach(container);
            }
            let found = in_same_namespace(&member.namespace, pid);
            if matches!(found, Ok(true)) {
                break;
            }
            // The runtime calls a container started a moment before its
            // process runs the program, and hides that process until then.
            if stage == Stage::Starting && began.elapsed() < START_GRACE {
                deadline = Instant::now() + EXIT_GRACE;
            }
            // The process can change between the two looks, so look again
            // before refusing one.
            if Instant::now() >= deadline {
                found?;
                bail!("process {pid} is not in the network namespace of container {container}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        member.workload = Some(pidfd(pid)?);
        Ok(json!({"ok": true}))
    }

    fn connect(&mut self, container: &str, endpoint: &Attachment) -> Result<Value> {
        let mut member = self
            .members
            .remove(container)
            .with_context(|| format!("container {container} {NOT_ATTACHED}"))?;
        let result = self.connect_member(container, &mut member, endpoint);
        self.members.insert(container.to_string(), member);
        result.map(|()| json!({"ok": true}))
    }

    fn connect_member(
        &mut self,
        container: &str,
        member: &mut Member,
        endpoint: &Attachment,
    ) -> Result<()> {
        check_network_id(&endpoint.network_id)?;
        let bridge = bridge_name(&endpoint.network_id);
        ensure!(
            member.links.iter().all(|link| link.bridge != bridge),
            "container {container} is already connected to network {}",
            endpoint.network_id
        );
        // The lowest free interface number, as a later start would not reuse
        // names either way.
        let index = (0..)
            .find(|index| {
                let peer = format!("eth{index}");
                member.links.iter().all(|link| link.peer != peer)
            })
            .unwrap();
        let new = link(container, index, endpoint)?;
        self.add_link(member, new.clone())?;
        let wired =
            configure(&member.namespace, std::slice::from_ref(&new)).and_then(|()| reroute(member));
        if let Err(error) = wired {
            member.links.retain(|link| link.peer != new.peer);
            self.remove_link(&new);
            // Its route, if it had one, went with it.
            let _ = reroute(member);
            return Err(error);
        }
        Ok(())
    }

    fn disconnect(&mut self, container: &str, network_id: &str) -> Result<Value> {
        check_network_id(network_id)?;
        let bridge = bridge_name(network_id);
        let member = self.member(container)?;
        let position = member
            .links
            .iter()
            .position(|link| link.bridge == bridge)
            .with_context(|| {
                format!("container {container} is not connected to network {network_id}")
            })?;
        let removed = member.links.remove(position);
        self.remove_link(&removed);
        // Its route, if it had one, went with the link.
        reroute(self.member(container)?)?;
        Ok(json!({"ok": true}))
    }

    /// Detaches members whose workload has exited.
    fn reap(&mut self, exited: &[String]) {
        for container in exited {
            if let Err(error) = self.detach(container) {
                eprintln!("bocker network holder: {error:#}");
            }
        }
    }

    fn status(&self) -> Value {
        let containers: serde_json::Map<String, Value> = self
            .members
            .iter()
            .map(|(id, member)| {
                let mut entry = self.paths(id);
                entry["links"] = json!(
                    member
                        .links
                        .iter()
                        .map(|link| &link.host)
                        .collect::<Vec<_>>()
                );
                entry["dns"] = json!(
                    member
                        .dns
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                );
                entry.as_object_mut().unwrap().remove("ok");
                (id.clone(), entry)
            })
            .collect();
        json!({
            "ok": true,
            "pid": self.pid,
            "containers": containers,
            "bridges": self.bridges.keys().collect::<Vec<_>>(),
            "outbound": self.outbound.is_some(),
            "udp_flows": self.outbound.as_ref().map(|outbound| outbound.udp.flow_count()),
        })
    }

    fn serve_connection(&mut self, stream: UnixStream) -> Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        let request = serde_json::from_str(&line).context("invalid network holder request");
        let mut reply = self.handle(request).to_string();
        reply.push('\n');
        (&stream).write_all(reply.as_bytes())?;
        Ok(())
    }
}

/// The control socket's address. A Unix socket path is limited to 108
/// bytes, so a long store path is reached through the directory's open file
/// descriptor under `/proc/self/fd`, which stays short.
struct SocketPath {
    path: PathBuf,
    _directory: Option<File>,
}

impl SocketPath {
    fn new(directory: &Path) -> Result<Self> {
        let path = directory.join("holder.sock");
        if path.as_os_str().len() < 100 {
            return Ok(Self {
                path,
                _directory: None,
            });
        }
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(directory)
            .with_context(|| format!("open {}", directory.display()))?;
        Ok(Self {
            path: PathBuf::from(format!("/proc/self/fd/{}/holder.sock", handle.as_raw_fd())),
            _directory: Some(handle),
        })
    }
}

fn idle_time() -> Duration {
    std::env::var("BOCKER_NETWORK_HOLDER_IDLE_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .map_or(DEFAULT_IDLE, Duration::from_millis)
}

fn lock_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    file.lock_exclusive()?;
    Ok(file)
}

fn os_ok(status: libc::c_int, what: &str) -> Result<()> {
    if status < 0 {
        return Err(std::io::Error::last_os_error()).context(what.to_string());
    }
    Ok(())
}

/// What the holder's event loop waits on.
enum Watch {
    Control,
    Outbound,
    UdpOutbound,
    Flow(u64, outbound::FlowEnd),
    Upstream,
    Udp(String),
    Tcp(String),
    Workload(String),
}

/// The holder process (`bocker internal-network-holder`). It must start
/// single-threaded: entering a user namespace requires that.
pub fn serve(root: &Path, join: Option<PathBuf>) -> Result<()> {
    let directory = root.join("network");
    let _lock = lock_file(&directory.join("holder.lock"))?;
    if let Some(path) = join {
        // Re-attach: share the user namespace running members already use.
        let user = File::open(&path).with_context(|| format!("open {}", path.display()))?;
        os_ok(
            unsafe { libc::setns(user.as_raw_fd(), libc::CLONE_NEWUSER) },
            "join the members' user namespace",
        )?;
    } else {
        os_ok(
            unsafe { libc::unshare(libc::CLONE_NEWUSER) },
            "create a user namespace",
        )?;
        // The client maps IDs from outside, by this process ID, then says so.
        println!("unshared {}", std::process::id());
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        ensure!(
            line.trim() == "mapped",
            "the client did not map the user namespace"
        );
    }
    // Opened in the host's network namespace, before leaving it.
    let upstream = resolver::upstream();
    let host_side = outbound::host_side();
    os_ok(
        unsafe { libc::unshare(libc::CLONE_NEWNET) },
        "create the holder's network namespace",
    )?;
    // New namespaces can inherit IPv4 forwarding. Only the outbound relays
    // should move traffic off a bridge, never the kernel's IP router.
    let forwarding = "/proc/sys/net/ipv4/ip_forward";
    if fs::read_to_string(forwarding)?.trim() != "0" {
        fs::write(forwarding, "0\n").context("disable forwarding in the network holder")?;
    }
    let socket_path = directory.join("holder.sock");
    let _ = fs::remove_file(&socket_path);
    let address = SocketPath::new(&directory)?;
    let listener = UnixListener::bind(&address.path)
        .with_context(|| format!("listen on {}", socket_path.display()))?;
    let mut holder = Holder {
        pid: std::process::id(),
        netlink: Socket::open()?,
        members: BTreeMap::new(),
        bridges: BTreeMap::new(),
        outbound: outbound::Outbound::new(host_side)
            .inspect_err(|error| {
                eprintln!("bocker network holder: no outbound access: {error:#}");
            })
            .ok(),
        upstream,
        pending: BTreeMap::new(),
        next_id: 1,
    };
    println!("ready");
    std::io::stdout().flush()?;
    let null = File::options().read(true).write(true).open("/dev/null")?;
    unsafe {
        libc::dup2(null.as_raw_fd(), 0);
        libc::dup2(null.as_raw_fd(), 1);
    }

    let idle = idle_time();
    let mut idle_since = Instant::now();
    loop {
        let timeout = if holder.members.is_empty() {
            let left = idle.saturating_sub(idle_since.elapsed());
            if left.is_zero() {
                // Unlink first so no new client reaches a holder that is leaving.
                let _ = fs::remove_file(&socket_path);
                return Ok(());
            }
            i32::try_from(left.as_millis().max(1)).unwrap_or(i32::MAX)
        } else {
            -1
        };
        // Forwarded queries and UDP flows need their timeouts checked.
        let flows = holder
            .outbound
            .as_ref()
            .is_some_and(|outbound| outbound.udp.flow_count() > 0);
        let timeout = if holder.pending.is_empty() && !flows {
            timeout
        } else {
            1000
        };
        let mut watched: Vec<(Watch, RawFd)> = vec![(Watch::Control, listener.as_raw_fd())];
        if let Some(upstream) = &holder.upstream {
            watched.push((Watch::Upstream, upstream.socket.as_raw_fd()));
        }
        if let Some(outbound) = &holder.outbound {
            watched.push((Watch::Outbound, outbound.listener.as_raw_fd()));
            watched.push((Watch::UdpOutbound, outbound.udp.listener.as_raw_fd()));
            for (id, end, fd) in outbound.udp.watched() {
                watched.push((Watch::Flow(id, end), fd));
            }
        }
        for (id, member) in &holder.members {
            if let Some(resolver) = &member.resolver {
                watched.push((Watch::Udp(id.clone()), resolver.udp.as_raw_fd()));
                watched.push((Watch::Tcp(id.clone()), resolver.tcp.as_raw_fd()));
            }
            if let Some(workload) = &member.workload {
                watched.push((Watch::Workload(id.clone()), workload.as_raw_fd()));
            }
        }
        let mut polls: Vec<libc::pollfd> = watched
            .iter()
            .map(|(_, fd)| libc::pollfd {
                fd: *fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, timeout) };
        holder.expire();
        if let Some(outbound) = &mut holder.outbound {
            outbound.udp.expire();
        }
        if ready <= 0 {
            continue;
        }
        let mut exited = Vec::new();
        for ((watch, _), poll) in watched.into_iter().zip(&polls) {
            if poll.revents == 0 {
                continue;
            }
            match watch {
                Watch::Control => {
                    if let Ok((stream, _)) = listener.accept()
                        && let Err(error) = holder.serve_connection(stream)
                    {
                        eprintln!("bocker network holder: {error:#}");
                    }
                }
                Watch::Upstream => holder.on_upstream(),
                Watch::Outbound => holder.on_outbound(),
                Watch::UdpOutbound => holder.on_udp_outbound(),
                Watch::Flow(id, end) => {
                    if let Some(outbound) = &mut holder.outbound {
                        outbound.udp.forward(id, end);
                    }
                }
                Watch::Udp(id) => holder.on_udp(&id),
                Watch::Tcp(id) => holder.on_tcp(&id),
                Watch::Workload(id) => exited.push(id),
            }
        }
        holder.reap(&exited);
        if holder.members.is_empty() {
            idle_since = Instant::now();
        }
    }
}

/// Sends one request to the store's holder, starting a holder when none is
/// running, and returns its reply.
pub fn request(root: &Path, body: &Value) -> Result<Value> {
    let directory = root.join("network");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .with_context(|| format!("create {}", directory.display()))?;
    // Serializes clients, so only one of them starts a holder.
    let _start = lock_file(&directory.join("start.lock"))?;
    let address = SocketPath::new(&directory)?;
    let socket = &address.path;
    let line = format!("{body}\n");
    let join = (body["op"] == "attach")
        .then(|| body["pid"].as_i64())
        .flatten()
        .map(|pid| PathBuf::from(format!("/proc/{pid}/ns/user")));
    let mut last = None;
    // A second try covers a holder that left between connect and reply.
    for _ in 0..2 {
        let stream = match UnixStream::connect(socket) {
            Ok(stream) => stream,
            Err(_) => {
                start(root, &directory, join.as_deref())?;
                UnixStream::connect(socket).context("connect to the network holder")?
            }
        };
        match exchange(stream, &line) {
            Ok(reply) => return Ok(reply),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap())
}

/// Sends one request to the store's holder only if one is running; `None`
/// when none is, or when it left before replying.
pub fn request_running(root: &Path, body: &Value) -> Result<Option<Value>> {
    let directory = root.join("network");
    if !directory.join("holder.sock").exists() {
        return Ok(None);
    }
    let address = SocketPath::new(&directory)?;
    let Ok(stream) = UnixStream::connect(&address.path) else {
        return Ok(None);
    };
    Ok(exchange(stream, &format!("{body}\n")).ok())
}

fn exchange(stream: UnixStream, line: &str) -> Result<Value> {
    (&stream).write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply)?;
    ensure!(
        !reply.is_empty(),
        "the network holder closed the connection"
    );
    Ok(serde_json::from_str(&reply)?)
}

fn start(root: &Path, directory: &Path, join: Option<&Path>) -> Result<()> {
    let log_path = directory.join("holder.log");
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("internal-network-holder");
    if let Some(join) = join {
        command.arg("--join-userns").arg(join);
    }
    command
        .env("BOCKER_HOME", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log);
    let (mut input, output) = spawn_detached(&mut command).context("start the network holder")?;
    let mut output = BufReader::new(output);
    let mut holder = None;
    let started = (|| {
        loop {
            let mut line = String::new();
            if output.read_line(&mut line)? == 0 {
                bail!(
                    "the network holder failed to start: {}",
                    log_tail(&log_path)
                );
            }
            match line.trim().split_once(' ') {
                Some(("unshared", pid)) => {
                    let pid: u32 = pid.parse().context("invalid holder process ID")?;
                    holder = Some(pid);
                    map_user(pid)?;
                    writeln!(input, "mapped")?;
                }
                _ if line.trim() == "ready" => return Ok(()),
                _ => bail!("unexpected network holder output {:?}", line.trim()),
            }
        }
    })();
    if started.is_err()
        && let Some(pid) = holder
    {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    started
}

/// Starts `command` in its own session as an orphan, and returns its piped
/// stdin and stdout. A middle process forks the command and exits at once,
/// so init adopts it: no long-lived caller, such as the monitor, keeps it
/// as a zombie once it exits.
fn spawn_detached(command: &mut Command) -> Result<(ChildStdin, ChildStdout)> {
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // fork and _exit are async-signal-safe, so they may run here.
            match libc::fork() {
                -1 => Err(std::io::Error::last_os_error()),
                // The grandchild goes on to exec the command.
                0 => Ok(()),
                // The middle process leaves without exec. The spawn's error
                // pipe stays open until the grandchild execs, so a failed
                // exec is still reported.
                _ => libc::_exit(0),
            }
        });
    }
    let mut child = command.spawn()?;
    let input = child.stdin.take().context("missing stdin pipe")?;
    let output = child.stdout.take().context("missing stdout pipe")?;
    // Reap the middle process.
    child.wait()?;
    Ok((input, output))
}

fn log_tail(path: &Path) -> String {
    let mut text = String::new();
    let _ = File::open(path).and_then(|mut file| file.read_to_string(&mut text));
    text.lines().last().unwrap_or("no output").to_string()
}

/// Maps the new user namespace of the holder or of a cleanup helper: root is the invoking user, and
/// subordinate ranges follow when `newuidmap`/`newgidmap` can install them.
pub(crate) fn map_user(pid: u32) -> Result<()> {
    let (uids, gids, helpers) = users::holder_mappings();
    let arguments = |ranges: &[[u64; 3]]| -> Vec<String> {
        ranges.iter().flatten().map(u64::to_string).collect()
    };
    if helpers {
        for (tool, ranges) in [("newuidmap", &uids), ("newgidmap", &gids)] {
            let status = Command::new(tool)
                .arg(pid.to_string())
                .args(arguments(ranges))
                .status()
                .with_context(|| format!("run {tool}"))?;
            ensure!(status.success(), "{tool} failed with {status}");
        }
        return Ok(());
    }
    let lines = |ranges: &[[u64; 3]]| -> String {
        ranges
            .iter()
            .map(|[inside, outside, size]| format!("{inside} {outside} {size}\n"))
            .collect()
    };
    let proc = PathBuf::from(format!("/proc/{pid}"));
    fs::write(proc.join("setgroups"), "deny").context("deny setgroups in the holder")?;
    fs::write(proc.join("uid_map"), lines(&uids)).context("map the holder's UIDs")?;
    fs::write(proc.join("gid_map"), lines(&gids)).context("map the holder's GIDs")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn endpoint(network: char, address: [u8; 4], gateway: [u8; 4]) -> Attachment {
        Attachment {
            network_id: network.to_string().repeat(64),
            address: Ipv4Addr::from(address),
            prefix_len: 16,
            gateway: Ipv4Addr::from(gateway),
            names: Vec::new(),
            internal: false,
            network: String::new(),
            gw_priority: 0,
            mac: None,
        }
    }

    /// The parent and session IDs from `/proc/PID/stat`.
    fn parent_and_session(pid: u32) -> (u32, u32) {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let fields: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        (fields[1].parse().unwrap(), fields[3].parse().unwrap())
    }

    #[test]
    fn detached_processes_are_not_children_of_the_caller() {
        // A long-lived caller such as the monitor would otherwise keep the
        // holder as a zombie after it exits.
        let mut command = Command::new("sh");
        command
            .args(["-c", "echo $$; exec sleep 5"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let (_input, output) = spawn_detached(&mut command).unwrap();
        let mut line = String::new();
        BufReader::new(output).read_line(&mut line).unwrap();
        let pid: u32 = line.trim().parse().unwrap();
        let (parent, session) = parent_and_session(pid);
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        assert_ne!(parent, std::process::id());
        // Its own session, so a closing terminal does not reach it.
        assert_ne!(session, parent_and_session(std::process::id()).1);

        let mut missing = Command::new("/nonexistent/bocker-holder");
        missing.stdin(Stdio::piped()).stdout(Stdio::piped());
        assert!(spawn_detached(&mut missing).is_err());
    }

    #[test]
    fn the_stage_of_a_process_comes_from_its_state_and_flags() {
        let stage =
            |state, flags| stage_in(&format!("7 (a) S (b) {state} 1 7 7 0 -1 {flags} 90 0 0 0"));
        assert_eq!(stage("S", 0x40_0100), Stage::Running);
        // youki's process, before it runs the container's program.
        assert_eq!(stage("R", 0x40_0140), Stage::Starting);
        for (state, flags) in [("S", 0x40_0104), ("D", 0x44), ("Z", 0)] {
            assert_eq!(stage(state, flags), Stage::Exited, "{state} {flags:#x}");
        }
    }

    #[test]
    fn links_are_named_per_container_and_only_the_primary_network_routes() {
        let links = plan(
            ID,
            &[
                endpoint('a', [172, 30, 0, 2], [172, 30, 0, 1]),
                endpoint('b', [172, 31, 0, 9], [172, 31, 0, 1]),
            ],
        )
        .unwrap();
        assert_eq!(
            links,
            [
                Link {
                    bridge: "bk-aaaaaaaaaaaa".into(),
                    host: "vb01234567890".into(),
                    peer: "eth0".into(),
                    address: Ipv4Addr::new(172, 30, 0, 2),
                    prefix_len: 16,
                    gateway: Ipv4Addr::new(172, 30, 0, 1),
                    default_route: true,
                    names: Vec::new(),
                    internal: false,
                    network: String::new(),
                    gw_priority: 0,
                    mac: None,
                },
                Link {
                    bridge: "bk-bbbbbbbbbbbb".into(),
                    host: "vb01234567891".into(),
                    peer: "eth1".into(),
                    address: Ipv4Addr::new(172, 31, 0, 9),
                    prefix_len: 16,
                    gateway: Ipv4Addr::new(172, 31, 0, 1),
                    default_route: false,
                    names: Vec::new(),
                    internal: false,
                    network: String::new(),
                    gw_priority: 0,
                    mac: None,
                },
            ]
        );
        assert!(
            links
                .iter()
                .all(|link| link.bridge.len() <= 15 && link.host.len() <= 15)
        );
    }

    #[test]
    fn an_internal_network_carries_no_default_route() {
        let mut sealed = endpoint('a', [172, 30, 0, 2], [172, 30, 0, 1]);
        sealed.internal = true;
        let open = endpoint('b', [172, 31, 0, 9], [172, 31, 0, 1]);
        let routes = |endpoints: &[Attachment]| -> Vec<bool> {
            plan(ID, endpoints)
                .unwrap()
                .iter()
                .map(|link| link.default_route)
                .collect()
        };
        // As in Docker, the way out is the first network that has one.
        assert_eq!(routes(&[sealed.clone(), open]), [false, true]);
        assert_eq!(routes(std::slice::from_ref(&sealed)), [false]);
    }

    #[test]
    fn plans_refuse_unsafe_names_and_inconsistent_addresses() {
        let good = endpoint('a', [172, 30, 0, 2], [172, 30, 0, 1]);
        let error = |container: &str, endpoints: &[Attachment]| {
            plan(container, endpoints).unwrap_err().to_string()
        };
        assert!(error("../etc", std::slice::from_ref(&good)).contains("container ID"));
        assert!(error(ID, &[]).contains("at least one network"));
        assert!(error(ID, &[good.clone(), good.clone()]).contains("listed twice"));
        let mut bad = good.clone();
        bad.network_id = "eth0".into();
        assert!(error(ID, &[bad]).contains("network ID"));
        let outside = endpoint('a', [172, 31, 0, 2], [172, 30, 0, 1]);
        assert!(error(ID, &[outside]).contains("not a host"));
        let gateway = endpoint('a', [172, 30, 0, 1], [172, 30, 0, 1]);
        assert!(error(ID, &[gateway]).contains("not a host"));
    }
}

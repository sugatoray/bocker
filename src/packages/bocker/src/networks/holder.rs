//! The per-store network holder: a helper process that owns the shared user
//! namespace, a network namespace with one bridge per active network, and an
//! endpoint network namespace per attached container. See
//! `docs/design/networks-b2.md` for the design.
//!
//! Clients talk to it over `<store>/network/holder.sock` with one JSON line
//! per connection. It exits after a period with no attached containers.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::Ipv4Addr,
    os::{
        fd::AsRawFd,
        unix::{
            fs::DirBuilderExt,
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

use super::netlink::{self, Socket};
use crate::containers::users;

const DEFAULT_IDLE: Duration = Duration::from_secs(60);

/// One network a container joins, as the client sends it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Attachment {
    pub network_id: String,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    pub gateway: Ipv4Addr,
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
    },
    Detach {
        container: String,
    },
    Status,
}

/// One veth pair to create: `host` in the holder's namespace on `bridge`,
/// `peer` in the container's endpoint namespace.
#[derive(Debug, PartialEq)]
struct Link {
    bridge: String,
    host: String,
    peer: String,
    address: Ipv4Addr,
    prefix_len: u8,
    gateway: Ipv4Addr,
    default_route: bool,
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

/// Names and routes for a container's links. The first endpoint is the
/// primary network and carries the default route, as in Docker.
fn plan(container: &str, endpoints: &[Attachment]) -> Result<Vec<Link>> {
    ensure!(is_hex(container, 12), "invalid container ID {container:?}");
    ensure!(!endpoints.is_empty(), "attach needs at least one network");
    ensure!(endpoints.len() < 1000, "too many networks");
    let mut seen = BTreeSet::new();
    endpoints
        .iter()
        .enumerate()
        .map(|(index, endpoint)| {
            ensure!(
                is_hex(&endpoint.network_id, 12),
                "invalid network ID {:?}",
                endpoint.network_id
            );
            let bridge = bridge_name(&endpoint.network_id);
            ensure!(
                seen.insert(bridge.clone()),
                "network {} is listed twice",
                endpoint.network_id
            );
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
                bridge,
                host: format!("vb{}{index}", &container[..10]),
                peer: format!("eth{index}"),
                address: endpoint.address,
                prefix_len: endpoint.prefix_len,
                gateway: endpoint.gateway,
                default_route: index == 0,
            })
        })
        .collect()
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
    links: Vec<String>,
    bridges: Vec<String>,
}

struct Holder {
    pid: u32,
    netlink: Socket,
    members: BTreeMap<String, Member>,
    /// Bridges and how many links use each.
    bridges: BTreeMap<String, usize>,
}

impl Holder {
    fn handle(&mut self, request: Result<Request>) -> Value {
        let result = request.and_then(|request| match request {
            Request::Attach {
                container,
                endpoints,
                pid,
            } => self.attach(&container, &endpoints, pid),
            Request::Detach { container } => self.detach(&container),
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
    ) -> Result<Value> {
        if self.members.contains_key(container) {
            return Ok(self.paths(container));
        }
        let links = plan(container, endpoints)?;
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
            bridges: Vec::new(),
        };
        if let Err(error) = self.wire(&mut member, &links) {
            self.unwire(&member);
            return Err(error);
        }
        self.members.insert(container.to_string(), member);
        Ok(self.paths(container))
    }

    fn wire(&mut self, member: &mut Member, links: &[Link]) -> Result<()> {
        // A reused namespace may still hold links from a holder that died.
        in_namespace(&member.namespace, |socket| {
            for link in links {
                netlink::ignore_missing(socket.send(&netlink::delete_link(&link.peer)))?;
            }
            Ok(())
        })?;
        for link in links {
            self.retain_bridge(link)?;
            member.bridges.push(link.bridge.clone());
            let request = netlink::new_veth(&link.host, &link.peer, member.namespace.as_raw_fd());
            self.netlink
                .run(&request, &format!("create link {}", link.host))?;
            member.links.push(link.host.clone());
            let master = netlink::index(&link.bridge)?;
            self.netlink.run(
                &netlink::link_up(&link.host, Some(master)),
                &format!("connect {} to {}", link.host, link.bridge),
            )?;
        }
        in_namespace(&member.namespace, |socket| {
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

    fn retain_bridge(&mut self, link: &Link) -> Result<()> {
        if let Some(users) = self.bridges.get_mut(&link.bridge) {
            *users += 1;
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
        self.bridges.insert(link.bridge.clone(), 1);
        Ok(())
    }

    fn release_bridge(&mut self, bridge: &str) {
        let Some(users) = self.bridges.get_mut(bridge) else {
            return;
        };
        *users -= 1;
        if *users == 0 {
            self.bridges.remove(bridge);
            if let Err(error) =
                netlink::ignore_missing(self.netlink.send(&netlink::delete_link(bridge)))
            {
                eprintln!("bocker network holder: remove {bridge}: {error:#}");
            }
        }
    }

    /// Removes a member's links; deleting the holder end removes the pair.
    fn unwire(&mut self, member: &Member) {
        for link in &member.links {
            if let Err(error) =
                netlink::ignore_missing(self.netlink.send(&netlink::delete_link(link)))
            {
                eprintln!("bocker network holder: remove {link}: {error:#}");
            }
        }
        for bridge in &member.bridges {
            self.release_bridge(bridge);
        }
    }

    fn detach(&mut self, container: &str) -> Result<Value> {
        let member = self
            .members
            .remove(container)
            .with_context(|| format!("container {container} is not attached"))?;
        self.unwire(&member);
        Ok(json!({"ok": true}))
    }

    fn status(&self) -> Value {
        let containers: serde_json::Map<String, Value> = self
            .members
            .iter()
            .map(|(id, member)| {
                let mut entry = self.paths(id);
                entry["links"] = json!(member.links);
                entry.as_object_mut().unwrap().remove("ok");
                (id.clone(), entry)
            })
            .collect();
        json!({
            "ok": true,
            "pid": self.pid,
            "containers": containers,
            "bridges": self.bridges.keys().collect::<Vec<_>>(),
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
    os_ok(
        unsafe { libc::unshare(libc::CLONE_NEWNET) },
        "create the holder's network namespace",
    )?;
    let socket_path = directory.join("holder.sock");
    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path)
        .with_context(|| format!("listen on {}", socket_path.display()))?;
    let mut holder = Holder {
        pid: std::process::id(),
        netlink: Socket::open()?,
        members: BTreeMap::new(),
        bridges: BTreeMap::new(),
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
        let mut poll = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut poll, 1, timeout) } <= 0 {
            continue;
        }
        let Ok((stream, _)) = listener.accept() else {
            continue;
        };
        if let Err(error) = holder.serve_connection(stream) {
            eprintln!("bocker network holder: {error:#}");
        }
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
    let socket = directory.join("holder.sock");
    let line = format!("{body}\n");
    let join = (body["op"] == "attach")
        .then(|| body["pid"].as_i64())
        .flatten()
        .map(|pid| PathBuf::from(format!("/proc/{pid}/ns/user")));
    let mut last = None;
    // A second try covers a holder that left between connect and reply.
    for _ in 0..2 {
        let stream = match UnixStream::connect(&socket) {
            Ok(stream) => stream,
            Err(_) => {
                start(root, &directory, join.as_deref())?;
                UnixStream::connect(&socket).context("connect to the network holder")?
            }
        };
        match exchange(stream, &line) {
            Ok(reply) => return Ok(reply),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap())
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

/// Maps the holder's new user namespace: root is the invoking user, and
/// subordinate ranges follow when `newuidmap`/`newgidmap` can install them.
fn map_user(pid: u32) -> Result<()> {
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
                },
                Link {
                    bridge: "bk-bbbbbbbbbbbb".into(),
                    host: "vb01234567891".into(),
                    peer: "eth1".into(),
                    address: Ipv4Addr::new(172, 31, 0, 9),
                    prefix_len: 16,
                    gateway: Ipv4Addr::new(172, 31, 0, 1),
                    default_route: false,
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

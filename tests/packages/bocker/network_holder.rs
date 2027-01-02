//! Slice B2a: the per-store network holder.
//!
//! These tests drive the holder through the hidden `internal-network-request`
//! command and enter its endpoint namespaces with `nsenter`. They need
//! unprivileged user and network namespaces, `nsenter` and `python3`.

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const NET1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const NET2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const NET3: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const D: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

fn request(home: &Path, body: Value) -> Value {
    request_with(home, body, &[])
}

fn request_with(home: &Path, body: Value, env: &[(&str, &str)]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .envs(env.iter().copied())
        .args(["internal-network-request", &body.to_string()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn endpoint(network: &str, address: &str) -> Value {
    let gateway = format!("{}.1", address.rsplit_once('.').unwrap().0);
    json!({"network_id": network, "address": address, "prefix_len": 16, "gateway": gateway})
}

fn attach(home: &Path, container: &str, endpoints: Vec<Value>) -> Value {
    let reply = request(
        home,
        json!({"op": "attach", "container": container, "endpoints": endpoints}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    reply
}

fn enter(reply: &Value) -> Command {
    let mut command = Command::new("nsenter");
    // The holder denies setgroups when it maps only the invoking user.
    command
        .arg("--preserve-credentials")
        .arg(format!("--user={}", reply["userns_path"].as_str().unwrap()))
        .arg(format!("--net={}", reply["netns_path"].as_str().unwrap()));
    command
}

const SERVER: &str = "import socket,sys
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind((sys.argv[1], 8080)); s.listen(5); print('ready', flush=True)
while True:
    c,_=s.accept(); c.sendall(b'pong'); c.close()";

const CLIENT: &str = "import socket,sys
try:
    c=socket.create_connection((sys.argv[1], 8080), timeout=float(sys.argv[2]))
    print(c.recv(4).decode())
except OSError as e:
    print('failed', e)";

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(reply: &Value, address: &str) -> Server {
    let mut child = enter(reply)
        .args(["python3", "-c", SERVER, address])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "ready");
    Server(child)
}

fn connect(reply: &Value, address: &str, timeout: &str) -> String {
    let output = enter(reply)
        .args(["python3", "-c", CLIENT, address, timeout])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn alive(pid: i64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && !std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit_once(')')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
        })
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    done()
}

/// Stops the store's holder even when a test fails part way.
struct Cleanup(std::path::PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.0.join("network/holder.sock").exists() {
            shutdown(&self.0);
        }
    }
}

fn shutdown(home: &Path) {
    let status = request(home, json!({"op": "status"}));
    let pid = status["pid"].as_i64().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    wait_until(Duration::from_secs(5), || !alive(pid));
}

#[test]
fn members_of_one_network_connect_and_other_networks_are_isolated() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    let b = attach(home, B, vec![endpoint(NET1, "172.30.0.3")]);
    let c = attach(home, C, vec![endpoint(NET2, "172.31.0.2")]);
    assert_eq!(a["userns_path"], b["userns_path"]);
    assert_ne!(a["netns_path"], b["netns_path"]);

    let _server = serve(&a, "172.30.0.2");
    assert_eq!(connect(&b, "172.30.0.2", "3"), "pong");
    assert!(connect(&c, "172.30.0.2", "1").starts_with("failed"));

    let status = request(home, json!({"op": "status"}));
    assert_eq!(
        status["bridges"],
        json!(["bk-111111111111", "bk-222222222222"])
    );
    assert_eq!(status["containers"][A]["links"], json!(["vbaaaaaaaaaa0"]));

    // A container on both networks reaches members of each.
    let both = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    let d = attach(
        home,
        both,
        vec![endpoint(NET2, "172.31.0.3"), endpoint(NET1, "172.30.0.4")],
    );
    assert_eq!(connect(&d, "172.30.0.2", "3"), "pong");

    // Detaching the last member of a network removes its bridge.
    for container in [C, both] {
        let reply = request(home, json!({"op": "detach", "container": container}));
        assert_eq!(reply["ok"], true, "{reply}");
    }
    let status = request(home, json!({"op": "status"}));
    assert_eq!(status["bridges"], json!(["bk-111111111111"]));
    assert!(status["containers"].get(C).is_none());
}

#[test]
fn invalid_requests_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let reply = request(
        home,
        json!({"op": "attach", "container": "../x", "endpoints": [endpoint(NET1, "172.30.0.2")]}),
    );
    assert_eq!(reply["ok"], false);
    assert!(
        reply["error"].as_str().unwrap().contains("container ID"),
        "{reply}"
    );
    let reply = request(home, json!({"op": "detach", "container": A}));
    assert_eq!(reply["ok"], false);
    assert!(
        reply["error"].as_str().unwrap().contains("not attached"),
        "{reply}"
    );
}

#[test]
fn the_holder_exits_when_idle_and_a_new_one_starts_on_demand() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let idle = [("BOCKER_NETWORK_HOLDER_IDLE_MS", "300")];
    let reply = request_with(
        home,
        json!({"op": "attach", "container": A, "endpoints": [endpoint(NET1, "172.30.0.2")]}),
        &idle,
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let first = request(home, json!({"op": "status"}))["pid"]
        .as_i64()
        .unwrap();
    // An attached member keeps the holder alive past the idle time.
    thread::sleep(Duration::from_millis(600));
    assert!(alive(first));
    request(home, json!({"op": "detach", "container": A}));
    assert!(wait_until(Duration::from_secs(5), || !alive(first)));
    assert!(!home.join("network/holder.sock").exists());

    let second = request(home, json!({"op": "status"}))["pid"]
        .as_i64()
        .unwrap();
    assert_ne!(first, second);
}

#[test]
fn a_new_holder_reattaches_a_running_member_after_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    // The server stands in for a running workload: it keeps A's namespaces.
    let server = serve(&a, "172.30.0.2");
    shutdown(home);

    let pid = server.0.id();
    let again = request(
        home,
        json!({"op": "attach", "container": A, "pid": pid, "endpoints": [endpoint(NET1, "172.30.0.2")]}),
    );
    assert_eq!(again["ok"], true, "{again}");
    let b = attach(home, B, vec![endpoint(NET1, "172.30.0.3")]);
    assert_eq!(connect(&b, "172.30.0.2", "3"), "pong");
}

/// The interface carrying the default route inside a member's namespace.
fn default_route(reply: &Value) -> Option<String> {
    let output = enter(reply)
        .args(["cat", "/proc/net/route"])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|fields| fields.get(1) == Some(&"00000000"))
        .map(|fields| fields[0].to_string())
}

fn links(home: &Path, container: &str) -> Value {
    request(home, json!({"op": "status"}))["containers"][container]["links"].clone()
}

fn refused(home: &Path, body: Value, expected: &str) {
    let reply = request(home, body);
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(
        reply["error"].as_str().unwrap().contains(expected),
        "{reply}"
    );
}

#[test]
fn a_started_member_is_detached_when_its_workload_exits() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    attach(home, B, vec![endpoint(NET1, "172.30.0.3")]);
    let workload = serve(&a, "172.30.0.2");

    // Only a process inside the member's namespace can stand for it.
    refused(
        home,
        json!({"op": "started", "container": A, "pid": std::process::id()}),
        "not in the network namespace",
    );
    refused(
        home,
        json!({"op": "started", "container": C, "pid": workload.0.id()}),
        "not attached",
    );
    let reply = request(
        home,
        json!({"op": "started", "container": A, "pid": workload.0.id()}),
    );
    assert_eq!(reply["ok"], true, "{reply}");

    drop(workload);
    assert!(wait_until(Duration::from_secs(5), || links(home, A).is_null()));
    // The other member stays attached.
    assert_eq!(links(home, B), json!(["vbbbbbbbbbbb0"]));

    // So does one that has exited but that its parent hasn't reaped yet.
    attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    let mut zombie = enter(&a).arg("true").spawn().unwrap();
    let stat = format!("/proc/{}/stat", zombie.id());
    assert!(wait_until(Duration::from_secs(5), || {
        std::fs::read_to_string(&stat).unwrap().contains(") Z ")
    }));
    let reply = request(
        home,
        json!({"op": "started", "container": A, "pid": zombie.id()}),
    );
    zombie.wait().unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(links(home, A).is_null());

    // A workload that is already gone detaches its member at once.
    let mut finished = Command::new("true").spawn().unwrap();
    let gone = finished.id();
    finished.wait().unwrap();
    let reply = request(home, json!({"op": "started", "container": B, "pid": gone}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(links(home, B).is_null());
}

/// The first child of process `pid`, once it has one.
fn child_of(pid: u32) -> i32 {
    let children = format!("/proc/{pid}/task/{pid}/children");
    let mut child = None;
    wait_until(Duration::from_secs(5), || {
        child = std::fs::read_to_string(&children)
            .ok()
            .and_then(|pids| pids.split_whitespace().next()?.parse().ok());
        child.is_some()
    });
    child.unwrap_or_else(|| panic!("process {pid} has no child"))
}

/// A workload can take long to exit, for example on an emulated CPU. It has
/// no namespaces then, and doesn't show as exited yet.
#[test]
fn a_member_is_detached_when_its_workload_is_slow_to_exit() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    let outer = Server(
        enter(&a)
            .args(["unshare", "--pid", "--fork", "sleep", "60"])
            .spawn()
            .unwrap(),
    );
    let workload = child_of(outer.0.id());
    // The first process of a PID namespace exits only after every other one
    // there is reaped, and a stopped parent outside doesn't reap its child.
    let parent = Server(
        enter(&a)
            .args(["nsenter", "--preserve-credentials"])
            .arg(format!("--pid=/proc/{workload}/ns/pid"))
            .args(["sleep", "60"])
            .spawn()
            .unwrap(),
    );
    child_of(parent.0.id());
    let signal = |pid: i32, signal| assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    signal(parent.0.id() as i32, libc::SIGSTOP);
    // Until it has stopped, it can still reap its child.
    let stat = format!("/proc/{}/stat", parent.0.id());
    assert!(wait_until(Duration::from_secs(5), || {
        std::fs::read_to_string(&stat).is_ok_and(|stat| stat.contains(") T "))
    }));
    signal(workload, libc::SIGKILL);
    let namespace = format!("/proc/{workload}/ns/net");
    assert!(wait_until(Duration::from_secs(5), || {
        std::fs::metadata(&namespace).is_err()
    }));
    assert!(alive(workload.into()), "the workload is still exiting");

    let reply = request(
        home,
        json!({"op": "started", "container": A, "pid": workload}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(links(home, A).is_null());
}

/// Joins a member's namespaces and forks, as youki does. The child stays hidden
/// from the holder until it runs its program, here after a second.
const SLOW_START: &str = "import ctypes,os,sys,time
libc=ctypes.CDLL(None, use_errno=True)
files=[os.open(path, os.O_RDONLY) for path in sys.argv[1:]]
for file in files:
    if libc.setns(file, 0): raise OSError(ctypes.get_errno(), 'setns')
PR_SET_DUMPABLE=4
libc.prctl(PR_SET_DUMPABLE, 0, 0, 0, 0)
child=os.fork()
if child == 0:
    time.sleep(1)
    os.execvp('sleep', ['sleep', '60'])
print(child, flush=True)
os.waitpid(child, 0)";

#[test]
fn a_workload_that_is_slow_to_start_is_accepted() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    let mut parent = Server(
        Command::new("python3")
            .args(["-c", SLOW_START])
            .arg(a["userns_path"].as_str().unwrap())
            .arg(a["netns_path"].as_str().unwrap())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(parent.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let workload: i32 = line.trim().parse().unwrap();

    let reply = request(
        home,
        json!({"op": "started", "container": A, "pid": workload}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(links(home, A), json!(["vbaaaaaaaaaa0"]));

    // The holder watches the workload from then on.
    assert_eq!(unsafe { libc::kill(workload, libc::SIGKILL) }, 0);
    assert!(wait_until(Duration::from_secs(5), || links(home, A).is_null()));
}

#[test]
fn running_members_are_connected_and_disconnected_in_place() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let a = attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    let b = attach(home, B, vec![endpoint(NET2, "172.31.0.2")]);
    let _server = serve(&b, "172.31.0.2");
    assert!(connect(&a, "172.31.0.2", "1").starts_with("failed"));
    assert_eq!(default_route(&a).as_deref(), Some("eth0"));

    let reply = request(
        home,
        json!({"op": "connect", "container": A, "endpoint": endpoint(NET2, "172.31.0.3")}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(links(home, A), json!(["vbaaaaaaaaaa0", "vbaaaaaaaaaa1"]));
    assert_eq!(connect(&a, "172.31.0.2", "3"), "pong");
    refused(
        home,
        json!({"op": "connect", "container": A, "endpoint": endpoint(NET2, "172.31.0.4")}),
        "already connected",
    );
    refused(
        home,
        json!({"op": "connect", "container": C, "endpoint": endpoint(NET2, "172.31.0.4")}),
        "not attached",
    );

    // Leaving the primary network moves the default route to what remains.
    let reply = request(
        home,
        json!({"op": "disconnect", "container": A, "network_id": NET1}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(links(home, A), json!(["vbaaaaaaaaaa1"]));
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));
    assert_eq!(connect(&a, "172.31.0.2", "3"), "pong");
    let status = request(home, json!({"op": "status"}));
    assert_eq!(status["bridges"], json!(["bk-222222222222"]));
    refused(
        home,
        json!({"op": "disconnect", "container": A, "network_id": NET1}),
        "not connected",
    );

    // A freed interface name is reused by the next network.
    let reply = request(
        home,
        json!({"op": "connect", "container": A, "endpoint": endpoint(NET1, "172.30.0.2")}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(links(home, A), json!(["vbaaaaaaaaaa0", "vbaaaaaaaaaa1"]));
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));
}

/// An endpoint of the network `name`, as Bocker describes it to the holder.
fn ranked(network: &str, name: &str, address: &str, priority: i64) -> Value {
    let mut endpoint = endpoint(network, address);
    endpoint["network"] = json!(name);
    endpoint["gw_priority"] = json!(priority);
    endpoint
}

#[test]
fn the_default_route_follows_the_gateway_priority() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let connect = |endpoint: Value| {
        let reply = request(
            home,
            json!({"op": "connect", "container": A, "endpoint": endpoint}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
    };
    let disconnect = |network: &str| {
        let reply = request(
            home,
            json!({"op": "disconnect", "container": A, "network_id": network}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
    };
    let [alpha, beta, closed] = ["a", "b", "c"].map(|digit| digit.repeat(64));

    let a = attach(home, A, vec![ranked(NET1, "middle", "172.30.0.2", 0)]);
    assert_eq!(default_route(&a).as_deref(), Some("eth0"));
    // A higher priority wins, and a lower one doesn't.
    connect(ranked(NET2, "zulu", "172.31.0.2", 5));
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));
    connect(ranked(&beta, "beta", "172.29.0.2", -1));
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));
    // An internal network never carries the route.
    let mut internal = ranked(&closed, "closed", "172.27.0.2", 10);
    internal["internal"] = json!(true);
    connect(internal);
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));
    // Without it, the highest of the others takes over.
    disconnect(NET2);
    assert_eq!(default_route(&a).as_deref(), Some("eth0"));
    // Of two equal ones, the first by name wins.
    connect(ranked(&alpha, "alpha", "172.28.0.2", 0));
    assert_eq!(default_route(&a).as_deref(), Some("eth1"));

    // The same rule holds for a container that starts with all of them.
    let b = attach(
        home,
        B,
        vec![
            ranked(NET1, "middle", "172.30.0.3", 0),
            ranked(&alpha, "alpha", "172.28.0.3", 0),
            ranked(NET2, "zulu", "172.31.0.3", 5),
        ],
    );
    assert_eq!(default_route(&b).as_deref(), Some("eth2"));
}

#[test]
fn a_store_with_a_long_path_still_reaches_its_holder() {
    // A Unix socket path is limited to 108 bytes.
    let root = tempfile::tempdir().unwrap();
    let home = &root
        .path()
        .join("a".repeat(60))
        .join("b".repeat(60))
        .join("store");
    std::fs::create_dir_all(home.parent().unwrap()).unwrap();
    let _cleanup = Cleanup(home.clone());
    assert!(home.join("network/holder.sock").as_os_str().len() > 108);
    attach(home, A, vec![endpoint(NET1, "172.30.0.2")]);
    assert_eq!(links(home, A), json!(["vbaaaaaaaaaa0"]));
}

/// Asks the resolver at 127.0.0.11 inside a member's namespace, printing the
/// response code, then each A address or PTR name.
pub const QUERY: &str = r#"import socket,struct,sys
name,qtype,proto=sys.argv[1],int(sys.argv[2]),sys.argv[3]
q=struct.pack('>HHHHHH',0x1234,0x0100,1,0,0,0)+b''.join(bytes([len(p)])+p.encode() for p in name.split('.') if p)+b'\0'+struct.pack('>HH',qtype,1)
if proto=='udp':
    s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout(3); s.sendto(q,('127.0.0.11',53)); r=s.recv(4096)
else:
    s=socket.create_connection(('127.0.0.11',53),timeout=3); s.sendall(struct.pack('>H',len(q))+q)
    n=struct.unpack('>H',s.recv(2))[0]; r=b''
    while len(r)<n: r+=s.recv(n-len(r))
assert r[:2]==q[:2], 'wrong ID'
flags,an=struct.unpack('>H',r[2:4])[0],struct.unpack('>H',r[6:8])[0]
def skip(i):
    while r[i] and r[i]<0xc0: i+=r[i]+1
    return i+(2 if r[i] else 1)
def read(i):
    labels=[]
    while r[i]:
        if r[i]>=0xc0: return '.'.join(labels+[read(((r[i]&0x3f)<<8)|r[i+1])])
        labels.append(r[i+1:i+1+r[i]].decode()); i+=r[i]+1
    return '.'.join(labels)
i=skip(12)+4
out=['rcode=%d'%(flags&15)]
for _ in range(an):
    i=skip(i); t,c,ttl,l=struct.unpack('>HHIH',r[i:i+10]); i+=10
    out.append(socket.inet_ntoa(r[i:i+l]) if t==1 else read(i)); i+=l
print(' '.join(out))"#;

fn lookup(reply: &Value, name: &str, kind: u16, protocol: &str) -> String {
    let output = enter(reply)
        .args(["python3", "-c", QUERY, name, &kind.to_string(), protocol])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
        + &String::from_utf8_lossy(&output.stderr)
}

fn named(network: &str, address: &str, names: &[&str]) -> Value {
    let mut endpoint = endpoint(network, address);
    endpoint["names"] = json!(names);
    endpoint
}

/// Stands in for the host's resolver: answers every A query with 1.2.3.4.
struct Upstream(String);

impl Upstream {
    fn start() -> Self {
        Self::answering([1, 2, 3, 4])
    }

    /// A resolver that answers every A query with `address`.
    fn answering(answer: [u8; 4]) -> Self {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap().to_string();
        thread::spawn(move || {
            let mut buffer = [0u8; 512];
            while let Ok((size, from)) = socket.recv_from(&mut buffer) {
                let mut reply = buffer[..size].to_vec();
                reply[2..4].copy_from_slice(&0x8180u16.to_be_bytes());
                reply[6..8].copy_from_slice(&1u16.to_be_bytes());
                reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
                reply.extend_from_slice(&answer);
                let _ = socket.send_to(&reply, from);
            }
        });
        Self(address)
    }
}

#[test]
fn members_resolve_names_on_shared_networks_and_other_names_are_forwarded() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let upstream = Upstream::start();
    let reply = request_with(
        home,
        json!({"op": "attach", "container": A,
            "endpoints": [named(NET1, "172.30.0.2", &["alpha", "web", "aaaaaaaaaaaa"])]}),
        &[("BOCKER_DNS_UPSTREAM", &upstream.0)],
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let b = attach(home, B, vec![named(NET1, "172.30.0.3", &["beta"])]);
    attach(home, C, vec![named(NET2, "172.31.0.2", &["gamma"])]);

    assert_eq!(lookup(&b, "alpha", 1, "udp"), "rcode=0 172.30.0.2");
    assert_eq!(lookup(&b, "WEB.", 1, "udp"), "rcode=0 172.30.0.2");
    assert_eq!(lookup(&b, "aaaaaaaaaaaa", 1, "udp"), "rcode=0 172.30.0.2");
    assert_eq!(lookup(&b, "alpha", 1, "tcp"), "rcode=0 172.30.0.2");
    assert_eq!(lookup(&b, "beta", 1, "udp"), "rcode=0 172.30.0.3");
    // A known name has no IPv6 address.
    assert_eq!(lookup(&b, "alpha", 28, "udp"), "rcode=0");
    assert_eq!(
        lookup(&b, "2.0.30.172.in-addr.arpa", 12, "udp"),
        "rcode=0 alpha"
    );

    // Names of other networks' members, and everything else, go upstream.
    assert_eq!(lookup(&b, "gamma", 1, "udp"), "rcode=0 1.2.3.4");
    assert_eq!(lookup(&b, "example.com", 1, "tcp"), "rcode=0 1.2.3.4");

    let reply = request(
        home,
        json!({"op": "connect", "container": C,
            "endpoint": named(NET1, "172.30.0.9", &["gamma"])}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(lookup(&b, "gamma", 1, "udp"), "rcode=0 172.30.0.9");

    request(home, json!({"op": "detach", "container": A}));
    assert_eq!(lookup(&b, "alpha", 1, "udp"), "rcode=0 1.2.3.4");

    // Slice B3: with only internal networks, nothing leaves, names included.
    let mut sealed = named(NET3, "172.32.0.2", &["delta"]);
    sealed["internal"] = json!(true);
    let d = attach(home, D, vec![sealed.clone()]);
    assert_eq!(lookup(&d, "delta", 1, "udp"), "rcode=0 172.32.0.2");
    assert_eq!(lookup(&d, "example.com", 1, "udp"), "rcode=2");
    assert_eq!(lookup(&d, "example.com", 1, "tcp"), "rcode=2");
    // A network with a way out lets its names out too.
    sealed["address"] = json!("172.32.0.3");
    let reply = request(
        home,
        json!({"op": "connect", "container": B, "endpoint": sealed}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(lookup(&b, "example.com", 1, "udp"), "rcode=0 1.2.3.4");
}

#[test]
fn a_member_with_its_own_dns_servers_forwards_to_them() {
    let root = tempfile::tempdir().unwrap();
    let home = &root.path().join("store");
    let _cleanup = Cleanup(home.clone());
    let host = Upstream::start();
    let own = Upstream::answering([5, 6, 7, 8]);
    let reply = request_with(
        home,
        json!({"op": "attach", "container": A,
            "endpoints": [named(NET1, "172.30.0.2", &["alpha"])], "dns": [own.0]}),
        &[("BOCKER_DNS_UPSTREAM", &host.0)],
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let b = attach(home, B, vec![named(NET1, "172.30.0.3", &["beta"])]);

    assert_eq!(lookup(&reply, "example.com", 1, "udp"), "rcode=0 5.6.7.8");
    assert_eq!(lookup(&reply, "example.com", 1, "tcp"), "rcode=0 5.6.7.8");
    // Names on its networks are still answered locally.
    assert_eq!(lookup(&reply, "beta", 1, "udp"), "rcode=0 172.30.0.3");
    // Other members keep the host's resolvers.
    assert_eq!(lookup(&b, "example.com", 1, "udp"), "rcode=0 1.2.3.4");
    // A server given without a port gets port 53; invalid entries are refused.
    refused(
        home,
        json!({"op": "attach", "container": C,
            "endpoints": [named(NET1, "172.30.0.4", &[])], "dns": ["resolver"]}),
        "invalid DNS server",
    );
}

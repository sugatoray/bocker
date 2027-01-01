//! Slice B2b and later: containers on user-defined networks join the network
//! holder's namespaces.
//!
//! The fake runtime does what youki is expected to do with a spec whose
//! user and network namespaces are given by path: it joins them before it
//! starts the process, and runs it on the host filesystem. That lets these
//! tests check real connectivity between containers on a host where youki
//! itself cannot run. They need unprivileged user and network namespaces
//! and `python3` 3.12 or later (for `os.setns`); the outbound tests also
//! need `nft`.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const RUNTIME: &str = r#"#!/usr/bin/python3
import json, os, shutil, signal, subprocess, sys

args = sys.argv[1:]
assert args[0] == "--root"
root, command, rest = args[1], args[2], args[3:]


def directory(name):
    return os.path.join(root, name)


def pid_of(name):
    try:
        return int(open(os.path.join(directory(name), "pid")).read())
    except (OSError, ValueError):
        return None


def alive(pid):
    try:
        stat = open(f"/proc/{pid}/stat").read()
    except OSError:
        return False
    return stat.rsplit(")", 1)[1].split()[0] != "Z"


if command == "run":
    bundle = rest[rest.index("--bundle") + 1]
    pid_file = rest[rest.index("--pid-file") + 1]
    name = rest[-1]
    spec = json.load(open(os.path.join(bundle, "config.json")))
    linux = spec["linux"]
    paths = {ns["type"]: ns.get("path") for ns in linux["namespaces"]}
    argv = spec["process"]["args"]
    env = dict(entry.split("=", 1) for entry in spec["process"].get("env", []))
    env["PATH"] = "/usr/bin:/bin"
    mapped = "uidMappings" in linux or "gidMappings" in linux
    join = None
    if paths.get("network"):
        if not paths.get("user") or mapped:
            sys.exit("fake runtime: a joined network namespace needs the owning user namespace and no mappings")

        def join():
            # Before exec, as youki does, so the reported PID is already a member.
            for kind, flag in (("user", os.CLONE_NEWUSER), ("network", os.CLONE_NEWNET)):
                with open(paths[kind]) as namespace:
                    os.setns(namespace.fileno(), flag)
    sandbox = None
    if "network" in paths and not paths["network"]:
        # A new network namespace, whose loopback interface starts down. This
        # process holds it until the workload is in it.
        sandbox = subprocess.Popen(
            ["/usr/bin/unshare", "--user", "--map-root-user", "--net", "/bin/sh", "-c", "echo ready; exec /bin/sleep 60"],
            stdout=subprocess.PIPE,
        )
        assert sandbox.stdout.readline() == b"ready\n"
        fresh = {kind: f"/proc/{sandbox.pid}/ns/{file}" for kind, file in (("user", "user"), ("network", "net"))}

        def join():
            for kind, flag in (("user", os.CLONE_NEWUSER), ("network", os.CLONE_NEWNET)):
                with open(fresh[kind]) as namespace:
                    os.setns(namespace.fileno(), flag)
    os.makedirs(directory(name), exist_ok=True)
    with open(os.path.join(root, "..", "trace"), "a") as trace:
        trace.write(json.dumps({"run": name, "network": paths.get("network"), "mapped": mapped}) + "\n")
    for hook in spec.get("hooks", {}).get("createContainer", []):
        # youki runs these inside the container's namespaces.
        done = subprocess.run(hook["args"], executable=hook["path"], input=b"{}", preexec_fn=join)
        if done.returncode:
            sys.exit(f"fake runtime: hook failed with status {done.returncode}")
    child = subprocess.Popen(argv, env=env, preexec_fn=join)
    if sandbox:
        sandbox.kill()
    open(os.path.join(directory(name), "pid"), "w").write(str(child.pid))
    open(pid_file, "w").write(str(child.pid))
    code = child.wait()
    sys.exit(code if code >= 0 else 128 - code)
elif command == "state":
    pid = pid_of(rest[0])
    status = "running" if pid and alive(pid) else "stopped"
    print(json.dumps({"status": status, "pid": pid or 0}))
elif command == "kill":
    pid = pid_of(rest[0])
    name = rest[1].upper().removeprefix("SIG")
    number = int(name) if name.isdigit() else getattr(signal, "SIG" + name)
    if pid and alive(pid):
        os.kill(pid, number)
elif command == "delete":
    shutil.rmtree(directory(rest[0]), ignore_errors=True)
else:
    sys.exit(99)
"#;

const SERVER: &str = "import socket
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(('0.0.0.0', 8080)); s.listen(5); print('ready', flush=True)
while True:
    c,_=s.accept(); c.sendall(b'pong'); c.close()";

const CLIENT: &str = "import socket,sys
try:
    c=socket.create_connection((sys.argv[1], 8080), timeout=float(sys.argv[2]))
    print(c.recv(4).decode())
except OSError as e:
    print('failed', e)";

/// Tries to reach the address until it answers, printing each outcome.
const PROBE: &str = "import socket,sys,time
while True:
    try:
        c=socket.create_connection((sys.argv[1], 8080), timeout=0.5)
        print(c.recv(4).decode(), flush=True)
    except OSError as e:
        print('failed', e, flush=True)
    time.sleep(0.1)";

/// Asks the resolver at 127.0.0.11, printing the response code and answers.
const QUERY: &str = r#"import socket,struct,sys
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

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        // A hard link keeps the binary beside its fake runtime (see lifecycle.rs).
        let source = Path::new(env!("CARGO_BIN_EXE_bocker"));
        let root = tempfile::tempdir_in(source.parent().unwrap()).unwrap();
        fs::hard_link(source, root.path().join("bocker")).unwrap();
        let runtime = root.path().join("youki");
        fs::write(&runtime, RUNTIME).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let context = root.path().join("context");
        fs::create_dir(&context).unwrap();
        fs::write(
            context.join("Dockerfile"),
            "FROM scratch\nCOPY payload /payload\nCMD [\"/payload\"]\n",
        )
        .unwrap();
        fs::write(context.join("payload"), b"fixture").unwrap();
        let fixture = Self { root };
        fixture.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
        fixture
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("store")
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// A Bocker command; a holder it starts closes idle UDP flows after two
    /// seconds.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.root.path().join("bocker"));
        command
            .args(args)
            .env("BOCKER_HOME", self.home())
            .env("PATH", "/no-external-container-engine")
            .env("BOCKER_UDP_FLOW_IDLE_MS", "2000");
        command
    }

    fn ok(&self, args: &[&str]) -> String {
        let result = self.run(args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    fn holder(&self, body: Value) -> Value {
        serde_json::from_str(&self.ok(&["internal-network-request", &body.to_string()])).unwrap()
    }

    fn attached(&self) -> Vec<String> {
        if !self.home().join("network/holder.sock").exists() {
            return Vec::new();
        }
        let status = self.holder(json!({"op": "status"}));
        status["containers"]
            .as_object()
            .map(|containers| containers.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn id(&self, name: &str) -> String {
        let inspected: Value = serde_json::from_str(&self.ok(&["inspect", name])).unwrap();
        inspected[0]["Id"].as_str().unwrap().to_owned()
    }

    /// Starts a detached server on `network` and waits until it listens.
    fn server(&self, name: &str, network: &str) {
        self.ok(&[
            "run",
            "-d",
            "--name",
            name,
            "--network",
            network,
            "fixture",
            "/usr/bin/python3",
            "-c",
            SERVER,
        ]);
        assert!(
            wait_until(Duration::from_secs(10), || self
                .ok(&["logs", name])
                .contains("ready")),
            "{name} did not start: {}",
            self.ok(&["logs", name])
        );
    }

    fn client(&self, network: &str, address: &str, timeout: &str) -> String {
        self.ok(&[
            "run",
            "--rm",
            "--network",
            network,
            "fixture",
            "/usr/bin/python3",
            "-c",
            CLIENT,
            address,
            timeout,
        ])
        .trim()
        .to_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Stop workloads, then the holder, even when a test fails part way.
        let runtime = self.home().join("runtime");
        for entry in fs::read_dir(&runtime).into_iter().flatten().flatten() {
            if let Ok(pid) = fs::read_to_string(entry.path().join("pid")) {
                unsafe { libc::kill(pid.trim().parse().unwrap_or(0), libc::SIGKILL) };
            }
        }
        if self.home().join("network/holder.sock").exists() {
            let result = self.run(&["internal-network-request", r#"{"op":"status"}"#]);
            if let Ok(status) = serde_json::from_slice::<Value>(&result.stdout)
                && let Some(pid) = status["pid"].as_i64()
            {
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        }
    }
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

fn networks(f: &Fixture) {
    f.ok(&["network", "create", "--subnet", "10.50.0.0/24", "app"]);
    f.ok(&["network", "create", "--subnet", "10.51.0.0/24", "other"]);
}

#[test]
fn members_of_a_network_reach_each_other_and_other_networks_do_not() {
    let f = Fixture::new();
    networks(&f);
    f.server("server", "app");
    let id = f.id("server");
    assert_eq!(f.attached(), std::slice::from_ref(&id));

    assert_eq!(f.client("app", "10.50.0.2", "3"), "pong");
    assert!(f.client("other", "10.50.0.2", "1").starts_with("failed"));
    // Foreground runs leave the holder when they exit.
    assert_eq!(f.attached(), [id]);

    f.ok(&["stop", "server"]);
    assert!(wait_until(Duration::from_secs(5), || f
        .attached()
        .is_empty()));
}

#[test]
fn containers_without_a_network_reach_their_own_loopback() {
    const SELF: &str = "import socket
s=socket.socket()
try:
    s.bind(('127.0.0.1', 8080)); s.listen(1)
    c=socket.create_connection(('127.0.0.1', 8080), timeout=3)
    print('reached')
except OSError as e:
    print('failed', e)";
    let f = Fixture::new();
    for flags in [&[][..], &["--network", "none"]] {
        let mut args = vec!["run", "--rm"];
        args.extend_from_slice(flags);
        args.extend(["fixture", "/usr/bin/python3", "-c", SELF]);
        assert_eq!(f.ok(&args).trim(), "reached", "{flags:?}");
    }
    // The host's own network is not the container's to change.
    f.ok(&[
        "run",
        "--name",
        "hosted",
        "--network",
        "host",
        "fixture",
        "/bin/true",
    ]);
    let spec = fs::read(f.home().join("containers/hosted/config.json")).unwrap();
    let spec: Value = serde_json::from_slice(&spec).unwrap();
    assert!(spec["hooks"].is_null(), "{spec}");
}

#[test]
fn a_restart_after_the_holder_dies_reconnects_running_members() {
    let f = Fixture::new();
    networks(&f);
    f.server("server", "app");
    let pid = f.holder(json!({"op": "status"}))["pid"].as_i64().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    assert!(wait_until(Duration::from_secs(5), || !Path::new(&format!(
        "/proc/{pid}/cmdline"
    ))
    .exists()
        || fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| stat.contains(") Z"))));

    // The next start finds no holder and re-attaches the running server.
    assert_eq!(f.client("app", "10.50.0.2", "3"), "pong");
    assert!(f.attached().contains(&f.id("server")));
}

#[test]
fn events_follow_a_running_containers_networks() {
    let f = Fixture::new();
    networks(&f);
    f.server("member", "app");
    let shown = |action: &str| {
        let filter = format!("event={action}");
        let args = ["events", "--since", "1h", "--until", "0s", "--filter"];
        let args = [
            &args[..],
            &[&filter, "--format", "{{.Actor.Attributes.name}}"],
        ]
        .concat();
        let names = f.ok(&args);
        names.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(shown("connect"), ["app"]);
    f.ok(&["network", "connect", "other", "member"]);
    assert_eq!(shown("connect"), ["app", "other"]);
    f.ok(&["network", "disconnect", "app", "member"]);
    assert_eq!(shown("disconnect"), ["app"]);
    f.ok(&["rm", "-f", "member"]);
    // The exit leaves only the network that was still connected.
    assert_eq!(shown("disconnect"), ["app", "other"]);
}

#[test]
fn a_running_member_is_connected_to_another_network_in_place() {
    let f = Fixture::new();
    networks(&f);
    f.server("server", "other");
    f.ok(&[
        "run",
        "-d",
        "--name",
        "prober",
        "--network",
        "app",
        "fixture",
        "/usr/bin/python3",
        "-c",
        PROBE,
        "10.51.0.2",
    ]);
    assert!(wait_until(Duration::from_secs(5), || f
        .ok(&["logs", "prober"])
        .contains("failed")));
    assert!(!f.ok(&["logs", "prober"]).contains("pong"));

    f.ok(&["network", "connect", "other", "prober"]);
    assert!(
        wait_until(Duration::from_secs(5), || f
            .ok(&["logs", "prober"])
            .contains("pong")),
        "{}",
        f.ok(&["logs", "prober"])
    );
}

/// Prints the interface of the default route whenever it changes.
const ROUTE: &str = "import time
last=None
while True:
    lines=[line.split() for line in open('/proc/net/route')]
    now=next((line[0] for line in lines if line[1]=='00000000'), None)
    if now and now!=last:
        last=now; print('route', now, flush=True)
    time.sleep(0.05)";

#[test]
fn the_gateway_priority_moves_the_default_route_and_survives_a_restart() {
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
        "run",
        "-d",
        "--name",
        "router",
        "--network",
        "app",
        "fixture",
        "/usr/bin/python3",
        "-c",
        ROUTE,
    ]);
    let last_route = |expected: &str| {
        let logs = || f.ok(&["logs", "router"]);
        assert!(
            wait_until(Duration::from_secs(5), || logs()
                .lines()
                .last()
                .is_some_and(|line| line == expected)),
            "not {expected}: {}",
            logs()
        );
    };
    last_route("route eth0");
    f.ok(&[
        "network",
        "connect",
        "--gw-priority",
        "1",
        "other",
        "router",
    ]);
    last_route("route eth1");

    f.ok(&["stop", "router"]);
    f.ok(&["network", "disconnect", "other", "router"]);
    f.ok(&["start", "router"]);
    last_route("route eth0");
    f.ok(&["stop", "router"]);
    f.ok(&["network", "connect", "--gw-priority=1", "other", "router"]);
    f.ok(&["start", "router"]);
    last_route("route eth1");
}

/// Prints the MAC address of each interface.
const MAC: &str = "import fcntl,socket
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
for _,name in sorted(socket.if_nameindex()):
    if name!='lo':
        print(name, fcntl.ioctl(s,0x8927,name.encode().ljust(256,b'\\0'))[18:24].hex(':'))";

#[test]
fn interfaces_keep_the_mac_addresses_that_inspect_shows() {
    let f = Fixture::new();
    networks(&f);
    let given = "02:42:ac:11:00:0a";
    let create = ["create", "--name", "c", "--network", "app"];
    let program = ["fixture", "/usr/bin/python3", "-c", MAC];
    f.ok(&[&create[..], &["--mac-address", given], &program].concat());
    f.ok(&["network", "connect", "other", "c"]);
    let field = "{{.NetworkSettings.Networks.other.MacAddress}}";
    let chosen = f.ok(&["inspect", "-f", field, "c"]);
    let expected = format!("eth0 {given}\neth1 {chosen}");
    for _ in 0..2 {
        assert_eq!(f.ok(&["start", "-a", "c"]), expected);
    }
}

#[test]
fn a_container_that_leaves_every_network_gets_its_own_namespaces_back() {
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
        "create",
        "--name",
        "c",
        "--network",
        "app",
        "fixture",
        "/usr/bin/python3",
        "-c",
        "print('done')",
    ]);
    let config = || -> Value {
        serde_json::from_str(
            &fs::read_to_string(f.home().join("containers/c/config.json")).unwrap(),
        )
        .unwrap()
    };
    let before = config();
    f.ok(&["start", "-a", "c"]);
    let joined = config();
    assert!(joined["linux"].get("uidMappings").is_none(), "{joined}");

    f.ok(&["network", "disconnect", "app", "c"]);
    f.ok(&["start", "-a", "c"]);
    let restored = config();
    assert_eq!(
        restored["linux"]["uidMappings"],
        before["linux"]["uidMappings"]
    );
    assert_eq!(
        restored["linux"]["gidMappings"],
        before["linux"]["gidMappings"]
    );
    assert_eq!(
        restored["linux"]["namespaces"],
        before["linux"]["namespaces"]
    );
    let trace = fs::read_to_string(f.home().join("trace")).unwrap();
    let runs: Vec<Value> = trace
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        runs[0]["network"].is_string() && runs[0]["mapped"] == false,
        "{trace}"
    );
    assert!(
        runs[1]["network"].is_null() && runs[1]["mapped"] == true,
        "{trace}"
    );
}

#[test]
fn published_ports_reach_a_networked_container() {
    published_port("/no-external-container-engine");
}

/// As above, in a holder whose user namespace also maps subordinate IDs.
#[test]
fn published_ports_reach_a_networked_container_with_subordinate_ids() {
    if !Path::new("/usr/bin/newuidmap").exists() {
        eprintln!("skipped: needs newuidmap (the uidmap package) and subordinate IDs");
        return;
    }
    published_port("/usr/bin");
}

fn published_port(path: &str) {
    let f = Fixture::new();
    networks(&f);
    let args = [
        "run",
        "-d",
        "--name",
        "web",
        "--network",
        "app",
        "-p",
        "127.0.0.1::8080",
        "fixture",
        "/usr/bin/python3",
        "-c",
        SERVER,
    ];
    let started = f.command(&args).env("PATH", path).output().unwrap();
    assert!(
        started.status.success(),
        "{}{}",
        String::from_utf8_lossy(&started.stderr),
        f.ok(&["logs", "web"])
    );
    assert!(wait_until(Duration::from_secs(10), || f
        .ok(&["logs", "web"])
        .contains("ready")));
    let port = f.ok(&["port", "web", "8080"]);
    let address = port
        .trim()
        .rsplit_once(' ')
        .map_or(port.trim(), |(_, a)| a)
        .to_owned();
    let mut reply = String::new();
    use std::io::Read;
    std::net::TcpStream::connect(&address)
        .unwrap()
        .read_to_string(&mut reply)
        .unwrap();
    assert_eq!(reply, "pong");
}

impl Fixture {
    fn resolve(&self, network: &str, name: &str) -> String {
        self.ok(&[
            "run",
            "--rm",
            "--network",
            network,
            "fixture",
            "/usr/bin/python3",
            "-c",
            QUERY,
            name,
            "1",
            "udp",
        ])
        .trim()
        .to_owned()
    }
}

#[test]
fn members_find_each_other_by_name_alias_and_short_id() {
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
        "run",
        "-d",
        "--name",
        "db",
        "--network",
        "app",
        "--network-alias",
        "database",
        "fixture",
        "/usr/bin/python3",
        "-c",
        SERVER,
    ]);
    let short = f.id("db")[..12].to_owned();
    for name in ["db", "database", short.as_str()] {
        assert_eq!(f.resolve("app", name), "rcode=0 10.50.0.2", "{name}");
    }
    // A container connected later is known by the alias it joined with.
    f.ok(&["network", "connect", "--alias", "cache", "other", "db"]);
    assert_eq!(f.resolve("other", "cache"), "rcode=0 10.51.0.2");
}

/// Resolves a name through 127.0.0.11, then connects to it, until it answers.
const NAMED_PROBE: &str = r#"import socket,struct,sys,time
name=sys.argv[1]
while True:
    try:
        q=struct.pack('>HHHHHH',7,0x0100,1,0,0,0)+b''.join(bytes([len(p)])+p.encode() for p in name.split('.'))+b'\0'+struct.pack('>HH',1,1)
        s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout(1); s.sendto(q,('127.0.0.11',53)); r=s.recv(512)
        address=socket.inet_ntoa(r[-4:]) if struct.unpack('>H',r[6:8])[0] else None
        c=socket.create_connection((address, 8080), timeout=0.5)
        print(name, address, c.recv(4).decode(), flush=True)
    except (OSError, TypeError) as e:
        print('failed', e, flush=True)
    time.sleep(0.1)"#;

#[test]
fn compose_services_reach_each_other_by_service_name() {
    let f = Fixture::new();
    let project = f.root.path().join("project");
    fs::create_dir(&project).unwrap();
    let command = |script: &str, args: &[&str]| {
        let mut all = vec!["/usr/bin/python3", "-c", script];
        all.extend_from_slice(args);
        serde_json::to_string(&all).unwrap()
    };
    fs::write(
        project.join("compose.yaml"),
        format!(
            "services:\n  db:\n    image: fixture\n    command: {}\n  web:\n    image: fixture\n    command: {}\n    depends_on: [db]\n",
            command(SERVER, &[]),
            command(NAMED_PROBE, &["db"]),
        ),
    )
    .unwrap();
    let file = project.join("compose.yaml");
    f.ok(&[
        "compose",
        "-p",
        "demo",
        "-f",
        file.to_str().unwrap(),
        "up",
        "-d",
    ]);
    assert!(
        wait_until(Duration::from_secs(10), || f
            .ok(&["logs", "demo-web-1"])
            .contains("pong")),
        "{}",
        f.ok(&["logs", "demo-web-1"])
    );
    assert!(f.ok(&["logs", "demo-web-1"]).contains("db 172."));
    f.ok(&[
        "compose",
        "-p",
        "demo",
        "-f",
        file.to_str().unwrap(),
        "down",
    ]);
    assert!(wait_until(Duration::from_secs(5), || f
        .attached()
        .is_empty()));
}

/// Slice B3: connects to `address:port` outside the container's networks.
const OUTBOUND: &str = "import socket,sys
try:
    c=socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=3)
    print(c.recv(64).decode())
except OSError as e:
    print('failed', e)";

/// A TCP server on the host that tells each client the address it came
/// from, and the host address containers should use to reach it.
fn host_server() -> (String, u16) {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    probe.connect("192.0.2.254:9").ok();
    let host = probe
        .local_addr()
        .ok()
        .map(|address| address.ip())
        .filter(|ip| !ip.is_unspecified() && !ip.is_loopback())
        .or_else(|| {
            // No route to that address: take any non-loopback IPv4 address.
            let output = Command::new("hostname").arg("-I").output().ok()?;
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .find_map(|word| word.parse::<std::net::Ipv4Addr>().ok())
                .map(std::net::IpAddr::V4)
        })
        .expect("a non-loopback host address");
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        use std::io::Write;
        for stream in listener.incoming().flatten() {
            let peer = stream.peer_addr().map(|a| a.ip().to_string());
            let _ =
                (&stream).write_all(format!("out from {}", peer.unwrap_or_default()).as_bytes());
        }
    });
    (host.to_string(), port)
}

impl Fixture {
    fn outbound(&self, network: &str, host: &str, port: u16) -> String {
        self.ok(&[
            "run",
            "--rm",
            "--network",
            network,
            "fixture",
            "/usr/bin/python3",
            "-c",
            OUTBOUND,
            host,
            &port.to_string(),
        ])
        .trim()
        .to_owned()
    }
}

#[test]
fn members_of_a_network_reach_hosts_outside_it() {
    let f = Fixture::new();
    networks(&f);
    let (host, port) = host_server();
    let reply = f.outbound("app", &host, port);
    // The connection leaves from the host, not from the container's address.
    assert!(reply.starts_with("out from "), "{reply}");
    assert!(!reply.contains("10.50."), "{reply}");
}

#[test]
fn an_internal_network_has_no_way_out() {
    let f = Fixture::new();
    f.ok(&[
        "network",
        "create",
        "--internal",
        "--subnet",
        "10.52.0.0/24",
        "sealed",
    ]);
    let (host, port) = host_server();
    let reply = f.outbound("sealed", &host, port);
    assert!(reply.starts_with("failed"), "{reply}");
    assert!(reply.contains("unreachable"), "{reply}");
}

#[test]
fn a_member_cannot_use_the_way_out_to_reach_another_network() {
    let f = Fixture::new();
    networks(&f);
    f.server("server", "other");
    // 10.51.0.2 is the server, on a network the client is not on.
    assert!(f.client("app", "10.51.0.2", "1").starts_with("failed"));
}

#[test]
fn a_members_dns_servers_reach_the_holder() {
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
        "run",
        "-d",
        "--name",
        "web",
        "--network",
        "app",
        "--dns",
        "192.0.2.53",
        "fixture",
        "/usr/bin/python3",
        "-c",
        SERVER,
    ]);
    let id = f.id("web");
    let status = f.holder(json!({"op": "status"}));
    assert_eq!(
        status["containers"][&id]["dns"],
        json!(["192.0.2.53:53"]),
        "{status}"
    );
}

/// Sends two datagrams to `address:port` and prints each reply with the
/// address it came from.
const UDP_CLIENT: &str = "import socket,sys
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout(3)
target=(sys.argv[1], int(sys.argv[2]))
try:
    for word in ('one', 'two'):
        s.sendto(word.encode(), target)
        data, source = s.recvfrom(256)
        print(data.decode(), 'from', '%s:%d' % source)
except OSError as e:
    print('failed', e)";

/// A UDP echo server on the host that names the address each datagram came
/// from, and the host address containers should use to reach it.
fn host_udp_server() -> (String, u16) {
    let (host, _) = host_server();
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut buffer = [0u8; 256];
        while let Ok((size, peer)) = socket.recv_from(&mut buffer) {
            let word = String::from_utf8_lossy(&buffer[..size]).to_string();
            let _ = socket.send_to(format!("{word} via {}", peer.ip()).as_bytes(), peer);
        }
    });
    (host, port)
}

impl Fixture {
    fn udp_client(&self, network: &str, host: &str, port: u16) -> String {
        self.ok(&[
            "run",
            "--rm",
            "--network",
            network,
            "fixture",
            "/usr/bin/python3",
            "-c",
            UDP_CLIENT,
            host,
            &port.to_string(),
        ])
        .trim()
        .to_owned()
    }
}

#[test]
fn members_of_a_network_exchange_udp_with_hosts_outside_it() {
    let f = Fixture::new();
    networks(&f);
    let (host, port) = host_udp_server();
    let reply = f.udp_client("app", &host, port);
    // Replies come from the address the container sent to, and the
    // datagrams left from the host.
    let lines: Vec<&str> = reply.lines().collect();
    assert_eq!(lines.len(), 2, "{reply}");
    for (line, word) in lines.iter().zip(["one", "two"]) {
        assert!(line.starts_with(&format!("{word} via ")), "{reply}");
        assert!(line.ends_with(&format!(" from {host}:{port}")), "{reply}");
        assert!(!line.contains("via 10.50."), "{reply}");
    }
}

#[test]
fn udp_from_an_internal_network_has_no_way_out() {
    let f = Fixture::new();
    f.ok(&[
        "network",
        "create",
        "--internal",
        "--subnet",
        "10.52.0.0/24",
        "sealed",
    ]);
    let (host, port) = host_udp_server();
    let reply = f.udp_client("sealed", &host, port);
    assert!(reply.starts_with("failed"), "{reply}");
    assert!(reply.contains("unreachable"), "{reply}");
}

/// Echoes UDP on port 8080, for a container on another network.
const UDP_SERVER: &str = "import socket
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.bind(('0.0.0.0', 8080)); print('ready', flush=True)
while True:
    d,a=s.recvfrom(256); s.sendto(d,a)";

#[test]
fn udp_cannot_use_the_way_out_to_reach_another_network() {
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
        "run",
        "-d",
        "--name",
        "echo",
        "--network",
        "other",
        "fixture",
        "/usr/bin/python3",
        "-c",
        UDP_SERVER,
    ]);
    assert!(wait_until(Duration::from_secs(10), || f
        .ok(&["logs", "echo"])
        .contains("ready")));
    let reply = f.udp_client("app", "10.51.0.2", 8080);
    assert!(reply.starts_with("failed"), "{reply}");
}

#[test]
fn idle_udp_flows_are_closed() {
    let f = Fixture::new();
    networks(&f);
    let (host, port) = host_udp_server();
    // A member keeps the holder up while flows come and go.
    f.server("server", "app");
    let flows = || f.holder(json!({"op": "status"}))["udp_flows"].as_u64();
    assert_eq!(flows(), Some(0));
    let result = f
        .command(&[
            "run",
            "--rm",
            "--network",
            "app",
            "fixture",
            "/usr/bin/python3",
            "-c",
            UDP_CLIENT,
            &host,
            &port.to_string(),
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&result.stdout).contains("two via"));
    assert_eq!(flows(), Some(1));
    // BOCKER_UDP_FLOW_IDLE_MS, set for the holder, shortens the idle time.
    assert!(wait_until(Duration::from_secs(5), || flows() == Some(0)));
}

//! Slice B2b and later: containers on user-defined networks join the network
//! holder's namespaces.
//!
//! The fake runtime does what youki is expected to do with a spec whose
//! user and network namespaces are given by path: it joins them, here with
//! `nsenter`, and runs the process on the host filesystem. That lets these
//! tests check real connectivity between containers on a host where youki
//! itself cannot run. They need unprivileged user and network namespaces,
//! `nsenter` and `python3`.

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
    if paths.get("network"):
        if not paths.get("user") or mapped:
            sys.exit("fake runtime: a joined network namespace needs the owning user namespace and no mappings")
        argv = ["/usr/bin/nsenter", "--preserve-credentials", "--user=" + paths["user"],
                "--net=" + paths["network"], "--"] + argv
    os.makedirs(directory(name), exist_ok=True)
    with open(os.path.join(root, "..", "trace"), "a") as trace:
        trace.write(json.dumps({"run": name, "network": paths.get("network"), "mapped": mapped}) + "\n")
    child = subprocess.Popen(argv, env=env)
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
        Command::new(self.root.path().join("bocker"))
            .args(args)
            .env("BOCKER_HOME", self.home())
            .env("PATH", "/no-external-container-engine")
            .output()
            .unwrap()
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
        inspected[0]["container"]["id"].as_str().unwrap().to_owned()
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
    let f = Fixture::new();
    networks(&f);
    f.ok(&[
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
    ]);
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

// The Engine API through the Bocker VM: the guest serves it on vsock
// (`system service -H vsock://:PORT`), and the host's `system service
// --forward ADDRESS` serves the host socket and relays each connection to
// it. Vsock loopback doesn't connect on every host, so the relay is tested
// against a "guest" service on a Unix socket, with its own store; the QEMU
// guest self-test covers vsock.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Scene {
    dir: tempfile::TempDir,
    children: Vec<Child>,
}

impl Scene {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["run", "home", "guest-run"] {
            fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        Scene {
            dir,
            children: Vec::new(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `bocker ARGS` as the guest (store `guest-store`) or the host
    /// (store `host-store`).
    fn bocker(&self, guest: bool, args: &[&str]) -> Command {
        let mut command = Command::new(BOCKER);
        let (store, run) = if guest {
            ("guest-store", "guest-run")
        } else {
            ("store", "run")
        };
        command
            .args(args)
            .env_clear()
            .env("HOME", self.path("home"))
            .env("BOCKER_HOME", self.path(store))
            .env("XDG_RUNTIME_DIR", self.path(run))
            .env("PATH", self.path("bin"))
            .stdin(Stdio::null());
        command
    }

    fn output(&self, guest: bool, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = self.bocker(guest, args);
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    /// Starts `bocker ARGS` in the background with its output in `log`, and
    /// returns that output once it says `want`.
    fn spawn(
        &mut self,
        guest: bool,
        args: &[&str],
        env: &[(&str, &str)],
        log: &str,
        want: &str,
    ) -> String {
        let file = fs::File::create(self.path(log)).unwrap();
        let mut command = self.bocker(guest, args);
        command.stdout(file.try_clone().unwrap()).stderr(file);
        for (key, value) in env {
            command.env(key, value);
        }
        self.children.push(command.spawn().unwrap());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let text = fs::read_to_string(self.path(log)).unwrap_or_default();
            if text.contains(want) {
                return text;
            }
            assert!(Instant::now() < deadline, "no {want:?} in: {text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A "guest" Engine API on a Unix socket, with its own store.
    fn guest(&mut self) -> PathBuf {
        let socket = self.path("guest.sock");
        let host = format!("unix://{}", socket.display());
        self.spawn(
            true,
            &["system", "service", "-H", &host],
            &[],
            "guest.log",
            "serving the Docker Engine API",
        );
        socket
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// One HTTP request over `socket`; returns the status line and body.
fn request(socket: &Path, method: &str, path: &str, body: &str) -> (String, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.lines().next().unwrap_or_default().to_string();
    let body = reply
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

#[test]
fn forward_relays_the_host_socket_to_the_guest_engine_api() {
    let mut scene = Scene::new();
    let guest = scene.guest();
    let made = scene.output(true, &["volume", "create", "guestvol"], &[]);
    assert!(made.status.success(), "{}", text(&made.stderr));

    let host = scene.path("host.sock");
    let log = scene.spawn(
        false,
        &[
            "system",
            "service",
            "-H",
            &format!("unix://{}", host.display()),
            "--forward",
            &format!("unix://{}", guest.display()),
        ],
        &[],
        "host.log",
        "serving the Docker Engine API",
    );
    assert!(
        log.contains(&format!(
            "bocker: serving the Docker Engine API on unix://{}, forwarded to unix://{} (Bocker {VERSION}, API 1.47)",
            host.display(),
            guest.display()
        )),
        "{log}"
    );

    // Reads come from the guest's store, not the host's.
    let (status, body) = request(&host, "GET", "/v1.47/volumes", "");
    assert!(status.contains("200"), "{status}");
    assert!(body.contains("\"guestvol\""), "{body}");

    // Changes land in the guest's store.
    let (status, body) = request(
        &host,
        "POST",
        "/v1.47/volumes/create",
        r#"{"Name":"fromhost"}"#,
    );
    assert!(status.contains("201"), "{status} {body}");
    let listed = scene.output(true, &["volume", "ls", "-q"], &[]);
    assert!(text(&listed.stdout).contains("fromhost"));
    let host_store = scene.output(false, &["volume", "ls", "-q"], &[]);
    assert!(!text(&host_store.stdout).contains("fromhost"));

    // The real Docker CLI through the forwarder, when installed.
    let docker = Command::new("docker")
        .args(["-H", &format!("unix://{}", host.display()), "volume", "ls"])
        .env("DOCKER_CONFIG", scene.path("docker"))
        .output();
    if let Ok(output) = docker {
        assert!(output.status.success(), "{}", text(&output.stderr));
        let listed = text(&output.stdout);
        assert!(
            listed.contains("guestvol") && listed.contains("fromhost"),
            "{listed}"
        );
    }
}

#[test]
fn forward_refuses_a_guest_that_does_not_answer() {
    let scene = Scene::new();
    let missing = scene.path("nothing.sock");
    let host = scene.path("host.sock");
    let output = scene.output(
        false,
        &[
            "system",
            "service",
            "-H",
            &format!("unix://{}", host.display()),
            "--forward",
            &format!("unix://{}", missing.display()),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "the Engine API at unix://{} doesn't answer:",
            missing.display()
        )),
        "{stderr}"
    );
    assert!(!host.exists(), "no host socket for a missing guest");
}

#[test]
fn forward_takes_unix_or_vsock_addresses() {
    let scene = Scene::new();
    let output = scene.output(
        false,
        &["system", "service", "--forward", "tcp://1.2.3.4:2375"],
        &[],
    );
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr).contains(
            "--forward must be unix:///PATH or vsock://CID:PORT, not \"tcp://1.2.3.4:2375\""
        ),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn with_bocker_host_on_vsock_the_service_forwards_to_the_guest_api() {
    let scene = Scene::new();
    // Not sent through the command bridge: the service runs here and
    // forwards to the guest's Engine API on vsock port 2375 of the same VM.
    let output = scene.output(
        false,
        &["system", "service"],
        &[("BOCKER_HOST", "vsock://3:1024")],
    );
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("the Engine API at vsock://3:2375 doesn't answer:"),
        "{stderr}"
    );
}

#[test]
fn with_bocker_host_on_a_unix_socket_the_service_needs_forward() {
    let mut scene = Scene::new();
    let output = scene.output(
        false,
        &["system", "service"],
        &[("BOCKER_HOST", "unix:///nowhere/agent.sock")],
    );
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr).contains(
            "BOCKER_HOST names a Unix socket, so name the guest's Engine API with --forward unix:///PATH or vsock://CID:PORT"
        ),
        "{}",
        text(&output.stderr)
    );
    // With --forward, it runs here as well.
    let guest = scene.guest();
    let log = scene.spawn(
        false,
        &[
            "system",
            "service",
            "--forward",
            &format!("unix://{}", guest.display()),
        ],
        &[("BOCKER_HOST", "unix:///nowhere/agent.sock")],
        "host.log",
        "forwarded to",
    );
    let default = scene.path("run/bocker/docker.sock");
    assert!(
        log.contains(&format!("on unix://{}, forwarded", default.display())),
        "{log}"
    );
    let (status, _) = request(&default, "GET", "/_ping", "");
    assert!(status.contains("200"), "{status}");
}

#[test]
fn the_guest_serves_the_engine_api_on_vsock() {
    let mut scene = Scene::new();
    let port = 40000 + std::process::id() % 20000;
    let log = scene.spawn(
        true,
        &["system", "service", "-H", &format!("vsock://:{port}")],
        &[],
        "guest.log",
        "serving the Docker Engine API",
    );
    assert!(
        log.contains(&format!(
            "bocker: serving the Docker Engine API on vsock port {port}"
        )),
        "{log}"
    );
    let bad = scene.output(true, &["system", "service", "-H", "vsock://:many"], &[]);
    assert_eq!(bad.status.code(), Some(125));
    assert!(
        text(&bad.stderr)
            .contains("--host must be unix:///PATH or vsock://:PORT, not \"vsock://:many\""),
        "{}",
        text(&bad.stderr)
    );
}

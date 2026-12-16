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

// With BOCKER_SHARES (HOST=GUEST;...), the forwarder rewrites host paths in
// container create requests to where the guest sees them, as the command
// bridge rewrites command lines, and refuses paths outside every share.

impl Scene {
    /// A one-file image `sample:local` in the guest's store.
    fn guest_image(&self) {
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, "hello.txt", std::io::Cursor::new(b"hello"))
            .unwrap();
        let path = self.path("rootfs.tar");
        fs::write(&path, archive.into_inner().unwrap()).unwrap();
        let output = self.output(
            true,
            &["import", path.to_str().unwrap(), "sample:local"],
            &[],
        );
        assert!(output.status.success(), "{}", text(&output.stderr));
    }

    /// The host's view `mac/Users/me` (not on this disk) shared as the
    /// guest's `vm/Users/me`, which holds `src/` and `data/`.
    fn shares(&self) -> (PathBuf, PathBuf, String) {
        let host = self.path("mac/Users/me");
        let guest = self.path("vm/Users/me");
        for sub in ["src", "data"] {
            fs::create_dir_all(guest.join(sub)).unwrap();
        }
        let spec = format!("{}={}", host.display(), guest.display());
        (host, guest, spec)
    }

    /// The forwarder on `host.sock` to the guest, with `env`.
    fn forwarder(&mut self, guest: &Path, env: &[(&str, &str)]) -> PathBuf {
        let host = self.path("host.sock");
        self.spawn(
            false,
            &[
                "system",
                "service",
                "-H",
                &format!("unix://{}", host.display()),
                "--forward",
                &format!("unix://{}", guest.display()),
            ],
            env,
            "host.log",
            "forwarded to",
        );
        host
    }
}

fn mount_sources(socket: &Path, id: &str) -> Vec<String> {
    let (status, body) = request(socket, "GET", &format!("/v1.47/containers/{id}/json"), "");
    assert!(status.contains("200"), "{status} {body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    let mut sources: Vec<String> = json["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["Type"] == "bind")
        .map(|m| m["Source"].as_str().unwrap().to_string())
        .collect();
    sources.sort();
    sources
}

fn created_id(status: &str, body: &str) -> String {
    assert!(status.contains("201"), "{status} {body}");
    let json: serde_json::Value = serde_json::from_str(body).unwrap();
    json["Id"].as_str().unwrap().to_string()
}

#[test]
fn forward_rewrites_bind_mounts_through_the_shares() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);

    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {
            "Binds": [format!("{}/src:/src:ro", host.display()), "named:/named"],
            "Mounts": [
                {"Type": "bind", "Source": format!("{}/data", host.display()), "Target": "/data"},
                {"Type": "volume", "Source": "other", "Target": "/other"}
            ]
        }
    })
    .to_string();
    let (status, reply) = request(
        &forwarder,
        "POST",
        "/v1.47/containers/create?name=shared",
        &body,
    );
    let id = created_id(&status, &reply);
    assert_eq!(
        mount_sources(&guest_socket, &id),
        [
            format!("{}/data", guest.display()),
            format!("{}/src", guest.display())
        ]
    );
    // Named volumes stay named.
    let volumes = text(&scene.output(true, &["volume", "ls", "-q"], &[]).stdout);
    assert!(
        volumes.contains("named") && volumes.contains("other"),
        "{volumes}"
    );
}

#[test]
fn forward_rewrites_a_chunked_create_body() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {"Binds": [format!("{}/src:/src", host.display())]}
    })
    .to_string();
    let mut stream = UnixStream::connect(&forwarder).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let (first, second) = body.split_at(body.len() / 2);
    write!(
        stream,
        "POST /containers/create HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{first}\r\n{:x}\r\n{second}\r\n0\r\n\r\n",
        first.len(),
        second.len()
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.lines().next().unwrap_or_default().to_string();
    let body = reply.split_once("\r\n\r\n").unwrap().1;
    let id = created_id(&status, body);
    assert_eq!(
        mount_sources(&guest_socket, &id),
        [format!("{}/src", guest.display())]
    );
}

#[test]
fn forward_refuses_a_bind_mount_outside_every_share() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, _, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    for host_config in [
        serde_json::json!({"Binds": ["/elsewhere/src:/src"]}),
        serde_json::json!({"Mounts": [{"Type": "bind", "Source": "/elsewhere/src", "Target": "/src"}]}),
    ] {
        let body = serde_json::json!({"Image": "sample:local", "Cmd": ["true"], "HostConfig": host_config}).to_string();
        let (status, reply) = request(&forwarder, "POST", "/v1.47/containers/create", &body);
        assert!(status.contains("400"), "{status} {reply}");
        assert!(
            reply.contains(&format!(
                "Mounts denied: /elsewhere/src is not in a folder shared with the Bocker VM ({})",
                host.display()
            )),
            "{reply}"
        );
    }
    let (_, listed) = request(&guest_socket, "GET", "/v1.47/containers/json?all=1", "");
    assert_eq!(listed.trim(), "[]", "nothing reached the guest");
}

#[test]
fn forward_without_shares_passes_bind_mounts_unchanged() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (_, guest, _) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {"Binds": [format!("{}/src:/src", guest.display())]}
    })
    .to_string();
    let (status, reply) = request(&forwarder, "POST", "/containers/create", &body);
    let id = created_id(&status, &reply);
    assert_eq!(
        mount_sources(&guest_socket, &id),
        [format!("{}/src", guest.display())]
    );
}

#[test]
fn forward_refuses_malformed_shares() {
    let scene = Scene::new();
    let output = scene.output(
        false,
        &["system", "service", "--forward", "unix:///nowhere.sock"],
        &[("BOCKER_SHARES", "relative=/guest")],
    );
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr)
            .contains("BOCKER_SHARES entry \"relative=/guest\" must join two absolute paths"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn real_docker_create_through_the_forwarder_uses_guest_paths() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let Ok(output) = Command::new("docker")
        .args([
            "-H",
            &format!("unix://{}", forwarder.display()),
            "create",
            "--name",
            "viadocker",
            "-v",
            &format!("{}/src:/src", host.display()),
            "--mount",
            &format!("type=bind,source={}/data,target=/data", host.display()),
            "sample:local",
            "true",
        ])
        .env("DOCKER_CONFIG", scene.path("docker"))
        .output()
    else {
        eprintln!("skipped: needs docker");
        return;
    };
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        mount_sources(&guest_socket, "viadocker"),
        [
            format!("{}/data", guest.display()),
            format!("{}/src", guest.display())
        ]
    );
}

// Docker socket mounts (`-v /var/run/docker.sock:/var/run/docker.sock`, as
// Testcontainers, dev containers and CI runners use) point at the guest's own
// Engine API socket, as Docker Desktop points them at its VM's. The guest
// serves the API on vsock and on that socket at once (`-H` repeats).

impl Scene {
    /// The forwarder on `host.sock`, with the guest's own socket as the
    /// guest Docker socket.
    fn socket_forwarder(&mut self, guest: &Path, env: &[(&str, &str)]) -> PathBuf {
        let target = guest.display().to_string();
        let mut env: Vec<(&str, &str)> = env.to_vec();
        env.push(("BOCKER_GUEST_DOCKER_SOCKET", &target));
        self.forwarder(guest, &env)
    }
}

#[test]
fn the_guest_serves_vsock_and_a_unix_socket_at_once() {
    let mut scene = Scene::new();
    let port = 40000 + (std::process::id() + 7) % 20000;
    let socket = scene.path("guest-run/docker.sock");
    let log = scene.spawn(
        true,
        &[
            "system",
            "service",
            "-H",
            &format!("vsock://:{port}"),
            "-H",
            &format!("unix://{}", socket.display()),
        ],
        &[],
        "guest.log",
        "serving the Docker Engine API on unix://",
    );
    assert!(
        log.contains(&format!(
            "serving the Docker Engine API on vsock port {port}"
        )),
        "{log}"
    );
    let (status, body) = request(&socket, "GET", "/_ping", "");
    assert!(status.contains("200") && body == "OK", "{status} {body}");
}

#[test]
fn forward_points_docker_socket_mounts_at_the_guest_socket() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let forwarder = scene.socket_forwarder(&guest_socket, &[]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {
            "Binds": [
                "/var/run/docker.sock:/var/run/docker.sock",
                format!("{}:/host.sock:ro", forwarder.display())
            ],
            "Mounts": [{"Type": "bind", "Source": "/var/run/docker.sock", "Target": "/mounted.sock"}]
        }
    })
    .to_string();
    let (status, reply) = request(&forwarder, "POST", "/v1.47/containers/create", &body);
    let id = created_id(&status, &reply);
    let guest = guest_socket.display().to_string();
    assert_eq!(
        mount_sources(&guest_socket, &id),
        [guest.clone(), guest.clone(), guest]
    );
}

#[test]
fn docker_socket_mounts_win_over_shares() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    // The forwarder's socket lies inside a share, yet it means the engine.
    let spec = format!(
        "{}={}",
        scene.path("").display(),
        scene.path("vm").display()
    );
    let forwarder = scene.socket_forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {"Binds": [format!("{}:/docker.sock", forwarder.display())]}
    })
    .to_string();
    let (status, reply) = request(&forwarder, "POST", "/containers/create", &body);
    let id = created_id(&status, &reply);
    assert_eq!(
        mount_sources(&guest_socket, &id),
        [guest_socket.display().to_string()]
    );
}

#[test]
fn docker_socket_mounts_default_to_the_vm_socket() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let forwarder = scene.forwarder(&guest_socket, &[]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {"Binds": ["/var/run/docker.sock:/var/run/docker.sock"]}
    })
    .to_string();
    // This stand-in guest has no /run/bocker/docker.sock, so the guest says
    // which source it was given.
    let (status, reply) = request(&forwarder, "POST", "/containers/create", &body);
    assert!(status.contains("400"), "{status} {reply}");
    assert!(reply.contains("/run/bocker/docker.sock"), "{reply}");
}

#[test]
fn real_docker_socket_mount_through_the_forwarder() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let forwarder = scene.socket_forwarder(&guest_socket, &[]);
    let Ok(output) = Command::new("docker")
        .args([
            "-H",
            &format!("unix://{}", forwarder.display()),
            "create",
            "--name",
            "ryuklike",
            "-v",
            "/var/run/docker.sock:/var/run/docker.sock",
            "sample:local",
            "true",
        ])
        .env("DOCKER_CONFIG", scene.path("docker"))
        .output()
    else {
        eprintln!("skipped: needs docker");
        return;
    };
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        mount_sources(&guest_socket, "ryuklike"),
        [guest_socket.display().to_string()]
    );
}

// Responses show host paths again: through the forwarder, a container's
// bind sources in `GET /containers/{id}/json` and `GET /containers/json`
// are mapped back from the guest's paths through the shares, as Docker
// Desktop shows the paths the user gave. Paths outside every share (the
// guest's own Docker socket, guest-only folders) pass unchanged.

/// The containers' bind sources in `/containers/json?all=1` at `socket`.
fn listed_sources(socket: &Path) -> Vec<String> {
    let (status, body) = request(socket, "GET", "/v1.47/containers/json?all=1", "");
    assert!(status.contains("200"), "{status} {body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    let mut sources: Vec<String> = json
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["Mounts"].as_array().unwrap().clone())
        .filter(|m| m["Type"] == "bind")
        .map(|m| m["Source"].as_str().unwrap().to_string())
        .collect();
    sources.sort();
    sources
}

#[test]
fn forward_shows_host_paths_in_inspect_and_lists() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let elsewhere = scene.path("vm-only");
    fs::create_dir_all(&elsewhere).unwrap();
    let forwarder = scene.socket_forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    // One bind made in the guest directly, outside every share.
    let made = scene.output(
        true,
        &[
            "create",
            "--name",
            "guestside",
            "-v",
            &format!("{}:/x", elsewhere.display()),
            "sample:local",
            "true",
        ],
        &[],
    );
    assert!(made.status.success(), "{}", text(&made.stderr));
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {
            "Binds": [
                format!("{}/src:/src:ro", host.display()),
                "/var/run/docker.sock:/var/run/docker.sock"
            ],
            "Mounts": [{"Type": "bind", "Source": format!("{}/data", host.display()), "Target": "/data"}]
        }
    })
    .to_string();
    let (status, reply) = request(&forwarder, "POST", "/v1.47/containers/create", &body);
    let id = created_id(&status, &reply);

    let socket = guest_socket.display().to_string();
    let mut host_view = vec![
        format!("{}/data", host.display()),
        format!("{}/src", host.display()),
        socket.clone(),
    ];
    host_view.sort();
    assert_eq!(mount_sources(&forwarder, &id), host_view);
    // The guest itself still says where it mounted them.
    let mut guest_view = vec![
        format!("{}/data", guest.display()),
        format!("{}/src", guest.display()),
        socket.clone(),
    ];
    guest_view.sort();
    assert_eq!(mount_sources(&guest_socket, &id), guest_view);
    // Outside every share: unchanged.
    assert_eq!(
        mount_sources(&forwarder, "guestside"),
        [elsewhere.display().to_string()]
    );
    let mut listed = host_view.clone();
    listed.push(elsewhere.display().to_string());
    listed.sort();
    assert_eq!(listed_sources(&forwarder), listed);
}

#[test]
fn forward_without_shares_shows_guest_paths() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (_, guest, _) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[]);
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["true"],
        "HostConfig": {"Binds": [format!("{}/src:/src", guest.display())]}
    })
    .to_string();
    let (status, reply) = request(&forwarder, "POST", "/containers/create", &body);
    let id = created_id(&status, &reply);
    assert_eq!(
        mount_sources(&forwarder, &id),
        [format!("{}/src", guest.display())]
    );
}

#[test]
fn forward_passes_errors_and_other_documents_unchanged() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    let (_, _, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let (status, body) = request(&forwarder, "GET", "/v1.47/containers/missing/json", "");
    assert!(status.contains("404"), "{status} {body}");
    assert!(body.contains("No such container: missing"), "{body}");
    let (status, body) = request(&forwarder, "GET", "/v1.47/version", "");
    assert!(
        status.contains("200") && body.contains("\"ApiVersion\""),
        "{status} {body}"
    );
}

#[test]
fn real_docker_inspect_through_the_forwarder_shows_host_paths() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, _, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let docker = |args: &[&str]| {
        Command::new("docker")
            .arg("-H")
            .arg(format!("unix://{}", forwarder.display()))
            .args(args)
            .env("DOCKER_CONFIG", scene.path("docker"))
            .output()
    };
    let source = format!("{}/src", host.display());
    let Ok(created) = docker(&[
        "create",
        "--name",
        "shown",
        "-v",
        &format!("{source}:/src"),
        "sample:local",
        "true",
    ]) else {
        eprintln!("skipped: needs docker");
        return;
    };
    assert!(created.status.success(), "{}", text(&created.stderr));
    let inspected = docker(&[
        "inspect",
        "-f",
        "{{range .Mounts}}{{.Source}}{{end}}",
        "shown",
    ])
    .unwrap();
    assert!(inspected.status.success(), "{}", text(&inspected.stderr));
    assert_eq!(text(&inspected.stdout).trim(), source);
}

// Host-folder volumes through the VM: `DriverOpts.device` in
// `POST /volumes/create` is a host path, rewritten through the shares like
// a bind source (an unshared one is refused), and volume documents show it
// as the host path again.

fn host_folder_volume(device: &str) -> String {
    serde_json::json!({
        "Name": "hostdir",
        "DriverOpts": {"type": "none", "o": "bind", "device": device}
    })
    .to_string()
}

#[test]
fn forward_rewrites_host_folder_volume_devices_both_ways() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let host_device = format!("{}/data", host.display());
    let guest_device = format!("{}/data", guest.display());
    let (status, reply) = request(
        &forwarder,
        "POST",
        "/v1.47/volumes/create",
        &host_folder_volume(&host_device),
    );
    assert!(status.contains("201"), "{status} {reply}");
    let created: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(created["Options"]["device"], host_device.as_str());
    // The guest stored its own path.
    let (_, body) = request(&guest_socket, "GET", "/v1.47/volumes/hostdir", "");
    let stored: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(stored["Options"]["device"], guest_device.as_str());
    // Through the forwarder, inspect and the list show the host's.
    let (_, body) = request(&forwarder, "GET", "/v1.47/volumes/hostdir", "");
    let shown: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(shown["Options"]["device"], host_device.as_str());
    let (status, body) = request(&forwarder, "GET", "/v1.47/volumes", "");
    assert!(status.contains("200"), "{status} {body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        listed["Volumes"][0]["Options"]["device"],
        host_device.as_str()
    );
}

#[test]
fn forward_refuses_a_volume_device_outside_every_share() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    let (_, _, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let (status, reply) = request(
        &forwarder,
        "POST",
        "/volumes/create",
        &host_folder_volume("/etc/secrets"),
    );
    assert!(status.contains("400"), "{status} {reply}");
    assert!(
        reply.contains("Mounts denied: /etc/secrets is not in a folder shared with the Bocker VM"),
        "{reply}"
    );
    let (_, body) = request(&guest_socket, "GET", "/volumes/hostdir", "");
    assert!(
        body.contains("no such volume"),
        "nothing reached the guest: {body}"
    );
}

#[test]
fn real_docker_volume_through_the_forwarder_uses_host_folders() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let docker = |args: &[&str]| {
        Command::new("docker")
            .arg("-H")
            .arg(format!("unix://{}", forwarder.display()))
            .args(args)
            .env("DOCKER_CONFIG", scene.path("docker"))
            .output()
    };
    let device = format!("{}/src", host.display());
    let Ok(created) = docker(&[
        "volume",
        "create",
        "--opt",
        "type=none",
        "--opt",
        "o=bind",
        "--opt",
        &format!("device={device}"),
        "code",
    ]) else {
        eprintln!("skipped: needs docker");
        return;
    };
    assert!(created.status.success(), "{}", text(&created.stderr));
    let shown = docker(&["volume", "inspect", "-f", "{{.Options.device}}", "code"]).unwrap();
    assert_eq!(text(&shown.stdout).trim(), device);
    let stored = scene.output(true, &["volume", "inspect", "code"], &[]);
    assert!(
        text(&stored.stdout).contains(&format!("{}/src", guest.display())),
        "{}",
        text(&stored.stdout)
    );
}

#[test]
fn forward_rewrites_volume_devices_in_container_mounts() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let body = |device: String| {
        serde_json::json!({
            "Image": "sample:local",
            "Cmd": ["true"],
            "HostConfig": {"Mounts": [{
                "Type": "volume", "Source": "code", "Target": "/code",
                "VolumeOptions": {"DriverConfig": {"Name": "local", "Options": {"type": "none", "o": "bind", "device": device}}}
            }]}
        })
        .to_string()
    };
    let (status, reply) = request(
        &forwarder,
        "POST",
        "/v1.47/containers/create",
        &body("/etc/secrets".into()),
    );
    assert!(status.contains("400"), "{status} {reply}");
    assert!(
        reply.contains("Mounts denied: /etc/secrets is not in a folder shared"),
        "{reply}"
    );
    let (status, reply) = request(
        &forwarder,
        "POST",
        "/v1.47/containers/create",
        &body(format!("{}/src", host.display())),
    );
    let id = created_id(&status, &reply);
    let (_, stored) = request(&guest_socket, "GET", "/volumes/code", "");
    let stored: serde_json::Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        stored["Options"]["device"],
        format!("{}/src", guest.display()).as_str()
    );
    // Through the forwarder the container's volume mount shows the host folder.
    let (_, shown) = request(&forwarder, "GET", &format!("/containers/{id}/json"), "");
    let shown: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(
        shown["Mounts"][0]["Source"],
        format!("{}/src", host.display()).as_str()
    );
}

#[test]
fn real_docker_mount_volume_opt_through_the_forwarder() {
    let mut scene = Scene::new();
    let guest_socket = scene.guest();
    scene.guest_image();
    let (host, guest, spec) = scene.shares();
    let forwarder = scene.forwarder(&guest_socket, &[("BOCKER_SHARES", &spec)]);
    let mount = format!(
        "type=volume,source=code,target=/code,volume-driver=local,volume-opt=type=none,volume-opt=o=bind,volume-opt=device={}/src",
        host.display()
    );
    let Ok(output) = Command::new("docker")
        .arg("-H")
        .arg(format!("unix://{}", forwarder.display()))
        .args([
            "create",
            "--name",
            "withvol",
            "--mount",
            &mount,
            "sample:local",
            "true",
        ])
        .env("DOCKER_CONFIG", scene.path("docker"))
        .output()
    else {
        eprintln!("skipped: needs docker");
        return;
    };
    assert!(output.status.success(), "{}", text(&output.stderr));
    let (_, stored) = request(&guest_socket, "GET", "/volumes/code", "");
    assert!(
        stored.contains(&format!("{}/src", guest.display())),
        "{stored}"
    );
}

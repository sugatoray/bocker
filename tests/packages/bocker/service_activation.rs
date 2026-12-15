//! Starting `bocker system service` on demand: a listening socket passed by
//! systemd's socket activation (`LISTEN_FDS`/`LISTEN_PID`), and
//! `--idle-timeout`, after which an unused service exits so that the next
//! connection starts it again.

use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        io::AsRawFd,
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

struct Scene {
    dir: tempfile::TempDir,
}

impl Scene {
    fn new() -> Self {
        let scene = Scene {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(scene.path("run")).unwrap();
        scene
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `bocker system service ARGS`, with an empty PATH so no `docker` CLI
    /// is found, and its standard error in `service.log`.
    fn service(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BOCKER);
        command
            .args(["system", "service"])
            .args(args)
            .env_clear()
            .env("HOME", self.path("home"))
            .env("BOCKER_HOME", self.path("store"))
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("PATH", self.path("bin"))
            .stdin(Stdio::null())
            .stderr(fs::File::create(self.path("service.log")).unwrap());
        command
    }

    fn log(&self) -> String {
        fs::read_to_string(self.path("service.log")).unwrap_or_default()
    }
}

fn ping(socket: &Path) -> String {
    let mut stream = UnixStream::connect(socket).unwrap();
    // A socket nobody serves would otherwise block the test forever.
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .unwrap_or_else(|error| panic!("no reply on {}: {error}", socket.display()));
    reply
}

fn wait_for_socket(socket: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(socket).is_err() {
        assert!(Instant::now() < deadline, "no socket {}", socket.display());
        thread::sleep(Duration::from_millis(20));
    }
}

/// The child's exit status if it exits within `limit`.
fn exits_within(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if Instant::now() > deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn serves_on_a_socket_passed_by_systemd() {
    let scene = Scene::new();
    let socket = scene.path("activated.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let fd = listener.as_raw_fd();
    // As systemd does: the socket as descriptor 3, and LISTEN_PID naming
    // the service itself. Rust builds the child's environment before
    // forking, so a shell sets LISTEN_PID to its own PID, which `exec` keeps.
    let command = scene.service(&["--idle-timeout", "1s"]);
    let mut command = {
        let mut shell = Command::new("/bin/sh");
        shell
            .arg("-c")
            .arg("LISTEN_FDS=1 LISTEN_PID=$$ exec \"$0\" \"$@\"")
            .arg(command.get_program())
            .args(command.get_args());
        shell
            .env_clear()
            .envs(command.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
            .stdin(Stdio::null())
            .stderr(fs::File::create(scene.path("service.log")).unwrap());
        shell
    };
    unsafe {
        command.pre_exec(move || {
            // dup2 onto itself keeps close-on-exec, so clear it by hand.
            let moved = if fd == 3 {
                libc::fcntl(3, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, 3)
            };
            if moved < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = Killed(command.spawn().unwrap());

    let reply = ping(&socket);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}{}", scene.log());
    assert!(reply.ends_with("OK"), "{reply}");
    let log = scene.log();
    assert!(
        log.contains(&format!(
            "serving the Docker Engine API on unix://{} (socket activation)",
            socket.display()
        )),
        "{log}"
    );
    assert!(
        !scene.path("run/bocker/docker.sock").exists(),
        "an activated service binds no socket of its own"
    );

    let status = exits_within(&mut child.0, Duration::from_secs(8)).expect("idle exit");
    assert!(status.success(), "{status}: {}", scene.log());
    // systemd owns the socket: the service leaves it in place, and it still
    // queues connections for the next start.
    assert!(socket.exists());
    assert!(UnixStream::connect(&socket).is_ok());
}

#[test]
fn real_socket_activation_starts_the_service_on_first_connection() {
    // The child's PATH is cleared, so name the tool by its full path.
    let found = Command::new("sh")
        .args(["-c", "command -v systemd-socket-activate"])
        .output()
        .unwrap();
    let activate = String::from_utf8_lossy(&found.stdout).trim().to_string();
    if activate.is_empty() {
        eprintln!("skipped: needs systemd-socket-activate");
        return;
    }
    let scene = Scene::new();
    let socket = scene.path("activated.sock");
    let child = Command::new(&activate)
        .arg("-l")
        .arg(&socket)
        .arg("-E")
        .arg(format!("BOCKER_HOME={}", scene.path("store").display()))
        .arg("-E")
        .arg(format!("XDG_RUNTIME_DIR={}", scene.path("run").display()))
        .arg("-E")
        .arg(format!("HOME={}", scene.path("home").display()))
        .args([BOCKER, "system", "service"])
        .env_clear()
        .env("PATH", scene.path("bin"))
        .stdin(Stdio::null())
        .stderr(fs::File::create(scene.path("service.log")).unwrap())
        .spawn()
        .unwrap();
    let _child = Killed(child);
    wait_for_socket(&socket);
    // Nothing runs Bocker until this first connection.
    let reply = ping(&socket);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}{}", scene.log());
    assert!(
        scene.log().contains("(socket activation)"),
        "{}",
        scene.log()
    );
}

#[test]
fn idle_timeout_exits_after_the_last_connection() {
    let scene = Scene::new();
    let socket = scene.path("run/bocker/docker.sock");
    let mut child = Killed(scene.service(&["--idle-timeout", "1s"]).spawn().unwrap());
    wait_for_socket(&socket);
    assert!(ping(&socket).starts_with("HTTP/1.1 200"));
    let status = exits_within(&mut child.0, Duration::from_secs(8)).expect("idle exit");
    assert!(status.success(), "{status}");
    let log = scene.log();
    assert!(
        log.contains("bocker: no connections for 1s, exiting"),
        "{log}"
    );
    assert!(!socket.exists(), "the service removes the socket it bound");
}

#[test]
fn idle_timeout_waits_for_open_connections() {
    let scene = Scene::new();
    let socket = scene.path("run/bocker/docker.sock");
    let mut child = Killed(scene.service(&["--idle-timeout", "1s"]).spawn().unwrap());
    wait_for_socket(&socket);
    // A client such as `docker events` or `logs -f` keeps a connection open.
    let open = UnixStream::connect(&socket).unwrap();
    thread::sleep(Duration::from_millis(2500));
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "exited with a connection open"
    );
    drop(open);
    let status = exits_within(&mut child.0, Duration::from_secs(8)).expect("idle exit");
    assert!(status.success(), "{status}");
}

#[test]
fn idle_timeout_must_be_a_duration() {
    let scene = Scene::new();
    let output = scene
        .service(&["--idle-timeout", "soon"])
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(125));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--idle-timeout must be a duration such as 10m or 30s, not \"soon\""),
        "{stderr}"
    );
}

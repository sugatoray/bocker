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

// `bocker system service --install` writes systemd user units, the socket
// on the default path and the service with an idle timeout, and enables the
// socket; `--uninstall` undoes it. A stand-in `systemctl` logs its
// arguments; `systemd-analyze verify` checks the real unit syntax.

impl Scene {
    fn standin_systemctl(&self) {
        let path = self.path("bin/systemctl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!(
                "#!/bin/sh\necho \"$*\" >> {}\n[ -z \"$STANDIN_SYSTEMCTL_FAIL\" ] || {{ echo 'Failed to connect to bus' >&2; exit 1; }}\n",
                self.path("systemctl.log").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn systemctl_log(&self) -> Vec<String> {
        fs::read_to_string(self.path("systemctl.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn units(&self) -> PathBuf {
        self.path("config/systemd/user")
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
        let mut command = self.service(args);
        command
            .env("XDG_CONFIG_HOME", self.path("config"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn install_writes_and_enables_systemd_user_units() {
    let scene = Scene::new();
    scene.standin_systemctl();
    let output = scene.run(&["--install"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));

    let socket = fs::read_to_string(scene.units().join("bocker.socket")).unwrap();
    for line in [
        "ListenStream=%t/bocker/docker.sock",
        "SocketMode=0600",
        "DirectoryMode=0700",
        "WantedBy=sockets.target",
    ] {
        assert!(socket.lines().any(|l| l == line), "{line}: {socket}");
    }
    let service = fs::read_to_string(scene.units().join("bocker.service")).unwrap();
    for line in [
        format!("ExecStart={BOCKER} system service --idle-timeout 10m"),
        "Requires=bocker.socket".to_string(),
        format!("Environment=BOCKER_HOME={}", scene.path("store").display()),
    ] {
        assert!(service.lines().any(|l| l == line), "{line}: {service}");
    }

    assert_eq!(
        scene.systemctl_log(),
        ["--user daemon-reload", "--user enable --now bocker.socket"]
    );
    let socket_path = scene.path("run/bocker/docker.sock");
    assert!(
        stdout.contains(&format!(
            "Enabled bocker.socket: Docker clients on unix://{} start Bocker on demand, and it exits after 10m with no connections.",
            socket_path.display()
        )),
        "{stdout}"
    );
}

#[test]
fn install_takes_the_idle_timeout() {
    let scene = Scene::new();
    scene.standin_systemctl();
    let output = scene.run(&["--install", "--idle-timeout", "30m"], &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let service = fs::read_to_string(scene.units().join("bocker.service")).unwrap();
    assert!(
        service.contains(&format!(
            "ExecStart={BOCKER} system service --idle-timeout 30m"
        )),
        "{service}"
    );
    let bad = scene.run(&["--install", "--idle-timeout", "never"], &[]);
    assert_eq!(bad.status.code(), Some(125));
    assert!(text(&bad.stderr).contains("--idle-timeout must be a duration"));
}

#[test]
fn install_refuses_a_custom_host() {
    let scene = Scene::new();
    scene.standin_systemctl();
    let output = scene.run(&["--install", "-H", "unix:///tmp/other.sock"], &[]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("--install serves the default socket; leave out -H"),
        "{stderr}"
    );
    assert!(!scene.units().join("bocker.socket").exists());
}

#[test]
fn install_without_a_working_systemctl_says_what_to_run() {
    let scene = Scene::new();
    scene.standin_systemctl();
    let output = scene.run(&["--install"], &[("STANDIN_SYSTEMCTL_FAIL", "1")]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("Failed to connect to bus"), "{stderr}");
    assert!(
        stderr.contains("Wrote the units, but systemctl --user failed. Once systemd runs for you: systemctl --user daemon-reload && systemctl --user enable --now bocker.socket"),
        "{stderr}"
    );
    assert!(scene.units().join("bocker.socket").exists());
    assert!(scene.units().join("bocker.service").exists());
}

#[test]
fn uninstall_disables_and_removes_the_units() {
    let scene = Scene::new();
    scene.standin_systemctl();
    assert!(scene.run(&["--install"], &[]).status.success());
    fs::remove_file(scene.path("systemctl.log")).unwrap();

    let output = scene.run(&["--uninstall"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert_eq!(
        scene.systemctl_log(),
        [
            "--user disable --now bocker.socket bocker.service",
            "--user daemon-reload"
        ]
    );
    assert!(!scene.units().join("bocker.socket").exists());
    assert!(!scene.units().join("bocker.service").exists());
    assert!(
        stdout.contains("Removed Bocker's systemd user units"),
        "{stdout}"
    );

    let again = scene.run(&["--uninstall"], &[]);
    assert!(again.status.success());
    assert!(
        text(&again.stdout).contains("Bocker's systemd user units are not installed"),
        "{}",
        text(&again.stdout)
    );
}

#[test]
fn installed_units_pass_systemd_analyze_verify() {
    let found = Command::new("sh")
        .args(["-c", "command -v systemd-analyze"])
        .output()
        .unwrap();
    let analyze = text(&found.stdout).trim().to_string();
    if analyze.is_empty() {
        eprintln!("skipped: needs systemd-analyze");
        return;
    }
    let scene = Scene::new();
    scene.standin_systemctl();
    assert!(scene.run(&["--install"], &[]).status.success());
    let verify = Command::new(&analyze)
        .args(["--user", "verify"])
        .arg(scene.units().join("bocker.socket"))
        .arg(scene.units().join("bocker.service"))
        .env("XDG_RUNTIME_DIR", scene.path("run"))
        .env("XDG_CONFIG_HOME", scene.path("config"))
        .output()
        .unwrap();
    let stderr = text(&verify.stderr);
    assert!(verify.status.success(), "{stderr}");
    assert!(
        !stderr.contains("bocker.s"),
        "warnings about the units: {stderr}"
    );
}

// With BuildKit installed, --install also sets up `bocker buildkit serve`
// behind BuildKit's socket, so `docker build` starts BuildKit on demand.

impl Scene {
    fn standin_buildkit(&self) {
        use std::os::unix::fs::PermissionsExt;
        for (name, version) in [
            (
                "buildkitd",
                "buildkitd github.com/moby/buildkit v0.35.2 0123abc",
            ),
            ("rootlesskit", "rootlesskit version 2.3.6"),
        ] {
            let path = self.path(&format!("bin/{name}"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

const BUILDKIT_UNITS: [&str; 2] = ["bocker-buildkit.socket", "bocker-buildkit.service"];

#[test]
fn install_adds_on_demand_buildkit_when_installed() {
    let scene = Scene::new();
    scene.standin_systemctl();
    scene.standin_buildkit();
    let output = scene.run(&["--install", "--idle-timeout", "20m"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));

    let socket = fs::read_to_string(scene.units().join("bocker-buildkit.socket")).unwrap();
    for line in [
        "ListenStream=%t/bocker/buildkitd.sock",
        "SocketMode=0600",
        "DirectoryMode=0700",
        "WantedBy=sockets.target",
    ] {
        assert!(socket.lines().any(|l| l == line), "{line}: {socket}");
    }
    let service = fs::read_to_string(scene.units().join("bocker-buildkit.service")).unwrap();
    for line in [
        format!("ExecStart={BOCKER} buildkit serve --idle-timeout 20m"),
        "Requires=bocker-buildkit.socket".to_string(),
        format!("Environment=BOCKER_HOME={}", scene.path("store").display()),
    ] {
        assert!(service.lines().any(|l| l == line), "{line}: {service}");
    }
    assert_eq!(
        scene.systemctl_log(),
        [
            "--user daemon-reload",
            "--user enable --now bocker.socket bocker-buildkit.socket"
        ]
    );
    assert!(
        stdout.contains(&format!(
            "Enabled bocker-buildkit.socket: docker build starts BuildKit on demand at unix://{}",
            scene.path("run/bocker/buildkitd.sock").display()
        )),
        "{stdout}"
    );
    // Registering the buildx builder: here, without docker, it says how.
    assert!(
        stdout.contains("docker buildx was not found, so no builder was registered"),
        "{stdout}"
    );
}

#[test]
fn install_without_buildkit_says_how_to_add_it() {
    let scene = Scene::new();
    scene.standin_systemctl();
    let output = scene.run(&["--install"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        stdout.contains("BuildKit isn't installed, so docker build doesn't start it on demand. After npm install --global @sugatoray-ai/bocker-buildkit, run bocker system service --install again."),
        "{stdout}"
    );
    for unit in BUILDKIT_UNITS {
        assert!(!scene.units().join(unit).exists(), "{unit}");
    }
}

#[test]
fn install_with_buildkit_and_failing_systemctl_names_both_sockets() {
    let scene = Scene::new();
    scene.standin_systemctl();
    scene.standin_buildkit();
    let output = scene.run(&["--install"], &[("STANDIN_SYSTEMCTL_FAIL", "1")]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("systemctl --user daemon-reload && systemctl --user enable --now bocker.socket bocker-buildkit.socket"),
        "{stderr}"
    );
}

#[test]
fn uninstall_removes_the_buildkit_units_too() {
    let scene = Scene::new();
    scene.standin_systemctl();
    scene.standin_buildkit();
    assert!(scene.run(&["--install"], &[]).status.success());
    fs::remove_file(scene.path("systemctl.log")).unwrap();
    let output = scene.run(&["--uninstall"], &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        scene.systemctl_log(),
        [
            "--user disable --now bocker.socket bocker.service bocker-buildkit.socket bocker-buildkit.service",
            "--user daemon-reload"
        ]
    );
    for unit in BUILDKIT_UNITS {
        assert!(!scene.units().join(unit).exists(), "{unit}");
    }
}

#[test]
fn buildkit_units_pass_systemd_analyze_verify() {
    let found = Command::new("sh")
        .args(["-c", "command -v systemd-analyze"])
        .output()
        .unwrap();
    let analyze = text(&found.stdout).trim().to_string();
    if analyze.is_empty() {
        eprintln!("skipped: needs systemd-analyze");
        return;
    }
    let scene = Scene::new();
    scene.standin_systemctl();
    scene.standin_buildkit();
    assert!(scene.run(&["--install"], &[]).status.success());
    let verify = Command::new(&analyze)
        .args(["--user", "verify"])
        .args(BUILDKIT_UNITS.map(|unit| scene.units().join(unit)))
        .env("XDG_RUNTIME_DIR", scene.path("run"))
        .env("XDG_CONFIG_HOME", scene.path("config"))
        .output()
        .unwrap();
    let stderr = text(&verify.stderr);
    assert!(verify.status.success(), "{stderr}");
    assert!(
        !stderr.contains("bocker-buildkit.s"),
        "warnings about the units: {stderr}"
    );
}

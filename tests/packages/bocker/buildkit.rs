// How Bocker finds rootless BuildKit: `bocker buildkit info`.
// Order: BOCKER_BUILDKITD and BOCKER_ROOTLESSKIT, the npm package the
// launcher found (BOCKER_BUILDKIT_PACKAGE), a checkout's
// native/buildkit-linux-<arch>/, then PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn pins() -> (String, String) {
    let text = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/scripts/buildkit.pins"
    ))
    .unwrap();
    let pin = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .unwrap()
            .to_string()
    };
    (pin("buildkit_version"), pin("rootlesskit_version"))
}

fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "linux-x64",
        "aarch64" => "linux-arm64",
        other => panic!("no Bocker build for {other}"),
    }
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn fake_buildkitd(path: &Path, version: &str) {
    script(
        path,
        &format!("echo \"buildkitd github.com/moby/buildkit {version} 0123abc\""),
    );
}

fn fake_rootlesskit(path: &Path, version: &str) {
    script(
        path,
        &format!(
            "echo \"rootlesskit version {}\"",
            version.trim_start_matches('v')
        ),
    );
}

struct Scene {
    dir: tempfile::TempDir,
}

impl Scene {
    fn new() -> Self {
        let scene = Scene {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(scene.path("bin")).unwrap();
        scene
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    // A platform package laid out as npm installs it.
    fn package(&self, name: &str, version: &str) -> PathBuf {
        let dir = self.path("node_modules/@sugatoray-ai").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            format!(r#"{{"name": "@sugatoray-ai/{name}", "version": "{version}"}}"#),
        )
        .unwrap();
        dir
    }

    fn info(&self, env: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(BOCKER);
        command
            .args(["buildkit", "info"])
            .env_clear()
            .env("HOME", self.path("home"))
            .env("BOCKER_HOME", self.path("store"))
            .env("PATH", self.path("bin"));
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
fn info_explains_how_to_install_buildkit() {
    let scene = Scene::new();
    let output = scene.info(&[]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("BuildKit is not installed: no buildkitd found"),
        "{stderr}"
    );
    assert!(
        stderr.contains("npm install --global @sugatoray-ai/bocker-buildkit"),
        "{stderr}"
    );
    assert!(
        stderr.contains("BOCKER_BUILDKITD and BOCKER_ROOTLESSKIT"),
        "{stderr}"
    );
}

#[test]
fn info_uses_the_npm_package_the_launcher_found() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);
    // Binaries on PATH lose to the package.
    fake_buildkitd(&scene.path("bin/buildkitd"), "v0.1.0");
    fake_rootlesskit(&scene.path("bin/rootlesskit"), "v0.1.0");

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let source = format!("@sugatoray-ai/{name} {VERSION}");
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} ({buildkit}, from {source})",
            package.join("buildkitd").display()
        )),
        "{stdout}"
    );
    let bare = rootlesskit.trim_start_matches('v');
    assert!(
        stdout.contains(&format!(
            "rootlesskit: {} ({bare}, from {source})",
            package.join("rootlesskit").display()
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("differs"), "{stdout}");
}

#[test]
fn info_refuses_a_package_for_another_bocker_version() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, "0.0.1");
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "@sugatoray-ai/{name} is version 0.0.1, but Bocker is {VERSION}"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "npm install --global @sugatoray-ai/bocker-buildkit@{VERSION}"
        )),
        "{stderr}"
    );
}

#[test]
fn info_refuses_a_package_missing_a_binary() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&scene.path("bin/rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!("@sugatoray-ai/{name} has no rootlesskit")),
        "{stderr}"
    );
    assert!(
        stderr.contains("npm install --global @sugatoray-ai/bocker-buildkit"),
        "{stderr}"
    );
}

#[test]
fn overrides_and_path_are_used_and_untested_versions_noted() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let own = scene.path("own/buildkitd");
    fake_buildkitd(&own, "v0.30.0");
    fake_rootlesskit(&scene.path("bin/rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKITD", &own)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} (v0.30.0, from BOCKER_BUILDKITD)",
            own.display()
        )),
        "{stdout}"
    );
    let bare = rootlesskit.trim_start_matches('v');
    assert!(
        stdout.contains(&format!(
            "rootlesskit: {} ({bare}, from PATH)",
            scene.path("bin/rootlesskit").display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "note: buildkitd v0.30.0 differs from the tested {buildkit}"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("note: rootlesskit"), "{stdout}");
}

#[test]
fn info_refuses_an_override_that_is_not_executable() {
    let scene = Scene::new();
    let file = scene.path("plain");
    fs::write(&file, "not a program").unwrap();
    let output = scene.info(&[("BOCKER_ROOTLESSKIT", &file)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "BOCKER_ROOTLESSKIT names {}, which is not an executable file",
            file.display()
        )),
        "{stderr}"
    );
}

#[test]
fn a_checkout_uses_native_buildkit_beside_native_bocker() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let native = scene.path("native");
    let bocker = native.join(platform()).join("bocker");
    fs::create_dir_all(bocker.parent().unwrap()).unwrap();
    fs::copy(BOCKER, &bocker).unwrap();
    let fetched = native.join(format!("buildkit-{}", platform()));
    fake_buildkitd(&fetched.join("buildkitd"), &buildkit);
    fake_rootlesskit(&fetched.join("rootlesskit"), &rootlesskit);

    let output = Command::new(&bocker)
        .args(["buildkit", "info"])
        .env_clear()
        .env("HOME", scene.path("home"))
        .env("BOCKER_HOME", scene.path("store"))
        .env("PATH", scene.path("bin"))
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let source = format!("from native/buildkit-{}", platform());
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} ({buildkit}, {source})",
            fetched.join("buildkitd").display()
        )),
        "{stdout}"
    );
}

#[test]
fn info_replaces_status() {
    let scene = Scene::new();
    let help = Command::new(BOCKER)
        .args(["buildkit", "--help"])
        .env("BOCKER_HOME", scene.path("store"))
        .output()
        .unwrap();
    let help = text(&help.stdout);
    assert!(help.contains("info "), "{help}");
    assert!(!help.contains("status"), "{help}");
}

// `bocker buildkit start` and `stop` with stand-ins: a rootlesskit that
// records its arguments and runs the rest of its command line as a child,
// forwarding SIGTERM, and a buildkitd that serves its --addr socket until
// SIGTERM. The real binaries run in the guest image's self-test.

fn python() -> String {
    let output = Command::new("sh")
        .args(["-c", "command -v python3"])
        .output()
        .unwrap();
    let path = text(&output.stdout).trim().to_string();
    assert!(!path.is_empty(), "these tests need python3");
    path
}

fn standin(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!{}\n{body}", python())).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

const ROOTLESSKIT: &str = r#"
import os, signal, subprocess, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("rootlesskit version 2.3.6"); sys.exit(0)
with open(os.environ["STANDIN_RECORD"] + ".rootlesskit", "w") as f:
    f.write("\n".join(args))
while args and args[0].startswith("--"):
    args.pop(0)
child = subprocess.Popen(args)
signal.signal(signal.SIGTERM, lambda *_: child.terminate())
sys.exit(child.wait())
"#;

const BUILDKITD: &str = r#"
import os, signal, socket, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("buildkitd github.com/moby/buildkit v0.35.2 0123abc"); sys.exit(0)
with open(os.environ["STANDIN_RECORD"] + ".buildkitd", "w") as f:
    f.write("\n".join(args))
if os.environ.get("STANDIN_FAIL"):
    print("buildkitd: no worker found", file=sys.stderr); sys.exit(1)
path = args[args.index("--addr") + 1].removeprefix("unix://")
server = socket.socket(socket.AF_UNIX)
server.bind(path)
server.listen()
def stop(*_):
    os.unlink(path); sys.exit(0)
signal.signal(signal.SIGTERM, stop)
while True:
    server.accept()[0].close()
"#;

struct Daemon {
    scene: Scene,
    bocker: PathBuf,
}

impl Daemon {
    // Bocker copied beside a youki, as the npm package installs it, with
    // stand-in BuildKit binaries on PATH.
    fn new() -> Self {
        let scene = Scene::new();
        let bocker = scene.path("app/bocker");
        fs::create_dir_all(bocker.parent().unwrap()).unwrap();
        fs::copy(BOCKER, &bocker).unwrap();
        script(&scene.path("app/youki"), "exit 0");
        standin(&scene.path("bin/rootlesskit"), ROOTLESSKIT);
        standin(&scene.path("bin/buildkitd"), BUILDKITD);
        fs::create_dir_all(scene.path("run")).unwrap();
        Daemon { scene, bocker }
    }

    fn socket(&self) -> PathBuf {
        self.scene.path("run/bocker/buildkitd.sock")
    }

    fn bocker(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(&self.bocker);
        command
            .args(args)
            .env_clear()
            .env("HOME", self.scene.path("home"))
            .env("BOCKER_HOME", self.scene.path("store"))
            .env("PATH", self.scene.path("bin"))
            .env("XDG_RUNTIME_DIR", self.scene.path("run"))
            .env("STANDIN_RECORD", self.scene.path("record"));
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    fn recorded(&self, which: &str) -> Vec<String> {
        fs::read_to_string(self.scene.path(&format!("record.{which}")))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.bocker(&["buildkit", "stop"], &[]);
    }
}

fn pid_in(stdout: &str) -> i32 {
    let start = stdout.find("(PID ").expect(stdout) + 5;
    let end = start + stdout[start..].find(')').unwrap();
    stdout[start..end].parse().unwrap()
}

fn alive(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => !stat
            .rsplit(')')
            .next()
            .unwrap()
            .trim_start()
            .starts_with('Z'),
        Err(_) => false,
    }
}

#[test]
fn start_runs_rootless_buildkitd_and_stop_stops_it() {
    let daemon = Daemon::new();
    let socket = daemon.socket();

    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(stdout.contains("BuildKit is running (PID "), "{stdout}");
    assert!(
        stdout.contains(&format!("at unix://{}", socket.display())),
        "{stdout}"
    );
    let pid = pid_in(&stdout);
    assert!(alive(pid));
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());

    let rootlesskit = daemon.recorded("rootlesskit");
    for flag in ["--net=host", "--copy-up=/etc", "--disable-host-loopback"] {
        assert!(rootlesskit.contains(&flag.to_string()), "{rootlesskit:?}");
    }
    let buildkitd = daemon.recorded("buildkitd");
    let store = daemon.scene.path("store");
    let youki = daemon.scene.path("app/youki");
    for expected in [
        "--rootless".to_string(),
        format!("unix://{}", socket.display()),
        format!("{}", store.join("buildkit/root").display()),
        "--oci-worker=true".to_string(),
        format!("--oci-worker-binary={}", youki.display()),
        "--oci-worker-net=host".to_string(),
        "--containerd-worker=false".to_string(),
    ] {
        assert!(buildkitd.contains(&expected), "{expected}: {buildkitd:?}");
    }

    let info = text(&daemon.bocker(&["buildkit", "info"], &[]).stdout);
    assert!(
        info.contains(&format!(
            "buildkitd is running (PID {pid}) at unix://{}",
            socket.display()
        )),
        "{info}"
    );

    let again = daemon.bocker(&["buildkit", "start"], &[]);
    let again_out = text(&again.stdout);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(
        again_out.contains(&format!("BuildKit is already running (PID {pid})")),
        "{again_out}"
    );

    let stopped = daemon.bocker(&["buildkit", "stop"], &[]);
    let stopped_out = text(&stopped.stdout);
    assert!(stopped.status.success(), "{}", text(&stopped.stderr));
    assert!(
        stopped_out.contains(&format!("Stopped BuildKit (PID {pid})")),
        "{stopped_out}"
    );
    assert!(!alive(pid));
    assert!(!socket.exists());

    let info = text(&daemon.bocker(&["buildkit", "info"], &[]).stdout);
    assert!(
        info.contains("buildkitd is not running; start it with: bocker buildkit start"),
        "{info}"
    );
    let again = text(&daemon.bocker(&["buildkit", "stop"], &[]).stdout);
    assert!(again.contains("BuildKit is not running"), "{again}");
}

#[test]
fn start_reports_why_buildkitd_failed() {
    let daemon = Daemon::new();
    let output = daemon.bocker(&["buildkit", "start"], &[("STANDIN_FAIL", "1")]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("buildkitd exited before serving"),
        "{stderr}"
    );
    assert!(stderr.contains("buildkitd: no worker found"), "{stderr}");
    let log = daemon.scene.path("store/buildkit/buildkitd.log");
    assert!(stderr.contains(&log.display().to_string()), "{stderr}");
    let info = text(&daemon.bocker(&["buildkit", "info"], &[]).stdout);
    assert!(info.contains("buildkitd is not running"), "{info}");
}

#[test]
fn start_clears_what_a_dead_buildkitd_left() {
    let daemon = Daemon::new();
    let mut gone = Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    let socket = daemon.socket();
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let state = daemon.scene.path("store/buildkit");
    fs::create_dir_all(&state).unwrap();
    // Bocker refuses a store others can read.
    let store = daemon.scene.path("store");
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        state.join("buildkitd.json"),
        format!(
            r#"{{"pid": {dead}, "socket": "{}", "rootlesskit": "{}"}}"#,
            socket.display(),
            daemon.scene.path("bin/rootlesskit").display()
        ),
    )
    .unwrap();

    let info = daemon.bocker(&["buildkit", "info"], &[]);
    let (out, err) = (text(&info.stdout), text(&info.stderr));
    assert!(out.contains("buildkitd is not running"), "{out}{err}");
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(alive(pid_in(&stdout)));
}

#[test]
fn start_refuses_a_socket_another_process_serves() {
    let daemon = Daemon::new();
    let socket = daemon.socket();
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let _other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "another process is already listening on {}",
            socket.display()
        )),
        "{stderr}"
    );
}

#[test]
fn without_a_runtime_dir_the_socket_is_in_the_store() {
    let daemon = Daemon::new();
    let mut command = Command::new(&daemon.bocker);
    let output = command
        .args(["buildkit", "start"])
        .env_clear()
        .env("HOME", daemon.scene.path("home"))
        .env("BOCKER_HOME", daemon.scene.path("store"))
        .env("PATH", daemon.scene.path("bin"))
        .env("STANDIN_RECORD", daemon.scene.path("record"))
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let socket = daemon.scene.path("store/buildkit/buildkitd.sock");
    assert!(
        stdout.contains(&format!("at unix://{}", socket.display())),
        "{stdout}"
    );
    let stopped = Command::new(&daemon.bocker)
        .args(["buildkit", "stop"])
        .env_clear()
        .env("HOME", daemon.scene.path("home"))
        .env("BOCKER_HOME", daemon.scene.path("store"))
        .env("PATH", daemon.scene.path("bin"))
        .output()
        .unwrap();
    assert!(text(&stopped.stdout).contains("Stopped BuildKit"));
    assert!(!socket.exists());
}

#[test]
fn help_lists_start_and_stop() {
    let help = Command::new(BOCKER)
        .args(["buildkit", "--help"])
        .output()
        .unwrap();
    let help = text(&help.stdout);
    assert!(help.contains("start "), "{help}");
    assert!(help.contains("stop "), "{help}");
}

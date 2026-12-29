// How Bocker finds rootless BuildKit: `bocker buildkit info`.
// Order: BOCKER_BUILDKITD_PATH and BOCKER_ROOTLESSKIT_PATH, the npm package the
// launcher found (BOCKER_BUILDKIT_PACKAGE_PATH), a checkout's
// native/buildkit-linux-<arch>/, then PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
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

// Put an executable in place from a child process. A file that this process
// holds open for writing also stays open in every child that another test
// starts at that moment, until it execs, and running the file then fails with
// "Text file busy" (ETXTBSY).
fn install(from: &Path, to: &Path) {
    let status = Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(status.success(), "cp {} {}", from.display(), to.display());
}

fn executable(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let draft = path.with_extension("draft");
    fs::write(&draft, text).unwrap();
    fs::set_permissions(&draft, fs::Permissions::from_mode(0o755)).unwrap();
    install(&draft, path);
    fs::remove_file(draft).unwrap();
}

fn script(path: &Path, body: &str) {
    executable(path, &format!("#!/bin/sh\n{body}\n"));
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
        let dir = self.path("node_modules/@bocker").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            format!(r#"{{"name": "@bocker/{name}", "version": "{version}"}}"#),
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
        stderr.contains("npm install --global @bocker/buildkit"),
        "{stderr}"
    );
    assert!(
        stderr.contains("BOCKER_BUILDKITD_PATH and BOCKER_ROOTLESSKIT_PATH"),
        "{stderr}"
    );
}

#[test]
fn info_uses_the_npm_package_the_launcher_found() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);
    // Binaries on PATH lose to the package.
    fake_buildkitd(&scene.path("bin/buildkitd"), "v0.1.0");
    fake_rootlesskit(&scene.path("bin/rootlesskit"), "v0.1.0");

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE_PATH", &package)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let source = format!("@bocker/{name} {VERSION}");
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
    let name = format!("buildkit-{}", platform());
    let package = scene.package(&name, "0.0.1");
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE_PATH", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "@bocker/{name} is version 0.0.1, but Bocker is {VERSION}"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("npm install --global @bocker/buildkit@{VERSION}")),
        "{stderr}"
    );
}

#[test]
fn info_refuses_a_package_missing_a_binary() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&scene.path("bin/rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE_PATH", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!("@bocker/{name} has no rootlesskit")),
        "{stderr}"
    );
    assert!(
        stderr.contains("npm install --global @bocker/buildkit"),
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

    let output = scene.info(&[("BOCKER_BUILDKITD_PATH", &own)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} (v0.30.0, from BOCKER_BUILDKITD_PATH)",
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
    let output = scene.info(&[("BOCKER_ROOTLESSKIT_PATH", &file)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "BOCKER_ROOTLESSKIT_PATH names {}, which is not an executable file",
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
    install(Path::new(BOCKER), &bocker);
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
// SIGTERM. The real binaries run in the VM image's self-test.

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
    executable(path, &format!("#!{}\n{body}", python()));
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
import os, signal, socket, sys, threading
args = sys.argv[1:]
if args == ["--version"]:
    print("buildkitd github.com/moby/buildkit v0.35.2 0123abc"); sys.exit(0)
with open(os.environ["STANDIN_RECORD"] + ".buildkitd", "w") as f:
    f.write("\n".join(args))
if os.environ.get("STANDIN_FAIL"):
    print("buildkitd: no worker found", file=sys.stderr); sys.exit(1)
path = args[args.index("--addr") + 1].removeprefix("unix://")
with open(os.environ["STANDIN_RECORD"] + ".starts", "a") as f:
    f.write(str(os.getpid()) + "\n")
server = socket.socket(socket.AF_UNIX)
server.bind(path)
server.listen()
def stop(*_):
    os.unlink(path); os._exit(0)
signal.signal(signal.SIGTERM, stop)
def answer(conn):
    # One line in, one line out, so tests can see bytes pass through.
    data = b""
    while not data.endswith(b"\n"):
        chunk = conn.recv(4096)
        if not chunk:
            break
        data += chunk
    if data:
        conn.sendall(b"buildkitd heard: " + data)
    conn.close()
while True:
    conn = server.accept()[0]
    threading.Thread(target=answer, args=(conn,), daemon=True).start()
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
        install(Path::new(BOCKER), &bocker);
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
fn start_and_info_say_that_builds_need_cgroup_v2() {
    let daemon = Daemon::new();
    let v1 = daemon.scene.path("cgroup-v1");
    fs::create_dir(&v1).unwrap();
    let env = [("BOCKER_CGROUP_ROOT_PATH", v1.to_str().unwrap())];
    let note = "RUN steps need cgroup v2";

    let started = daemon.bocker(&["buildkit", "start"], &env);
    let stderr = text(&started.stderr);
    assert!(started.status.success(), "{stderr}");
    assert!(stderr.contains(note), "{stderr}");

    let info = daemon.bocker(&["buildkit", "info"], &env);
    assert!(info.status.success(), "{}", text(&info.stderr));
    assert!(text(&info.stdout).contains(note), "{}", text(&info.stdout));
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

// Registering the buildx remote builder. A stand-in `docker` keeps builders
// and contexts in a JSON file and logs each command line; the real
// `docker buildx` was checked by hand against the real buildkitd.

const DOCKER: &str = r#"
import json, os, sys
state_path = os.environ["STANDIN_RECORD"] + ".docker.json"
state = {"builders": {}, "contexts": {}, "current": "default", "descriptions": {}}
if os.path.exists(state_path):
    state.update(json.load(open(state_path)))
args = sys.argv[1:]
with open(os.environ["STANDIN_RECORD"] + ".docker.log", "a") as log:
    log.write(" ".join(args) + "\n")
builders, contexts = state["builders"], state["contexts"]
def save():
    json.dump(state, open(state_path, "w"))
def fail(message):
    print(message, file=sys.stderr); sys.exit(1)
if args == ["buildx", "version"]:
    print("github.com/docker/buildx v0.39.0 360040a"); sys.exit(0)
if args[:2] == ["buildx", "inspect"]:
    name = args[2]
    if name in builders:
        driver, endpoint = builders[name]["driver"], builders[name]["endpoint"]
    elif name in contexts:
        # buildx's own builder for each Docker context
        driver, endpoint = "docker", name
    else:
        fail(f'ERROR: no builder "{name}" found')
    print(f"Name:          {name}\nDriver:        {driver}\n\nNodes:\nName:             {name}0\nEndpoint:         {endpoint}")
    sys.exit(0)
if args[:2] == ["buildx", "create"]:
    if os.environ.get("STANDIN_DOCKER_FAIL"):
        fail("ERROR: buildx is broken")
    name = args[args.index("--name") + 1]
    if name in contexts:
        fail(f'ERROR: instance name "{name}" already exists as context builder')
    if name in builders:
        fail(f'ERROR: existing instance for "{name}"')
    builders[name] = {"driver": args[args.index("--driver") + 1], "endpoint": args[-1]}
    save(); print(name); sys.exit(0)
if args[:2] == ["buildx", "rm"]:
    if args[2] not in builders:
        fail(f'ERROR: no builder "{args[2]}" found')
    del builders[args[2]]; save(); sys.exit(0)
if args[:2] == ["context", "inspect"]:
    if args[2] not in contexts:
        fail(f'context "{args[2]}" does not exist')
    if "--format" in args:
        print(contexts[args[2]])
    sys.exit(0)
if args[:2] in (["context", "create"], ["context", "update"]):
    name = args[2]
    if (args[1] == "create") == (name in contexts):
        fail(f"context {name}: wrong command")
    contexts[name] = args[args.index("--docker") + 1].removeprefix("host=")
    if args[1] == "create":
        state["descriptions"][name] = args[args.index("--description") + 1]
    save(); print(name); sys.exit(0)
if args[:2] == ["context", "rm"]:
    name = args[-1]
    if state["current"] == name and "-f" not in args:
        fail("cannot remove the current context")
    contexts.pop(name, None)
    if state["current"] == name:
        state["current"] = "default"
    save(); print(name); sys.exit(0)
if args == ["context", "show"]:
    print(state["current"]); sys.exit(0)
if args[:2] == ["context", "use"]:
    state["current"] = args[2]; save(); sys.exit(0)
print("stand-in docker: unexpected " + " ".join(args), file=sys.stderr); sys.exit(2)
"#;

impl Daemon {
    fn with_docker() -> Self {
        let daemon = Daemon::new();
        standin(&daemon.scene.path("bin/docker"), DOCKER);
        daemon
    }

    fn docker_state(&self) -> serde_json::Value {
        let path = self.scene.path("record.docker.json");
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap(),
            Err(_) => serde_json::json!({}),
        }
    }

    fn set_docker_state(&self, state: serde_json::Value) {
        fs::write(self.scene.path("record.docker.json"), state.to_string()).unwrap();
    }

    fn docker_log(&self) -> Vec<String> {
        fs::read_to_string(self.scene.path("record.docker.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn start_registers_the_buildx_remote_builder() {
    let daemon = Daemon::with_docker();
    let endpoint = format!("unix://{}", daemon.socket().display());
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "Registered the docker buildx builder bocker at {endpoint}"
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("Build with: docker build --builder bocker ..."),
        "{stdout}"
    );
    let creates: Vec<String> = daemon
        .docker_log()
        .into_iter()
        .filter(|line| line.starts_with("buildx create"))
        .collect();
    assert_eq!(
        creates,
        vec![format!(
            "buildx create --name bocker --driver remote --driver-opt default-load=true {endpoint}"
        )]
    );
    // Not made every context's builder: the user's default docker build
    // stays theirs.
    assert!(!daemon.docker_log().iter().any(|line| line.contains("use")));

    let again = daemon.bocker(&["buildkit", "start"], &[]);
    let again_out = text(&again.stdout);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(
        again_out.contains(&format!("The docker buildx builder bocker uses {endpoint}")),
        "{again_out}"
    );
    let count = daemon
        .docker_log()
        .iter()
        .filter(|line| line.starts_with("buildx create"))
        .count();
    assert_eq!(count, 1);
}

#[test]
fn start_replaces_a_bocker_builder_with_another_endpoint() {
    let daemon = Daemon::with_docker();
    daemon.set_docker_state(serde_json::json!({
        "builders": {"bocker": {"driver": "remote", "endpoint": "unix:///old/buildkitd.sock"}}
    }));
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let endpoint = format!("unix://{}", daemon.socket().display());
    assert_eq!(
        daemon.docker_state()["builders"]["bocker"]["endpoint"],
        endpoint.as_str()
    );
    assert!(
        daemon
            .docker_log()
            .contains(&"buildx rm bocker".to_string())
    );
}

#[test]
fn start_registers_the_builder_ahead_of_an_existing_bocker_context() {
    // docker build in a context uses the builder named after it, and buildx
    // refuses to create one while that context exists: so the context is
    // set aside, the builder created, and the context put back as it was.
    let daemon = Daemon::with_docker();
    daemon.set_docker_state(serde_json::json!({
        "contexts": {"bocker": "unix:///run/docker.sock"},
        "descriptions": {"bocker": "Bocker"},
        "current": "bocker"
    }));
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let state = daemon.docker_state();
    assert_eq!(state["builders"]["bocker"]["driver"], "remote", "{state}");
    assert_eq!(
        state["contexts"]["bocker"], "unix:///run/docker.sock",
        "{state}"
    );
    assert_eq!(state["current"], "bocker", "{state}");
    let log = daemon.docker_log();
    let at = |prefix: &str| {
        log.iter()
            .position(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix:?} in {log:?}"))
    };
    assert!(at("context rm -f bocker") < at("buildx create --name bocker"));
    assert!(at("buildx create --name bocker") < at("context create bocker"));
    assert!(at("context create bocker") < at("context use bocker"));
    assert!(
        stdout.contains("In the Docker context bocker, docker build uses it."),
        "{stdout}"
    );
}

#[test]
fn start_leaves_the_current_context_alone() {
    let daemon = Daemon::with_docker();
    daemon.set_docker_state(serde_json::json!({
        "contexts": {"bocker": "unix:///run/docker.sock"}
    }));
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let state = daemon.docker_state();
    assert_eq!(state["current"], "default", "{state}");
    assert_eq!(
        state["contexts"]["bocker"], "unix:///run/docker.sock",
        "{state}"
    );
    assert!(
        !daemon
            .docker_log()
            .iter()
            .any(|line| line.starts_with("context use"))
    );
}

#[test]
fn start_without_docker_buildx_says_how_to_register() {
    let daemon = Daemon::new();
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "note: docker buildx was not found, so no builder was registered. To register it: \
             docker buildx create --name bocker --driver remote --driver-opt default-load=true unix://{}",
            daemon.socket().display()
        )),
        "{stdout}"
    );
}

#[test]
fn start_reports_a_failed_registration() {
    let daemon = Daemon::with_docker();
    let output = daemon.bocker(&["buildkit", "start"], &[("STANDIN_DOCKER_FAIL", "1")]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(
            "BuildKit is running, but registering the docker buildx builder bocker failed"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("ERROR: buildx is broken"), "{stderr}");
}

// The real stack, when this machine has it: the fetched buildkitd and
// rootlesskit (scripts/fetch-buildkit.sh), the built youki, the docker CLI
// with buildx, and Bocker's Engine API. The Dockerfile has no RUN step, so
// it also passes on cgroup v1, where youki can't run BuildKit's steps.

struct RealStack {
    dir: tempfile::TempDir,
    app: PathBuf,
    service: Option<std::process::Child>,
}

impl RealStack {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn env(&self, command: &mut Command) {
        let native = Path::new(env!("CARGO_MANIFEST_DIR")).join("native");
        let fetched = native.join(format!("buildkit-{}", platform()));
        command
            .env("HOME", self.path("home"))
            .env("BOCKER_HOME", self.path("store"))
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("DOCKER_CONFIG", self.path("docker"))
            .env("BOCKER_BUILDKITD_PATH", fetched.join("buildkitd"))
            .env("BOCKER_ROOTLESSKIT_PATH", fetched.join("rootlesskit"))
            .env_remove("DOCKER_HOST")
            .env_remove("DOCKER_CONTEXT")
            .env_remove("BUILDX_BUILDER")
            .env_remove("BOCKER_HOST");
    }

    fn bocker(&self, args: &[&str]) -> Output {
        let mut command = Command::new(self.app.join("bocker"));
        command.args(args);
        self.env(&mut command);
        command.output().unwrap()
    }

    fn docker(&self, args: &[&str]) -> Output {
        let mut command = Command::new("docker");
        command.args(args);
        self.env(&mut command);
        command.output().unwrap()
    }
}

impl Drop for RealStack {
    fn drop(&mut self) {
        self.bocker(&["buildkit", "stop"]);
        if let Some(mut service) = self.service.take() {
            let _ = service.kill();
            let _ = service.wait();
        }
    }
}

fn real_stack() -> Option<RealStack> {
    let native = Path::new(env!("CARGO_MANIFEST_DIR")).join("native");
    let youki = native.join(platform()).join("youki");
    let fetched = native.join(format!("buildkit-{}", platform()));
    let docker_buildx = Command::new("docker")
        .args(["buildx", "version"])
        .output()
        .is_ok_and(|output| output.status.success());
    let newuidmap = Command::new("sh")
        .args(["-c", "command -v newuidmap"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !(youki.is_file() && fetched.join("buildkitd").is_file() && docker_buildx && newuidmap) {
        eprintln!("skipped: needs native youki, fetched BuildKit, docker buildx and newuidmap");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    fs::create_dir_all(&app).unwrap();
    install(Path::new(BOCKER), &app.join("bocker"));
    install(&youki, &app.join("youki"));
    for sub in ["home", "run", "docker", "ctx"] {
        fs::create_dir_all(dir.path().join(sub)).unwrap();
    }
    let mut stack = RealStack {
        dir,
        app,
        service: None,
    };
    let mut service = Command::new(stack.app.join("bocker"));
    service
        .args(["system", "service"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    stack.env(&mut service);
    stack.service = Some(service.spawn().unwrap());
    let socket = stack.path("run/bocker/docker.sock");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        assert!(std::time::Instant::now() < deadline, "no Engine API socket");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The service creates the Docker context bocker just after it listens.
    while !stack
        .docker(&["context", "inspect", "bocker"])
        .status
        .success()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "no Docker context bocker"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Some(stack)
}

#[test]
fn real_docker_buildx_builds_into_bocker() {
    let Some(stack) = real_stack() else { return };
    let (buildkit, _) = pins();
    let started = stack.bocker(&["buildkit", "start"]);
    let started_out = text(&started.stdout);
    assert!(
        started.status.success(),
        "{}{started_out}",
        text(&started.stderr)
    );
    assert!(
        started_out.contains("Registered the docker buildx builder bocker"),
        "{started_out}"
    );

    let inspect = stack.docker(&["buildx", "inspect", "bocker", "--bootstrap"]);
    let inspect_out = text(&inspect.stdout);
    assert!(
        inspect.status.success(),
        "{}{inspect_out}",
        text(&inspect.stderr)
    );
    assert!(
        inspect_out.contains("Driver:        remote"),
        "{inspect_out}"
    );
    assert!(
        inspect_out.contains("default-load=\"true\""),
        "{inspect_out}"
    );
    assert!(
        inspect_out.contains("Status:           running"),
        "{inspect_out}"
    );
    assert!(
        inspect_out.contains(&format!("BuildKit version: {buildkit}")),
        "{inspect_out}"
    );

    // The service created the Docker context bocker, start put the builder
    // bocker ahead of it, and the current context didn't change.
    assert!(
        started_out.contains("In the Docker context bocker, docker build uses it."),
        "{started_out}"
    );
    let contexts = text(&stack.docker(&["context", "ls"]).stdout);
    let socket = format!("unix://{}", stack.path("run/bocker/docker.sock").display());
    assert!(
        contexts
            .lines()
            .any(|line| line.starts_with("bocker ") && line.contains(&socket)),
        "{contexts}"
    );
    assert!(!contexts.contains("bocker *"), "not switched: {contexts}");
    let current = text(&stack.docker(&["context", "show"]).stdout);
    assert_eq!(current.trim(), "default");

    let ctx = stack.path("ctx");
    fs::write(ctx.join("hello.txt"), "hello from buildkit\n").unwrap();
    fs::write(
        ctx.join("Dockerfile"),
        "FROM scratch\nCOPY hello.txt /\nLABEL via=buildkit\n",
    )
    .unwrap();
    let built = stack.docker(&[
        "--context",
        "bocker",
        "build",
        "-t",
        "viabk:1",
        ctx.to_str().unwrap(),
    ]);
    let built_err = text(&built.stderr);
    assert!(built.status.success(), "{built_err}");
    assert!(built_err.contains("importing to docker"), "{built_err}");

    let inspected = stack.bocker(&["image", "inspect", "viabk:1"]);
    assert!(inspected.status.success(), "{}", text(&inspected.stderr));
    // What a user does: switch once, then plain docker build.
    let switched = stack.docker(&["context", "use", "bocker"]);
    assert!(switched.status.success(), "{}", text(&switched.stderr));
    let plain = stack.docker(&["build", "-t", "viabk:2", ctx.to_str().unwrap()]);
    let plain_err = text(&plain.stderr);
    assert!(plain.status.success(), "{plain_err}");
    assert!(plain_err.contains("importing to docker"), "{plain_err}");
    assert!(
        stack
            .bocker(&["image", "inspect", "viabk:2"])
            .status
            .success()
    );

    let json: serde_json::Value = serde_json::from_slice(&inspected.stdout).unwrap();
    assert_eq!(json[0]["Config"]["Labels"]["via"], "buildkit", "{json}");
}

// `bocker system service` on its default socket creates the Docker context
// `bocker` (or points it back at the socket), without switching to it, and
// gives it the buildx builder `bocker` when that exists.

struct Service {
    child: std::process::Child,
    log: PathBuf,
}

impl Service {
    fn start(daemon: &Daemon, host: Option<&str>) -> Self {
        let log = daemon.scene.path("service.log");
        let mut command = Command::new(&daemon.bocker);
        command.args(["system", "service"]);
        if let Some(host) = host {
            command.args(["--host", host]);
        }
        let child = command
            .env_clear()
            .env("HOME", daemon.scene.path("home"))
            .env("BOCKER_HOME", daemon.scene.path("store"))
            .env("PATH", daemon.scene.path("bin"))
            .env("XDG_RUNTIME_DIR", daemon.scene.path("run"))
            .env("STANDIN_RECORD", daemon.scene.path("record"))
            .stdin(std::process::Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        Service { child, log }
    }

    /// The service's output once it has said `want`, within ten seconds.
    fn wait_for(&self, want: &str) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let log = fs::read_to_string(&self.log).unwrap_or_default();
            if log.contains(want) {
                return log;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no {want:?} in: {log}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn engine_socket(daemon: &Daemon) -> String {
    format!(
        "unix://{}",
        daemon.scene.path("run/bocker/docker.sock").display()
    )
}

#[test]
fn service_creates_the_bocker_docker_context_without_switching() {
    let daemon = Daemon::with_docker();
    let service = Service::start(&daemon, None);
    let log = service.wait_for("docker context use bocker");
    let socket = engine_socket(&daemon);
    assert!(
        log.contains(&format!(
            "bocker: the Docker context bocker points to {socket}"
        )),
        "{log}"
    );
    let state = daemon.docker_state();
    assert_eq!(state["contexts"]["bocker"], socket.as_str());
    assert_eq!(state["descriptions"]["bocker"], "Bocker");
    assert_eq!(state["current"], "default", "{state}");
    assert!(
        !daemon
            .docker_log()
            .iter()
            .any(|line| line.starts_with("context use"))
    );
}

#[test]
fn service_points_an_existing_bocker_context_back_at_its_socket() {
    let daemon = Daemon::with_docker();
    daemon.set_docker_state(serde_json::json!({
        "contexts": {"bocker": "unix:///old/docker.sock"}
    }));
    let service = Service::start(&daemon, None);
    service.wait_for("docker context use bocker");
    assert_eq!(
        daemon.docker_state()["contexts"]["bocker"],
        engine_socket(&daemon).as_str()
    );
    assert!(
        daemon
            .docker_log()
            .iter()
            .any(|line| line.starts_with("context update bocker"))
    );
}

#[test]
fn service_gives_the_context_the_registered_buildkit_builder() {
    let daemon = Daemon::with_docker();
    daemon.set_docker_state(serde_json::json!({
        "builders": {"bocker": {"driver": "remote", "endpoint": "unix:///run/buildkitd.sock"}}
    }));
    let service = Service::start(&daemon, None);
    let log = service.wait_for("docker build uses Bocker's BuildKit.");
    // Created after the builder, which buildx allows; the builder of the
    // same name then serves docker build in that context.
    assert_eq!(
        daemon.docker_state()["contexts"]["bocker"],
        engine_socket(&daemon).as_str()
    );
    assert!(
        log.contains("In the Docker context bocker, docker build uses Bocker's BuildKit."),
        "{log}"
    );
}

#[test]
fn service_on_an_explicit_host_leaves_docker_contexts_alone() {
    let daemon = Daemon::with_docker();
    let socket = daemon.scene.path("elsewhere.sock");
    let service = Service::start(&daemon, Some(&format!("unix://{}", socket.display())));
    service.wait_for("serving the Docker Engine API");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(daemon.docker_log().is_empty(), "{:?}", daemon.docker_log());
}

#[test]
fn service_without_docker_still_serves() {
    let daemon = Daemon::new();
    let service = Service::start(&daemon, None);
    service.wait_for("serving the Docker Engine API");
    let socket = daemon.scene.path("run/bocker/docker.sock");
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());
}

// `bocker buildkit serve` starts BuildKit on demand: it listens on BuildKit's
// socket, starts buildkitd behind it on the first connection and relays.

struct Front {
    child: std::process::Child,
    log: PathBuf,
}

impl Front {
    fn spawn(daemon: &Daemon, args: &[&str], env: &[(&str, &str)]) -> Self {
        let log = daemon.scene.path("serve.log");
        let file = fs::File::create(&log).unwrap();
        let mut command = Command::new(&daemon.bocker);
        command
            .args(["buildkit", "serve"])
            .args(args)
            .env_clear()
            .env("HOME", daemon.scene.path("home"))
            .env("BOCKER_HOME", daemon.scene.path("store"))
            .env("PATH", daemon.scene.path("bin"))
            .env("XDG_RUNTIME_DIR", daemon.scene.path("run"))
            .env("STANDIN_RECORD", daemon.scene.path("record"))
            .stdin(std::process::Stdio::null())
            .stdout(file.try_clone().unwrap())
            .stderr(file);
        for (key, value) in env {
            command.env(key, value);
        }
        Front {
            child: command.spawn().unwrap(),
            log,
        }
    }

    fn start(daemon: &Daemon, args: &[&str], env: &[(&str, &str)]) -> Self {
        let front = Front::spawn(daemon, args, env);
        front.wait_for("BuildKit starts on demand at unix://");
        front
    }

    fn wait_for(&self, want: &str) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let log = fs::read_to_string(&self.log).unwrap_or_default();
            if log.contains(want) {
                return log;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no {want:?} in: {log}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn exited_within(&mut self, seconds: u64) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            if std::time::Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        if self.exited_within(10).is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Sends a line through `socket` and returns what came back.
fn exchange(socket: &Path, line: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    reply
}

fn starts(daemon: &Daemon) -> Vec<i32> {
    fs::read_to_string(daemon.scene.path("record.starts"))
        .unwrap_or_default()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}

#[test]
fn serve_starts_buildkitd_on_the_first_connection_and_relays() {
    let daemon = Daemon::new();
    let front = Front::start(&daemon, &[], &[]);
    let socket = daemon.socket();
    let log = front.wait_for("BuildKit starts on demand");
    assert!(
        log.contains(&format!(
            "bocker: BuildKit starts on demand at unix://{}",
            socket.display()
        )),
        "{log}"
    );
    assert!(
        starts(&daemon).is_empty(),
        "nothing started before a client"
    );

    assert_eq!(exchange(&socket, "hello"), "buildkitd heard: hello\n");
    let log = front.wait_for("started buildkitd (PID ");
    let backend = daemon.scene.path("store/buildkit/daemon.sock");
    let buildkitd = daemon.recorded("buildkitd");
    assert!(
        buildkitd.contains(&format!("unix://{}", backend.display())),
        "{buildkitd:?}"
    );
    assert!(
        buildkitd.contains(&"--rootless".to_string()),
        "{buildkitd:?}"
    );
    assert!(
        log.contains(&format!("unix://{}", backend.display())),
        "{log}"
    );

    assert_eq!(exchange(&socket, "again"), "buildkitd heard: again\n");
    assert_eq!(starts(&daemon).len(), 1, "one buildkitd for both clients");

    let info = text(&daemon.bocker(&["buildkit", "info"], &[]).stdout);
    assert!(
        info.contains(&format!(
            "BuildKit starts on demand at unix://{} (bocker buildkit serve, PID {})",
            socket.display(),
            front.child.id()
        )),
        "{info}"
    );
}

#[test]
fn serve_idle_timeout_stops_buildkitd_and_exits() {
    let daemon = Daemon::new();
    let mut front = Front::start(&daemon, &["--idle-timeout", "1s"], &[]);
    let socket = daemon.socket();
    assert_eq!(exchange(&socket, "hi"), "buildkitd heard: hi\n");
    let pid = starts(&daemon)[0];
    let status = front.exited_within(15).expect("serve exits when idle");
    assert!(status.success(), "{status}");
    let log = fs::read_to_string(&front.log).unwrap();
    assert!(
        log.contains("bocker: no BuildKit connections for 1s; stopped buildkitd and exiting"),
        "{log}"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(!alive(pid), "buildkitd stopped");
    assert!(!socket.exists(), "its own socket removed");
}

#[test]
fn serve_idle_timeout_must_be_a_duration() {
    let daemon = Daemon::new();
    let output = daemon.bocker(&["buildkit", "serve", "--idle-timeout", "soon"], &[]);
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr).contains("--idle-timeout must be a duration"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn serve_reports_a_failed_start_and_keeps_listening() {
    let daemon = Daemon::new();
    let mut front = Front::start(&daemon, &[], &[("STANDIN_FAIL", "1")]);
    let socket = daemon.socket();
    assert_eq!(exchange(&socket, "hi"), "", "the client is hung up on");
    let log = front.wait_for("could not start buildkitd");
    assert!(log.contains("no worker found"), "{log}");
    assert!(front.exited_within(0).is_none(), "still serving");
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());
}

#[test]
fn serve_stops_buildkitd_when_stopped() {
    let daemon = Daemon::new();
    let mut front = Front::start(&daemon, &[], &[]);
    assert_eq!(exchange(&daemon.socket(), "hi"), "buildkitd heard: hi\n");
    let pid = starts(&daemon)[0];
    unsafe { libc::kill(front.child.id() as i32, libc::SIGTERM) };
    let status = front.exited_within(20).expect("serve exits on SIGTERM");
    assert!(status.success(), "{status}");
    assert!(!alive(pid), "buildkitd stopped with it");
    assert!(!daemon.socket().exists());
}

#[test]
fn start_while_serve_listens_says_buildkit_starts_on_demand() {
    let daemon = Daemon::new();
    let front = Front::start(&daemon, &[], &[]);
    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "BuildKit starts on demand at unix://{} (bocker buildkit serve, PID {})",
            daemon.socket().display(),
            front.child.id()
        )),
        "{stdout}"
    );
    // Probes that connect and send nothing (start, info) start nothing.
    let info = daemon.bocker(&["buildkit", "info"], &[]);
    assert!(info.status.success());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        starts(&daemon).is_empty(),
        "start and info launched nothing"
    );
}

#[test]
fn start_with_the_buildkit_unit_installed_says_it_starts_on_demand() {
    let daemon = Daemon::new();
    let socket = daemon.socket();
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    // systemd's listener, waiting to start bocker buildkit serve.
    let systemd = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    systemd.set_nonblocking(true).unwrap();
    let units = daemon.scene.path("home/.config/systemd/user");
    fs::create_dir_all(&units).unwrap();
    fs::write(units.join("bocker-buildkit.socket"), "[Socket]\n").unwrap();

    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "BuildKit starts on demand at unix://{} (bocker-buildkit.socket)",
            socket.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("docker buildx was not found, so no builder was registered"),
        "registers the builder: {stdout}"
    );
    assert!(
        systemd.accept().is_err(),
        "start didn't connect, so systemd started nothing"
    );
    assert!(starts(&daemon).is_empty());
}

#[test]
fn start_while_systemd_activates_serve_reports_serve() {
    let found = Command::new("sh")
        .args(["-c", "command -v systemd-socket-activate"])
        .output()
        .unwrap();
    let activate = text(&found.stdout).trim().to_string();
    if activate.is_empty() {
        eprintln!("skipped: needs systemd-socket-activate");
        return;
    }
    let daemon = Daemon::new();
    let socket = daemon.socket();
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let mut command = Command::new(&activate);
    command.arg("-l").arg(&socket);
    for (key, value) in [
        ("HOME", daemon.scene.path("home")),
        ("BOCKER_HOME", daemon.scene.path("store")),
        ("PATH", daemon.scene.path("bin")),
        ("XDG_RUNTIME_DIR", daemon.scene.path("run")),
        ("STANDIN_RECORD", daemon.scene.path("record")),
    ] {
        command.arg("-E").arg(format!("{key}={}", value.display()));
    }
    let log = daemon.scene.path("serve.log");
    let file = fs::File::create(&log).unwrap();
    let child = command
        .arg(&daemon.bocker)
        .args(["buildkit", "serve"])
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .spawn()
        .unwrap();
    // systemd-socket-activate becomes serve on the first connection.
    let front = Front { child, log };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !socket.exists() {
        assert!(std::time::Instant::now() < deadline, "no socket");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let output = daemon.bocker(&["buildkit", "start"], &[]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "BuildKit starts on demand at unix://{} (bocker buildkit serve, PID {})",
            socket.display(),
            front.child.id()
        )),
        "{stdout}"
    );
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(starts(&daemon).is_empty(), "the probe launched nothing");
}

#[test]
fn serve_takes_a_socket_from_systemd() {
    use std::os::unix::io::AsRawFd;
    let daemon = Daemon::new();
    let socket = daemon.scene.path("activated.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let fd = listener.as_raw_fd();
    let log = daemon.scene.path("serve.log");
    let file = fs::File::create(&log).unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            r#"LISTEN_FDS=1 LISTEN_PID=$$ exec "$0" "$@""#,
            daemon.bocker.to_str().unwrap(),
            "buildkit",
            "serve",
            "--idle-timeout",
            "1s",
        ])
        .env_clear()
        .env("HOME", daemon.scene.path("home"))
        .env("BOCKER_HOME", daemon.scene.path("store"))
        .env("PATH", daemon.scene.path("bin"))
        .env("XDG_RUNTIME_DIR", daemon.scene.path("run"))
        .env("STANDIN_RECORD", daemon.scene.path("record"))
        .stdin(std::process::Stdio::null())
        .stdout(file.try_clone().unwrap())
        .stderr(file);
    unsafe {
        command.pre_exec(move || {
            if fd == 3 {
                libc::fcntl(3, libc::F_SETFD, 0);
            } else {
                libc::dup2(fd, 3);
            }
            Ok(())
        });
    }
    let child = command.spawn().unwrap();
    drop(listener);
    let mut front = Front { child, log };
    let text = front.wait_for("BuildKit starts on demand");
    assert!(
        text.contains(&format!(
            "bocker: BuildKit starts on demand at unix://{} (socket activation)",
            socket.display()
        )),
        "{text}"
    );
    assert!(!daemon.socket().exists(), "no socket of its own");
    assert_eq!(exchange(&socket, "hi"), "buildkitd heard: hi\n");
    let status = front.exited_within(15).expect("idle exit");
    assert!(status.success());
    assert!(socket.exists(), "systemd's socket stays");
}

#[test]
fn real_on_demand_buildkit_builds_into_bocker() {
    let Some(stack) = real_stack() else { return };
    let log = stack.path("serve.log");
    let file = fs::File::create(&log).unwrap();
    let mut command = Command::new(stack.app.join("bocker"));
    command
        .args(["buildkit", "serve", "--idle-timeout", "2s"])
        .stdin(std::process::Stdio::null())
        .stdout(file.try_clone().unwrap())
        .stderr(file);
    stack.env(&mut command);
    let mut serve = command.spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if text.contains("Registered the docker buildx builder bocker") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{text}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let ctx = stack.path("ctx");
    fs::write(ctx.join("hello.txt"), "hello on demand\n").unwrap();
    fs::write(
        ctx.join("Dockerfile"),
        "FROM scratch\nCOPY hello.txt /\nLABEL via=ondemand\n",
    )
    .unwrap();
    let built = stack.docker(&[
        "--context",
        "bocker",
        "build",
        "-t",
        "viaod:1",
        ctx.to_str().unwrap(),
    ]);
    let built_err = text(&built.stderr);
    assert!(
        built.status.success(),
        "{built_err}{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
    assert!(
        stack
            .bocker(&["image", "inspect", "viaod:1"])
            .status
            .success()
    );
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("started buildkitd (PID "), "{text}");
    // Idle for 2s after the build: buildkitd stops and serve exits.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while serve.try_wait().unwrap().is_none() {
        assert!(std::time::Instant::now() < deadline, "serve did not exit");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        fs::read_to_string(&log)
            .unwrap()
            .contains("stopped buildkitd and exiting")
    );
}

// BuildKit through the Bocker VM. In the guest, `buildkit serve -H
// vsock://:2376` (or `-H unix:///PATH`) serves BuildKit on demand there; on
// the host, `buildkit serve --forward ADDRESS` listens on BuildKit's usual
// socket (where the buildx builder `bocker` points) and relays each
// connection to the guest's. A "guest" on a Unix socket with its own store
// stands in, as in engine_vm.rs: vsock loopback doesn't connect here.

/// A guest `buildkit serve` on a Unix socket in its own scene.
fn guest_buildkit(guest: &Daemon) -> (Front, PathBuf) {
    let socket = guest.scene.path("guest/buildkitd.sock");
    let front = Front::start(guest, &["-H", &format!("unix://{}", socket.display())], &[]);
    (front, socket)
}

#[test]
fn serve_on_a_host_socket_serves_there_without_registering() {
    let daemon = Daemon::with_docker();
    let (front, socket) = guest_buildkit(&daemon);
    let log = front.wait_for("BuildKit starts on demand");
    assert!(
        log.contains(&format!(
            "bocker: BuildKit starts on demand at unix://{}",
            socket.display()
        )),
        "{log}"
    );
    assert_eq!(exchange(&socket, "hello"), "buildkitd heard: hello\n");
    std::thread::sleep(std::time::Duration::from_millis(300));
    // The guest's own setup: no buildx builder, as -H touches no context.
    assert!(daemon.docker_log().is_empty(), "{:?}", daemon.docker_log());
}

#[test]
fn serve_binds_vsock_in_the_guest() {
    let daemon = Daemon::new();
    let port = 30000 + std::process::id() % 20000;
    let front = Front::spawn(&daemon, &["-H", &format!("vsock://:{port}")], &[]);
    let log = front.wait_for("BuildKit starts on demand");
    assert!(
        log.contains(&format!(
            "bocker: BuildKit starts on demand on vsock port {port}"
        )),
        "{log}"
    );
}

#[test]
fn serve_refuses_a_bad_host() {
    let daemon = Daemon::new();
    let output = daemon.bocker(&["buildkit", "serve", "-H", "tcp://0.0.0.0:1234"], &[]);
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr)
            .contains("--host must be unix:///PATH or vsock://:PORT, not \"tcp://0.0.0.0:1234\""),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn serve_forward_relays_to_the_guest_buildkit_and_registers() {
    let guest = Daemon::new();
    let (_guest_front, guest_socket) = guest_buildkit(&guest);
    let host = Daemon::with_docker();
    let forward = format!("unix://{}", guest_socket.display());
    let front = Front::start(&host, &["--forward", &forward], &[]);
    let socket = host.socket();
    let log = front.wait_for("forwarded to");
    assert!(
        log.contains(&format!(
            "bocker: BuildKit starts on demand at unix://{}, forwarded to {forward}",
            socket.display()
        )),
        "{log}"
    );
    // The probe started nothing in the guest.
    assert!(starts(&guest).is_empty());
    assert_eq!(exchange(&socket, "via vm"), "buildkitd heard: via vm\n");
    assert_eq!(starts(&guest).len(), 1, "the guest's buildkitd answered");
    assert!(starts(&host).is_empty(), "no buildkitd on the host");
    front.wait_for("Registered the docker buildx builder bocker");
    assert_eq!(
        host.docker_state()["builders"]["bocker"]["endpoint"],
        format!("unix://{}", socket.display()).as_str()
    );
}

#[test]
fn serve_forward_refuses_a_guest_that_is_not_there() {
    let daemon = Daemon::new();
    let missing = daemon.scene.path("nowhere.sock");
    let output = daemon.bocker(
        &[
            "buildkit",
            "serve",
            "--forward",
            &format!("unix://{}", missing.display()),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "bocker: BuildKit at unix://{} doesn't answer",
            missing.display()
        )),
        "{stderr}"
    );
    assert!(!daemon.socket().exists(), "no socket for a missing guest");
}

#[test]
fn serve_forward_refuses_a_bad_address() {
    let daemon = Daemon::new();
    let output = daemon.bocker(&["buildkit", "serve", "--forward", "tcp://x:1"], &[]);
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr)
            .contains("--forward must be unix:///PATH or vsock://CID:PORT, not \"tcp://x:1\""),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn with_bocker_host_on_vsock_serve_forwards_to_the_guest_buildkit() {
    let daemon = Daemon::new();
    // Not sent through the bridge (that would dial port 1024): serve stays
    // on the host and dials the guest's BuildKit port, 2376.
    let output = daemon.bocker(&["buildkit", "serve"], &[("BOCKER_HOST", "vsock://3:1024")]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("bocker: BuildKit at vsock://3:2376 doesn't answer"),
        "{stderr}"
    );
}

#[test]
fn with_bocker_host_on_a_unix_socket_serve_needs_forward() {
    let daemon = Daemon::new();
    let output = daemon.bocker(
        &["buildkit", "serve"],
        &[("BOCKER_HOST", "unix:///tmp/agent.sock")],
    );
    assert_eq!(output.status.code(), Some(125));
    assert!(
        text(&output.stderr).contains(
            "BOCKER_HOST names a Unix socket, so name the guest's BuildKit with --forward unix:///PATH or vsock://CID:PORT"
        ),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn serve_forward_idle_timeout_exits() {
    let guest = Daemon::new();
    let (_guest_front, guest_socket) = guest_buildkit(&guest);
    let host = Daemon::new();
    let mut front = Front::start(
        &host,
        &[
            "--forward",
            &format!("unix://{}", guest_socket.display()),
            "--idle-timeout",
            "1s",
        ],
        &[],
    );
    assert_eq!(exchange(&host.socket(), "hi"), "buildkitd heard: hi\n");
    let status = front.exited_within(15).expect("serve exits when idle");
    assert!(status.success(), "{status}");
    let log = fs::read_to_string(&front.log).unwrap();
    assert!(
        log.contains("bocker: no BuildKit connections for 1s; exiting"),
        "{log}"
    );
    assert!(!host.socket().exists(), "its own socket removed");
}

#[test]
fn real_docker_build_through_the_vm_forwarders_lands_in_the_guest() {
    let Some(stack) = real_stack() else { return };
    // The stack's store, service and BuildKit play the guest; the host has
    // its own store and runtime directory and only forwards.
    let spawn = |args: &[&str], host: bool, log: &str| {
        let file = fs::File::create(stack.path(log)).unwrap();
        let mut command = Command::new(stack.app.join("bocker"));
        command
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(file.try_clone().unwrap())
            .stderr(file);
        stack.env(&mut command);
        if host {
            command
                .env("BOCKER_HOME", stack.path("host-store"))
                .env("XDG_RUNTIME_DIR", stack.path("host-run"));
        }
        command.spawn().unwrap()
    };
    let wait = |log: &str, want: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let text = fs::read_to_string(stack.path(log)).unwrap_or_default();
            if text.contains(want) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no {want:?} in {text}"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    fs::create_dir_all(stack.path("host-run")).unwrap();
    let guest_bk = stack.path("guest-bk.sock");
    let mut children = vec![spawn(
        &[
            "buildkit",
            "serve",
            "-H",
            &format!("unix://{}", guest_bk.display()),
        ],
        false,
        "guest-bk.log",
    )];
    wait("guest-bk.log", "BuildKit starts on demand");
    let guest_api = format!("unix://{}", stack.path("run/bocker/docker.sock").display());
    children.push(spawn(
        &["system", "service", "--forward", &guest_api],
        true,
        "host-api.log",
    ));
    wait("host-api.log", "docker context use bocker");
    children.push(spawn(
        &[
            "buildkit",
            "serve",
            "--forward",
            &format!("unix://{}", guest_bk.display()),
        ],
        true,
        "host-bk.log",
    ));
    wait("host-bk.log", "Registered the docker buildx builder bocker");
    let ctx = stack.path("ctx");
    fs::write(ctx.join("hello.txt"), "hello through the vm\n").unwrap();
    fs::write(ctx.join("Dockerfile"), "FROM scratch\nCOPY hello.txt /\n").unwrap();
    let built = stack.docker(&[
        "--context",
        "bocker",
        "build",
        "-t",
        "viavm:1",
        ctx.to_str().unwrap(),
    ]);
    let logs = || {
        ["guest-bk.log", "host-api.log", "host-bk.log"]
            .map(|log| fs::read_to_string(stack.path(log)).unwrap_or_default())
            .join("\n---\n")
    };
    assert!(built.status.success(), "{}{}", text(&built.stderr), logs());
    // Built by the guest's buildkitd, loaded into the guest's store.
    assert!(
        stack
            .bocker(&["image", "inspect", "viavm:1"])
            .status
            .success(),
        "{}",
        logs()
    );
    assert!(logs().contains("started buildkitd (PID "), "{}", logs());
    let mut host_inspect = Command::new(stack.app.join("bocker"));
    host_inspect.args(["image", "inspect", "viavm:1"]);
    stack.env(&mut host_inspect);
    host_inspect.env("BOCKER_HOME", stack.path("host-store"));
    assert!(
        !host_inspect.output().unwrap().status.success(),
        "not in the host's store"
    );
    for mut child in children {
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let _ = child.wait();
    }
}

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::copy(env!("CARGO_BIN_EXE_bocker"), root.path().join("bocker")).unwrap();
        let runtime = root.path().join("youki");
        fs::write(
            &runtime,
            r#"#!/bin/sh
set -eu
[ "$1" = "--root" ]
root=$2
shift 2
command=$1
shift
trace="$root/../trace"
case "$command" in
  state) /bin/cat "$root/$1/state" ;;
  delete)
    printf 'delete %s\n' "$1" >> "$trace"
    /bin/rm -rf "$root/$1" ;;
  kill)
    printf 'kill %s %s\n' "$1" "$2" >> "$trace"
    printf '{"status":"stopped"}\n' > "$root/$1/state" ;;
  run)
    detach=false
    for name in "$@"; do
      if [ "$name" = "--detach" ]; then detach=true; fi
    done
    printf 'run %s\n' "$name" >> "$trace"
    /bin/mkdir -p "$root/$name"
    printf '{"status":"running"}\n' > "$root/$name/state"
    if [ "$name" = "attached" ] && [ "$detach" = false ]; then
      while [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
        /bin/sleep 0.02
      done
    fi ;;
  *) exit 99 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(runtime, fs::Permissions::from_mode(0o700)).unwrap();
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

    fn home(&self) -> std::path::PathBuf {
        self.root.path().join("store")
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.root.path().join("bocker"));
        command
            .args(args)
            .env("BOCKER_HOME", self.home())
            .env("PATH", "/no-external-container-engine");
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

    fn trace(&self) -> String {
        fs::read_to_string(self.home().join("trace")).unwrap()
    }

    fn create(&self, name: &str, tty: bool) {
        let mut args = vec!["create", "--name", name];
        if tty {
            args.push("--tty");
        }
        args.push("fixture");
        self.ok(&args);
    }
}

#[test]
fn restart_starts_created_and_stopped_containers_and_replaces_running_processes() {
    let fixture = Fixture::new();
    fixture.create("service", false);
    assert_eq!(fixture.ok(&["restart", "service"]).trim(), "service");
    assert_eq!(fixture.trace(), "run service\n");

    fixture.ok(&["restart", "--time", "-1", "--signal", "SIGKILL", "service"]);
    assert_eq!(
        fixture.trace(),
        "run service\nkill service KILL\ndelete service\nrun service\n"
    );

    fixture.ok(&["stop", "service"]);
    fixture.ok(&["restart", "service"]);
    assert!(
        fixture
            .trace()
            .ends_with("kill service TERM\ndelete service\nrun service\n")
    );
    let state: serde_json::Value =
        serde_json::from_str(&fixture.ok(&["inspect", "service"])).unwrap();
    assert_eq!(state["state"]["status"], "running");
}

#[test]
fn restart_batches_report_bad_targets_and_leaves_unstartable_tty_running() {
    let fixture = Fixture::new();
    fixture.create("tty", true);
    fixture.ok(&["start", "--attach", "tty"]);
    fixture.create("service", false);
    let result = fixture.run(&["restart", "tty", "missing", "service"]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("TTY") && error.contains("missing"),
        "{error}"
    );
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "service");
    assert_eq!(fixture.trace(), "run tty\nrun service\n");
    assert!(fixture.home().join("runtime/tty/state").exists());
}

#[test]
fn restart_waits_for_the_attached_process_to_release_its_operation_lock() {
    let fixture = Fixture::new();
    fixture.create("attached", false);
    let mut prior = fixture
        .command(&["start", "--attach", "attached"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let state = fixture.home().join("runtime/attached/state");
    while !fs::read_to_string(&state).is_ok_and(|text| text.contains("running")) {
        if started.elapsed() >= Duration::from_secs(3) {
            let _ = prior.kill();
            let _ = prior.wait();
            panic!("attached runtime did not start");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let restart = fixture.run(&["restart", "--time", "1", "attached"]);
    if !restart.status.success() {
        let _ = prior.kill();
    }
    let _ = prior.wait().unwrap();
    assert!(
        restart.status.success(),
        "{}",
        String::from_utf8_lossy(&restart.stderr)
    );
    assert_eq!(
        fixture.trace(),
        "run attached\nkill attached TERM\ndelete attached\nrun attached\n"
    );
}

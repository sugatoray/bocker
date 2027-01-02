use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "lifecycle/compose.rs"]
mod compose;

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        // Keep the runtime fixture on the binary's filesystem. Copying the executable
        // concurrently with process launches can leave an inherited writer (ETXTBSY).
        let source = std::path::Path::new(env!("CARGO_BIN_EXE_bocker"));
        let root = tempfile::tempdir_in(source.parent().unwrap()).unwrap();
        fs::hard_link(source, root.path().join("bocker")).unwrap();
        let runtime = root.path().join("youki");
        fs::write(
            &runtime,
            r#"#!/bin/sh
set -eu
# In one step, so that nobody reads half a file.
set_state() {
  printf '{"status":"%s"}\n' "$2" > "$root/$1/state.$$"
  /bin/mv -f "$root/$1/state.$$" "$root/$1/state"
}
[ "$1" = "--root" ]
root=$2
shift 2
# The log of the runtime's messages.
if [ "$1" = "--log" ]; then shift 4; fi
command=$1
shift
trace="$root/../trace"
case "$command" in
  state)
    if [ "$1" = quick ] && [ ! -f "$root/$1/polled" ]; then
      : > "$root/$1/polled"
      /bin/sleep 0.4
    fi
    # NAME.removed says when another process removes the container, to force
    # the timing of a `--rm` that runs at the same moment.
    removed=$(/bin/cat "$root/../$1.removed" 2>/dev/null || true)
    case "$removed" in
      while-running)
        /bin/cat "$root/$1/state"
        /bin/rm -rf "$root/$1"
        /bin/mv "$root/../containers/$1" "$root/../removed-$1"
        exit 0 ;;
      before-read|during-read)
        if /bin/grep -q stopped "$root/$1/state" 2>/dev/null; then
          /bin/rm "$root/$1/state"
          if [ "$removed" = before-read ]; then
            /bin/rm -rf "$root/$1"
          else
            { /bin/sleep 0.2; /bin/rm -rf "$root/$1"; } >/dev/null 2>&1 &
          fi
        fi ;;
    esac
    /bin/cat "$root/$1/state" ;;
  pause|resume)
    echo "$command $1" >> "$trace"
    status=paused
    if [ "$command" = resume ]; then status=running; fi
    set_state "$1" "$status" ;;
  delete)
    printf 'delete %s\n' "$1" >> "$trace"
    /bin/rm -rf "$root/$1" ;;
  kill)
    printf 'kill %s %s\n' "$1" "$2" >> "$trace"
    # NAME.stubborn makes a container end only when it is killed.
    if [ -f "$root/../$1.stubborn" ] && [ "$2" != KILL ]; then exit 0; fi
    set_state "$1" stopped
    case "$(/bin/cat "$root/../$1.removed" 2>/dev/null || true)" in
      after-signal) /bin/rm -rf "$root/$1" ;;
      before-signal)
        /bin/rm -rf "$root/$1"
        echo "container $1 does not exist" >&2
        exit 1 ;;
    esac ;;
  run)
    detach=false
    next_pid=false
    next_bundle=false
    pid_file=
    bundle=
    for name in "$@"; do
      if [ "$next_pid" = true ]; then pid_file=$name; next_pid=false; fi
      if [ "$next_bundle" = true ]; then bundle=$name; next_bundle=false; fi
      if [ "$name" = "--pid-file" ]; then next_pid=true; fi
      if [ "$name" = "--bundle" ]; then next_bundle=true; fi
      if [ "$name" = "--detach" ]; then detach=true; fi
    done
    printf 'run %s\n' "$name" >> "$trace"
    # Fails as youki does when it can't set up the container's cgroup.
    if [ "$name" = "refused" ]; then echo 'failed to create cgroup' >&2; exit 1; fi
    /bin/mkdir -p "$root/$name"
    set_state "$name" running
    if [ "$name" = quick ]; then
      for i in 1 2 3 4 5 6 7 8 9 10; do
        if [ -f "$root/$name/polled" ]; then break; fi
        /bin/sleep 0.05
      done
      printf '%s' "$$" > "$pid_file"
      set_state "$name" stopped
      exit 23
    fi
    if [ "$name" = "resizer" ]; then
      exec 0<>"$BOCKER_TEST_PTS"
      printf '%s\n' "$$" > "$pid_file"
      while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
        /bin/sleep 0.02
      done
      exit 0
    fi
    # Like youki, join namespaces the spec names by path; the workload is
    # then a process inside them.
    joined=$(/usr/bin/python3 -c 'import json,sys
paths={n["type"]: n.get("path") for n in json.load(open(sys.argv[1]))["linux"]["namespaces"]}
print(paths.get("user") or "", paths.get("network") or "")' "$bundle/config.json")
    if [ -n "${joined% *}" ]; then
      /usr/bin/nsenter --preserve-credentials --user="${joined% *}" --net="${joined#* }" \
        /bin/sh -c 'if [ -n "$1" ]; then echo "$$" > "$1"; fi; exec /bin/sleep 1' sh "$pid_file" &
      workload=$!
      # The process ID counts only once the workload has joined them.
      while [ -n "$pid_file" ] && [ "$(/bin/cat "$pid_file" 2>/dev/null)" != "$workload" ] && kill -0 "$workload" 2>/dev/null; do
        /bin/sleep 0.01
      done
    elif [ -n "$pid_file" ]; then
      printf '%s\n' "$$" > "$pid_file"
    fi
    if [ "$name" = "splitter" ]; then
      echo out-before
      echo err-before >&2
      if IFS= read -r answer; then echo "out:$answer"; echo "err:$answer" >&2; fi
      set_state "$name" stopped
      exit 0
    fi
    if [ "$name" = "echoer" ]; then
      echo previous
      if IFS= read -r answer; then echo "received $answer"; fi
      set_state "$name" stopped
      exit 0
    fi
    if [ "$name" = "exits" ] && [ "$detach" = false ]; then
      /bin/sleep 0.15
      set_state "$name" stopped
      exit 37
    fi
    # NAME.output is what a container prints first.
    if [ -f "$root/../$name.output" ]; then /bin/cat "$root/../$name.output"; fi
    # A test sets how a container behaves: NAME.run-exit ends it at once with
    # that status, NAME.hold keeps it running until it is stopped.
    if [ -f "$root/../$name.run-exit" ]; then
      /bin/sleep 0.15
      set_state "$name" stopped
      exit "$(/bin/cat "$root/../$name.run-exit")"
    fi
    if { [ "$name" = "attached" ] || [ -f "$root/../$name.hold" ]; } && [ "$detach" = false ]; then
      while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
        /bin/sleep 0.02
      done
    fi ;;
  update)
    resources=
    next_resources=false
    for name in "$@"; do
      if [ "$next_resources" = true ]; then resources=$name; next_resources=false; fi
      if [ "$name" = "-r" ]; then next_resources=true; fi
    done
    printf 'update %s\n' "$name" >> "$trace"
    /bin/cp "$resources" "$root/$name/resources.json" ;;
  exec)
    process=
    next_process=false
    pid_file=
    next_pid=false
    for name in "$@"; do
      if [ "$next_pid" = true ]; then pid_file=$name; next_pid=false; fi
      if [ "$name" = "--pid-file" ]; then next_pid=true; fi
      if [ "$next_process" = true ]; then process=$name; next_process=false; fi
      if [ "$name" = "--process" ]; then next_process=true; fi
    done
    printf 'exec %s\n' "$name" >> "$trace"
    /bin/cp "$process" "$root/$name/probe.json"
    echo probe-output
    if [ -f "$root/../$name.probe-sleep" ]; then /bin/sleep 5; fi
    # A detached process that ends at once.
    if [ -n "$pid_file" ]; then /bin/true & echo "$!" > "$pid_file"; fi
    exit "$(/bin/cat "$root/../$name.probe-exit" 2>/dev/null || echo 0)" ;;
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

    /// Stops the network holder a networked test started.
    fn stop_holder(&self) {
        if !self.home().join("network/holder.sock").exists() {
            return;
        }
        let result = self.run(&["internal-network-request", r#"{"op":"status"}"#]);
        if let Ok(status) = serde_json::from_slice::<serde_json::Value>(&result.stdout)
            && let Some(pid) = status["pid"].as_i64()
        {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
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

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop_holder();
    }
}

#[test]
fn wait_reports_the_workload_exit_status_for_detached_and_attached_starts() {
    let fixture = Fixture::new();
    fixture.create("exits", false);
    fixture.ok(&["start", "exits"]);
    assert_eq!(fixture.ok(&["wait", "exits"]), "37\n");
    let status = fixture.run(&["start", "--attach", "exits"]).status;
    assert_eq!(status.code(), Some(37));
    assert_eq!(fixture.ok(&["wait", "exits"]), "37\n");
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
        serde_json::from_str::<serde_json::Value>(&fixture.ok(&["inspect", "service"])).unwrap()[0]
            .clone();
    assert_eq!(state["State"]["Status"], "running");
}

#[test]
fn restart_batches_restart_tty_and_report_bad_targets() {
    let fixture = Fixture::new();
    fixture.create("tty", true);
    fixture.ok(&["start", "--attach", "tty"]);
    fixture.create("service", false);
    let result = fixture.run(&["restart", "tty", "missing", "service"]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        !error.contains("TTY") && error.contains("missing"),
        "{error}"
    );
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        "tty\nservice"
    );
    assert_eq!(
        fixture.trace(),
        "run tty\nkill tty TERM\ndelete tty\nrun tty\nrun service\n"
    );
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

/// Appends one Docker-style multiplexed frame, as the detached monitor does.
fn append_output(path: &std::path::Path, stream: u8, text: &str) {
    use std::io::Write;
    let mut frame = vec![stream, 0, 0, 0];
    frame.extend_from_slice(&(text.len() as u32).to_be_bytes());
    frame.extend_from_slice(text.as_bytes());
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(&frame).unwrap();
}

#[test]
fn logs_replay_legacy_combined_output_before_new_frames() {
    let fixture = Fixture::new();
    fixture.create("service", false);
    let bundle = fixture.home().join("containers/service");
    fs::write(bundle.join("output.log"), "legacy\n").unwrap();
    fixture.ok(&["start", "service"]);
    append_output(&bundle.join("output.frames"), 2, "warning\n");
    append_output(&bundle.join("output.frames"), 1, "current\n");
    let logs = fixture.run(&["logs", "service"]);
    assert!(
        logs.status.success(),
        "{}",
        String::from_utf8_lossy(&logs.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&logs.stdout), "legacy\ncurrent\n");
    assert_eq!(String::from_utf8_lossy(&logs.stderr), "warning\n");
}

#[test]
fn log_follow_streams_new_output_then_exits_when_the_container_stops() {
    use std::{
        io::{BufRead, BufReader},
        sync::mpsc,
    };

    let fixture = Fixture::new();
    fixture.create("service", false);
    fixture.ok(&["start", "service"]);
    let path = fixture.home().join("containers/service/output.frames");
    append_output(&path, 1, "initial\n");
    assert_eq!(fixture.ok(&["logs", "service"]), "initial\n");

    let mut follower = fixture
        .command(&["logs", "--follow", "service"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut stdout = BufReader::new(follower.stdout.take().unwrap());
    thread::spawn(move || {
        loop {
            let mut line = String::new();
            if stdout.read_line(&mut line).unwrap() == 0 || sender.send(line).is_err() {
                break;
            }
        }
    });
    let timeout = Duration::from_secs(3);
    let first = receiver.recv_timeout(timeout);
    if first.is_err() {
        if first == Err(mpsc::RecvTimeoutError::Timeout) {
            let _ = follower.kill();
        }
        let output = follower.wait_with_output().unwrap();
        panic!(
            "follower emitted no initial output: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(first.unwrap(), "initial\n");

    append_output(&path, 1, "new line\n");
    assert_eq!(receiver.recv_timeout(timeout).unwrap(), "new line\n");
    append_output(&path, 1, "final line\n");
    fixture.ok(&["stop", "service"]);
    assert_eq!(receiver.recv_timeout(timeout).unwrap(), "final line\n");
    assert_eq!(
        receiver.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(follower.wait().unwrap().success());
    assert_eq!(
        fixture.ok(&["logs", "-f", "service"]),
        "initial\nnew line\nfinal line\n"
    );
}

#[test]
fn kill_defaults_to_sigkill_and_accepts_a_batch_with_bad_targets() {
    let fixture = Fixture::new();
    for name in ["first", "idle", "last"] {
        fixture.create(name, false);
    }
    fixture.ok(&["start", "first"]);
    fixture.ok(&["start", "last"]);
    let result = fixture.run(&["kill", "first", "missing", "idle", "last"]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("missing") && error.contains("idle"),
        "{error}"
    );
    assert_eq!(String::from_utf8_lossy(&result.stdout), "first\nlast\n");
    assert_eq!(
        fixture.trace(),
        "run first\nrun last\nkill first KILL\nkill last KILL\n"
    );
    let state: serde_json::Value =
        serde_json::from_str::<serde_json::Value>(&fixture.ok(&["inspect", "last"])).unwrap()[0]
            .clone();
    assert_eq!(state["State"]["Status"], "exited");
}

#[test]
fn kill_validates_and_normalizes_a_custom_signal() {
    let fixture = Fixture::new();
    fixture.create("service", false);
    fixture.ok(&["start", "service"]);
    let invalid = fixture.run(&["kill", "--signal", "no-signal", "service"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid signal"));
    assert_eq!(fixture.trace(), "run service\n");

    assert_eq!(
        fixture.ok(&["kill", "-s", "sigusr1", "service"]).trim(),
        "service"
    );
    assert_eq!(fixture.trace(), "run service\nkill service USR1\n");
}

#[test]
fn wait_does_not_hang_after_a_launch_fails_before_the_runtime_starts() {
    let fixture = Fixture::new();
    fixture.create("service", false);
    fs::create_dir(fixture.home().join("containers/service/output.frames")).unwrap();
    assert!(!fixture.run(&["start", "service"]).status.success());
    let mut waiting = fixture
        .command(&["wait", "service"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let began = Instant::now();
    while waiting.try_wait().unwrap().is_none() {
        if began.elapsed() >= Duration::from_secs(2) {
            let _ = waiting.kill();
            let _ = waiting.wait();
            panic!("wait did not return after a failed launch");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let result = waiting.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&result.stdout), "125\n");
}

#[test]
fn commit_restores_running_state_on_success_and_snapshot_failure() {
    let f = Fixture::new();
    f.create("app", false);
    f.ok(&["start", "app"]);
    f.ok(&["commit", "app"]);
    f.ok(&["commit", "--pause=false", "app"]);
    f.ok(&["commit", "--no-pause", "app"]);
    assert_eq!(f.trace(), "run app\npause app\nresume app\n");
    fs::write(f.home().join("containers/app/rootfs/.wh.bad"), b"x").unwrap();
    assert!(!f.run(&["commit", "app"]).status.success());
    assert_eq!(
        f.trace(),
        "run app\npause app\nresume app\npause app\nresume app\n"
    );
}

#[test]
fn pause_and_unpause_track_runtime_state_and_preserve_existing_pauses() {
    let f = Fixture::new();
    f.create("worker", false);
    assert!(!f.run(&["pause", "worker"]).status.success());
    f.ok(&["start", "worker"]);
    assert!(!f.run(&["unpause", "worker"]).status.success());
    assert_eq!(f.ok(&["container", "pause", "worker"]), "worker\n");
    assert!(!f.run(&["pause", "worker"]).status.success());
    assert!(ps_row(&f.ok(&["ps"]), "worker")["STATUS"].ends_with("(Paused)"));
    f.ok(&["commit", "worker"]);
    assert_eq!(f.trace(), "run worker\npause worker\n");
    assert_eq!(f.ok(&["unpause", "worker"]), "worker\n");
    assert_eq!(f.trace(), "run worker\npause worker\nresume worker\n");
}

#[test]
fn pause_batches_continue_after_missing_names_and_stop_thaws_a_paused_container() {
    let f = Fixture::new();
    for name in ["first", "second"] {
        f.create(name, false);
        f.ok(&["start", name]);
    }
    let result = f.run(&["pause", "first", "missing", "second"]);
    assert!(!result.status.success());
    assert_eq!(result.stdout, b"first\nsecond\n");
    assert!(String::from_utf8_lossy(&result.stderr).contains("missing"));
    f.ok(&["container", "unpause", "second"]);
    f.ok(&["stop", "first"]);
    assert!(
        f.trace()
            .ends_with("resume second\nresume first\nkill first TERM\n")
    );
}

#[test]
fn env_files_preserve_literal_values_and_cli_precedence() {
    let f = Fixture::new();
    let first = f.root.path().join("one.env");
    let second = f.root.path().join("two.env");
    fs::write(&first,"\u{feff}  # comment\r\n  A= x # literal  \r\nB=\"literal\"\nPRESENT\nEMPTY=\nKEY=first\nOTHER=first\n").unwrap();
    fs::write(&second, "KEY=second\nOTHER=last\n").unwrap();
    let result = f
        .command(&[
            "create",
            "--name",
            "envtest",
            "-e",
            "KEY=cli",
            "--env-file",
            first.to_str().unwrap(),
            "--env-file",
            second.to_str().unwrap(),
            "-e",
            "CLI_PASS",
            "-e",
            "HOME",
            "fixture",
        ])
        .env("PRESENT", "passed")
        .env("CLI_PASS", "explicit")
        .env_remove("HOME")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let inspect: serde_json::Value =
        serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", "envtest"])).unwrap()[0]
            .clone();
    let vars = inspect["Config"]["Env"].as_array().unwrap();
    for expected in [
        "A= x # literal  ",
        "B=\"literal\"",
        "PRESENT=passed",
        "EMPTY=",
        "KEY=cli",
        "OTHER=last",
        "CLI_PASS=explicit",
    ] {
        assert!(vars.iter().any(|v| v == expected), "{vars:?}");
    }
    assert!(
        !vars
            .iter()
            .any(|v| v.as_str().unwrap().starts_with("HOME="))
    );
}

#[test]
fn env_files_fail_before_container_registration_without_echoing_values() {
    let f = Fixture::new();
    let path = f.root.path().join("bad.env");
    fs::write(&path, "VALID=1\nNOT VALID=hidden-value\n").unwrap();
    for operation in ["create", "run"] {
        let result = f.run(&[
            operation,
            "--name",
            "bad",
            "--env-file",
            path.to_str().unwrap(),
            "fixture",
        ]);
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(
            message.contains("bad.env:2") && !message.contains("hidden-value"),
            "{message}"
        );
        assert!(!f.home().join("containers/bad").exists());
    }
}

#[test]
fn labels_merge_with_image_and_file_defaults_and_survive_commit() {
    let f = Fixture::new();
    fs::write(
        f.root.path().join("context/Dockerfile"),
        "FROM scratch\nLABEL base=kept source=image\nCMD [\"true\"]\n",
    )
    .unwrap();
    f.ok(&[
        "build",
        "-t",
        "labeled",
        f.root.path().join("context").to_str().unwrap(),
    ]);
    let path = f.root.path().join("labels");
    fs::write(&path, "# release\nsource=file\nflag\nversion=1=2\n").unwrap();
    f.ok(&[
        "create",
        "--name",
        "app",
        "-l",
        "source=cli",
        "--label-file",
        path.to_str().unwrap(),
        "--label",
        "empty",
        "labeled",
    ]);
    let info: serde_json::Value =
        serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", "app"])).unwrap()[0].clone();
    let expected = serde_json::json!({"base":"kept","source":"cli","version":"1=2","empty":""});
    assert_eq!(info["Config"]["Labels"], expected);
    f.ok(&["commit", "app", "result"]);
    let result: serde_json::Value =
        serde_json::from_str(&f.ok(&["image", "inspect", "result"])).unwrap();
    assert_eq!(result[0]["Config"]["Labels"], expected);
    let original: serde_json::Value =
        serde_json::from_str(&f.ok(&["image", "inspect", "labeled"])).unwrap();
    assert_eq!(original[0]["Config"]["Labels"]["source"], "image");
}

#[test]
fn label_errors_do_not_leave_a_container() {
    let f = Fixture::new();
    let result = f.run(&["run", "--name", "invalid", "-l", "=missing", "fixture"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid label"));
    assert!(!f.home().join("containers/invalid").exists());
}

#[test]
fn container_prune_filters_stopped_and_created_containers_and_protects_live_ones() {
    let f = Fixture::new();
    for name in ["running", "paused", "stopped", "unused", "protected"] {
        f.ok(&[
            "create",
            "--name",
            name,
            "-l",
            "scope=dev",
            "-l",
            &format!("role={name}"),
            "fixture",
        ]);
    }
    f.create("other", false);
    for name in ["running", "paused", "stopped"] {
        f.ok(&["start", name]);
    }
    f.ok(&["pause", "paused"]);
    f.ok(&["stop", "stopped"]);
    let removed = ["stopped", "unused"].map(|name| identity(&f, name));
    let output = f.ok(&[
        "container",
        "prune",
        "-f",
        "--filter",
        "label=scope=dev",
        "--filter",
        "label!=role=protected",
    ]);
    assert!(output.contains("Deleted Containers:") && output.contains("Total reclaimed space:"));
    for (name, id) in ["stopped", "unused"].into_iter().zip(removed) {
        assert!(output.lines().any(|line| line == id));
        assert!(!f.home().join("containers").join(name).exists());
    }
    for name in ["running", "paused", "protected", "other"] {
        f.ok(&["inspect", name]);
    }
    assert!(f.trace().contains("delete stopped"));
    f.ok(&["image", "inspect", "fixture"]);
}

#[test]
fn image_removal_never_takes_an_image_a_running_container_uses() {
    let f = Fixture::new();
    f.create("box", false);
    f.ok(&["start", "box"]);
    let short_image = f.ok(&["images", "-q"]).trim().to_owned();
    let refusal = format!(
        "conflict: unable to delete {short_image} (cannot be forced) - image is being used by running container {}",
        &identity(&f, "box")[..12]
    );
    let refused = |args: &[&str]| {
        let result = f.run(args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains(&refusal), "{args:?}: {error}");
        f.ok(&["image", "inspect", "fixture"]);
    };
    refused(&["rmi", "fixture"]);
    refused(&["rmi", "--force", "fixture"]);
    let platform = [
        "image",
        "inspect",
        "-f",
        "{{.Os}}/{{.Architecture}}",
        "fixture",
    ];
    let platform = f.ok(&platform).trim().to_owned();
    refused(&["rmi", "--force", "--platform", &platform, "fixture"]);
    f.ok(&["pause", "box"]);
    refused(&["image", "rm", "-f", &short_image]);
    f.ok(&["unpause", "box"]);

    // Another tag can still go, as it doesn't take the image.
    f.ok(&["tag", "fixture", "copy"]);
    f.ok(&["rmi", "copy"]);

    f.ok(&["stop", "box"]);
    let result = f.run(&["rmi", "fixture"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("(must force)"));
    f.ok(&["rmi", "-f", "fixture"]);
    assert!(!f.run(&["image", "inspect", "fixture"]).status.success());
}

#[test]
fn container_prune_requires_confirmation_and_valid_filters_before_removing_anything() {
    let f = Fixture::new();
    f.create("box", false);
    let prompt = f.ok(&["container", "prune"]);
    let id = identity(&f, "box");
    assert!(prompt.contains("[y/N]"));
    assert!(
        !f.run(&["container", "prune", "-f", "--filter", "until=nope"])
            .status
            .success()
    );
    assert!(
        !f.run(&["container", "prune", "-f", "--filter", "name=box"])
            .status
            .success()
    );
    f.ok(&["container", "prune", "-f", "--filter", "until=1h"]);
    f.ok(&["inspect", "box"]);
    let output = f.ok(&[
        "container",
        "prune",
        "--force",
        "--filter",
        "until=2100-01-01",
    ]);
    assert!(output.lines().any(|line| line == id));
    assert!(!f.home().join("containers/box").exists());
}

fn identity(f: &Fixture, name: &str) -> String {
    let info: serde_json::Value =
        serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", name])).unwrap()[0].clone();
    let id = info["Id"].as_str().expect("persistent container ID");
    assert_eq!(id.len(), 64);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    id.to_owned()
}

#[test]
fn identity_supports_full_and_short_ids_across_operations() {
    let f = Fixture::new();
    f.create("box", false);
    let id = identity(&f, "box");
    let short = &id[..12];
    assert_eq!(identity(&f, short), id);
    f.ok(&["start", &id]);
    assert!(f.ok(&["ps"]).contains(short));
    f.ok(&["pause", short]);
    f.ok(&["unpause", &id]);
    f.ok(&["commit", short, "backup"]);
    f.ok(&["kill", short]);
    f.ok(&["wait", &id]);
    f.ok(&["rm", short]);
    assert!(!f.run(&["inspect", "box"]).status.success());
    f.create("box", false);
    assert_ne!(identity(&f, "box"), id);
}

#[test]
fn identity_is_stable_for_legacy_records_and_rejects_ambiguous_prefixes() {
    let f = Fixture::new();
    f.create("legacy", false);
    let file = f.home().join("containers/legacy/container.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("id");
    fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
    let id = identity(&f, "legacy");
    assert_eq!(identity(&f, &id), id);
    f.create("second", false);
    let second = f.home().join("containers/second/container.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&second).unwrap()).unwrap();
    data["id"] = serde_json::json!(format!("{}{}", &id[..12], "a".repeat(52)));
    fs::write(second, serde_json::to_vec(&data).unwrap()).unwrap();
    let result = f.run(&["rm", &id[..12]]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("ambiguous"));
    assert_eq!(identity(&f, &id), id);
}

#[test]
fn rename_keeps_running_identity_and_releases_the_old_name() {
    let f = Fixture::new();
    f.create("old", false);
    let id = identity(&f, "old");
    f.ok(&["start", "old"]);
    assert_eq!(f.ok(&["container", "rename", &id[..12], "current"]), "");
    assert_eq!(identity(&f, "current"), id);
    assert!(!f.run(&["inspect", "old"]).status.success());
    f.create("old", false);
    let replacement = identity(&f, "old");
    assert_ne!(replacement, id);
    f.ok(&["start", "old"]);
    f.ok(&["pause", "current"]);
    let ps = f.ok(&["ps"]);
    assert!(
        ps_row(&ps, "current")["STATUS"].ends_with("(Paused)")
            && ps_row(&ps, "old")["STATUS"].starts_with("Up "),
        "{ps}"
    );
    f.ok(&["stop", "old"]);
    f.ok(&["container", "prune", "-f"]);
    assert!(!f.run(&["inspect", &replacement]).status.success());
    assert_eq!(identity(&f, "current"), id);
    f.ok(&["stop", "current"]);
    f.ok(&["rename", "current", "final"]);
    f.ok(&["start", "final"]);
    assert_eq!(identity(&f, "final"), id);
    f.ok(&["kill", "final"]);
    f.ok(&["rm", &id]);
}

#[test]
fn rename_validates_targets_and_preserves_legacy_ids() {
    let f = Fixture::new();
    f.create("legacy", false);
    f.create("taken", false);
    let file = f.home().join("containers/legacy/container.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("id");
    fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
    let original = identity(&f, "legacy");
    for invalid in ["taken", "../escape", "legacy", ""] {
        assert!(!f.run(&["rename", "legacy", invalid]).status.success());
        assert_eq!(identity(&f, "legacy"), original);
    }
    f.ok(&["rename", "legacy", "fresh"]);
    assert_eq!(identity(&f, "fresh"), original);
    assert!(
        !f.run(&["create", "--name", "fresh", "fixture"])
            .status
            .success()
    );
    f.ok(&["rename", "fresh", "legacy"]);
    assert_eq!(identity(&f, "legacy"), original);
}

#[test]
fn rename_during_auto_remove_does_not_delete_the_replacement() {
    let f = Fixture::new();
    let mut child = f
        .command(&["run", "--rm", "--name", "attached", "fixture"])
        .spawn()
        .unwrap();
    let state = f.home().join("runtime/attached/state");
    let start = Instant::now();
    while !state.exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    }
    let result = f.run(&["rename", "attached", "moved"]);
    if !result.status.success() {
        f.ok(&["stop", "attached"]);
        child.wait().unwrap();
        panic!("rename failed: {}", String::from_utf8_lossy(&result.stderr));
    }
    f.create("attached", false);
    let replacement = identity(&f, "attached");
    f.ok(&["stop", "moved"]);
    assert!(child.wait().unwrap().success());
    assert_eq!(identity(&f, "attached"), replacement);
    assert!(!f.run(&["inspect", "moved"]).status.success());
}

#[test]
fn container_prune_reports_writable_bytes_once_and_full_ids() {
    let f = Fixture::new();
    f.create("source", false);
    let id = identity(&f, "source");
    let root = f.home().join("containers/source/rootfs");
    fs::write(root.join("changed"), b"abcde").unwrap();
    fs::hard_link(root.join("changed"), root.join("hard")).unwrap();
    fs::remove_file(root.join("payload")).unwrap();
    f.ok(&["rename", "source", "renamed"]);
    assert_eq!(
        f.ok(&["container", "prune", "-f"]),
        format!("Deleted Containers:\n{id}\n\nTotal reclaimed space: 5B\n")
    );
    f.create("unchanged", false);
    assert!(
        f.ok(&["container", "prune", "-f"])
            .ends_with("Total reclaimed space: 0B\n")
    );
}

#[test]
fn container_prune_handles_a_missing_base_without_inventing_a_size() {
    let f = Fixture::new();
    f.create("legacy", false);
    fs::write(f.home().join("images.json"), br#"{"tags":{},"images":{}}"#).unwrap();
    let output = f.ok(&["container", "prune", "-f"]);
    assert!(
        output.contains("Total reclaimed space: unknown"),
        "{output}"
    );
    assert!(!f.home().join("containers/legacy").exists());
}

/// Checks that every row of a table starts a cell under each heading, and that
/// no tabs are left to a terminal's tab stops.
fn assert_aligned(table: &str, headings: &[&str]) {
    assert!(!table.contains('\t'), "{table}");
    let mut lines = table.lines();
    let header = lines.next().unwrap();
    for heading in headings {
        let at = header
            .find(heading)
            .unwrap_or_else(|| panic!("no {heading}: {table}"));
        for row in lines.clone().map(|row| row.chars().collect::<Vec<_>>()) {
            // An empty last cell ends the row early.
            if let Some(first) = row.get(at) {
                assert!(*first != ' ', "{heading} is empty or shifted: {table}");
                assert!(
                    at == 0 || row[at - 1] == ' ',
                    "{heading} is shifted: {table}"
                );
            }
        }
    }
}

#[test]
fn top_lists_only_workload_processes_with_selected_columns_and_aliases() {
    let f = Fixture::new();
    f.create("worker", false);
    let state = f.home().join("runtime/worker");
    fs::create_dir_all(&state).unwrap();
    let mut process = Command::new("/bin/sh")
        .args(["-c", "sleep 15 & echo $!; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(process.stdout.take().unwrap()),
        &mut child,
    )
    .unwrap();
    fs::write(
        state.join("state"),
        serde_json::json!({"status":"running","pid":process.id()}).to_string(),
    )
    .unwrap();
    let id = identity(&f, "worker");
    let output = f.run(&["container", "top", &id[..12], "-eo", "pid,ppid,comm"]);
    let default = f.run(&["top", "worker"]);
    let invalid = f.run(&["top", "worker", "-o", "invalid"]);
    let _ = Command::new("/bin/kill")
        .args(["-TERM", child.trim()])
        .status();
    process.wait().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = String::from_utf8(output.stdout).unwrap();
    assert_aligned(&table, &["PID", "PPID", "COMMAND"]);
    let lines: Vec<Vec<_>> = table
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    assert_eq!(lines.len(), 3, "{table}");
    assert_eq!(lines[0], ["PID", "PPID", "COMMAND"]);
    assert!(
        lines
            .iter()
            .any(|r| r[0] == child.trim() && r[1] == process.id().to_string() && r[2] == "sleep"),
        "{table}"
    );
    let table = String::from_utf8(default.stdout).unwrap();
    assert_eq!(
        table
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["UID", "PID", "PPID", "C", "STIME", "TTY", "TIME", "CMD"]
    );
    assert!(table.contains("sleep 15"));
    assert_aligned(&table, &["UID", "PPID", "STIME", "TTY", "CMD"]);
    assert!(!invalid.status.success());
}

#[test]
fn top_rejects_inactive_containers_and_missing_runtime_pids() {
    let f = Fixture::new();
    f.create("idle", false);
    let output = f.run(&["top", "idle"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not running"));
    f.ok(&["start", "idle"]);
    let output = f.run(&["top", "idle"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("PID"));
}

#[test]
fn batch_start_stop_and_remove_continue_after_individual_failures() {
    let f = Fixture::new();
    for name in ["one", "two"] {
        f.create(name, false);
    }
    let id = identity(&f, "two");
    for command in ["start", "stop", "rm"] {
        let result = f.run(&[command, "one", "missing", &id[..12]]);
        assert!(!result.status.success());
        assert_eq!(result.stdout, format!("one\n{}\n", &id[..12]).as_bytes());
        assert!(String::from_utf8_lossy(&result.stderr).contains("missing"));
    }
    assert_eq!(
        f.trace(),
        "run one\nrun two\nkill one TERM\nkill two TERM\ndelete one\ndelete two\n"
    );
}

#[test]
fn batch_aliases_validate_before_start_and_support_force_removal() {
    let f = Fixture::new();
    for name in ["one", "two"] {
        f.create(name, false);
    }
    let error = f.run(&["start", "-a", "one", "two"]);
    assert!(!error.status.success());
    assert!(!f.home().join("trace").exists());
    assert_eq!(f.ok(&["container", "start", "one", "two"]), "one\ntwo\n");
    assert!(
        !f.run(&["container", "stop", "--timeout", "-2", "one", "two"])
            .status
            .success()
    );
    assert_eq!(
        f.ok(&[
            "container",
            "stop",
            "--signal",
            "INT",
            "--timeout",
            "-1",
            "one",
            "two"
        ]),
        "one\ntwo\n"
    );
    f.ok(&["start", "one"]);
    assert_eq!(
        f.ok(&["container", "rm", "--force", "one", "two"]),
        "one\ntwo\n"
    );
    assert!(f.trace().contains("kill one INT\nkill two INT"));
    assert!(f.trace().contains("kill one KILL"));
    assert!(!f.run(&["inspect", "one"]).status.success());
}

#[test]
fn batch_force_removal_waits_for_attached_runtime_to_exit() {
    let f = Fixture::new();
    f.create("attached", false);
    let mut child = f.command(&["start", "-a", "attached"]).spawn().unwrap();
    let state = f.home().join("runtime/attached/state");
    let start = Instant::now();
    while !state.exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    }
    let result = f.run(&["rm", "-f", "attached"]);
    child.wait().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!f.home().join("containers/attached").exists());
}

#[test]
fn stop_defaults_follow_image_container_and_command_precedence() {
    let f = Fixture::new();
    f.create("base", false);
    f.ok(&["commit", "-c", "STOPSIGNAL SIGINT", "base", "configured"]);
    f.ok(&["create", "--name", "inherited", "configured"]);
    f.ok(&["start", "inherited"]);
    f.ok(&["stop", "inherited"]);
    assert!(f.trace().ends_with("kill inherited INT\n"), "{}", f.trace());
    f.ok(&[
        "create",
        "--name",
        "override",
        "--stop-signal",
        "SIGUSR1",
        "--stop-timeout",
        "-1",
        "configured",
    ]);
    f.ok(&["start", "override"]);
    f.ok(&["restart", "override"]);
    assert!(f.trace().contains("kill override USR1"));
    f.ok(&["stop", "--signal", "SIGQUIT", "override"]);
    assert!(f.trace().ends_with("kill override QUIT\n"));
    f.ok(&["commit", "override", "preserved"]);
    let image: serde_json::Value =
        serde_json::from_str(&f.ok(&["image", "inspect", "preserved"])).unwrap();
    assert_eq!(image[0]["Config"]["StopSignal"], "SIGUSR1");
}

#[test]
fn stop_defaults_reject_invalid_settings_and_support_dockerfile_stopsignal() {
    let f = Fixture::new();
    fs::write(
        f.root.path().join("context/Dockerfile"),
        "FROM scratch\nSTOPSIGNAL SIGQUIT\nCMD [\"true\"]\n",
    )
    .unwrap();
    f.ok(&[
        "build",
        "-t",
        "custom",
        f.root.path().join("context").to_str().unwrap(),
    ]);
    f.ok(&[
        "run",
        "-d",
        "--name",
        "job",
        "--stop-timeout",
        "0",
        "custom",
    ]);
    f.ok(&["stop", "job"]);
    assert!(f.trace().ends_with("kill job QUIT\n"));
    for (flag, value) in [("--stop-timeout", "-2"), ("--stop-signal", "unknown")] {
        assert!(
            !f.run(&["create", "--name", "bad", flag, value, "fixture"])
                .status
                .success()
        );
        assert!(!f.home().join("containers/bad").exists());
    }
}

#[test]
fn stats_inactive_all_and_explicit_container_output() {
    let f = Fixture::new();
    f.create("idle", false);
    let id = identity(&f, "idle");
    let row: serde_json::Value =
        serde_json::from_str(&f.ok(&["stats", "--no-stream", "--format", "json", &id])).unwrap();
    assert_eq!(
        row,
        serde_json::json!({"BlockIO":"0B / 0B","CPUPerc":"0.00%","Container":id,"ID":&id[..12],"MemPerc":"0.00%","MemUsage":"0B / 0B","Name":"idle","NetIO":"0B / 0B","PIDs":"0"})
    );
    assert!(
        f.ok(&["stats", "--no-stream", "--format", "json"])
            .is_empty()
    );
    assert_eq!(
        f.ok(&[
            "container",
            "stats",
            "-a",
            "--no-stream",
            "--no-trunc",
            "--format",
            "{{.ID}} {{.Name}}"
        ])
        .trim(),
        format!("{id} idle")
    );
    assert!(
        f.ok(&["stats", "--no-stream", "-a"])
            .contains("MEM USAGE / LIMIT")
    );
    assert!(!f.run(&["stats", "--no-stream", "missing"]).status.success());
}

#[test]
fn stats_counts_only_workload_threads_and_avoids_host_network() {
    let f = Fixture::new();
    f.create("worker", false);
    let state = f.home().join("runtime/worker");
    fs::create_dir_all(&state).unwrap();
    let mut child = Command::new("/bin/sleep").arg("20").spawn().unwrap();
    fs::write(
        state.join("state"),
        serde_json::json!({"status":"running","pid":child.id()}).to_string(),
    )
    .unwrap();
    let output = f.run(&["stats", "--no-stream", "--format", "json", "worker"]);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["PIDs"], "1");
    assert_eq!(row["NetIO"], "0B / 0B");
    assert!(!row["MemUsage"].as_str().unwrap().starts_with("0B"));
    assert_eq!(row["Container"], "worker");
}

#[test]
fn container_aliases_list_and_signal_multiple_workloads() {
    let f = Fixture::new();
    for name in ["first", "last"] {
        f.create(name, false);
    }
    f.ok(&["start", "first", "last"]);
    // Without the ages, which can change between the two calls.
    let list = ["-a", "--format", "{{.ID}} {{.Names}} {{.State}}"];
    assert_eq!(
        f.ok(&[&["container", "ls"], &list[..]].concat()),
        f.ok(&[&["ps"], &list[..]].concat())
    );
    assert_eq!(
        f.ok(&["container", "kill", "-s", "SIGTERM", "first", "last"]),
        "first\nlast\n"
    );
    assert!(f.trace().contains("kill first TERM\nkill last TERM"));
}

#[test]
fn wait_batch_prints_valid_results_after_failures() {
    let f = Fixture::new();
    f.create("exits", false);
    f.ok(&["start", "exits"]);
    for args in [
        vec!["wait", "missing", "exits"],
        vec!["container", "wait", "missing", "exits"],
    ] {
        let output = f.run(&args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("missing"));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "37\n");
    }
}

#[test]
fn attach_forwards_input_to_detached_interactive_runs_without_old_logs() {
    use std::io::Write;
    let f = Fixture::new();
    f.ok(&["run", "-di", "--name", "echoer", "fixture"]);
    assert_eq!(f.ok(&["logs", "echoer"]), "previous\n");
    let mut client = f
        .command(&["container", "attach", "echoer"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = writeln!(client.stdin.take().unwrap(), "hello");
    let deadline = Instant::now() + Duration::from_secs(4);
    while client.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if client.try_wait().unwrap().is_none() {
        let _ = client.kill();
    }
    let output = client.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "received hello\n");
    assert_eq!(f.ok(&["logs", "echoer"]), "previous\nreceived hello\n");
}

#[test]
fn attach_refuses_inactive_containers() {
    let f = Fixture::new();
    f.create("idle", false);
    let output = f.run(&["attach", "--no-stdin", "idle"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not running"));
}

#[test]
fn attach_no_stdin_proxies_interrupt_to_running_workload() {
    let f = Fixture::new();
    f.create("attached", false);
    f.ok(&["start", "attached"]);
    let mut client = f
        .command(&["attach", "--no-stdin", "attached"])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.try_wait().unwrap().is_none() && Instant::now() < deadline {
        let status =
            fs::read_to_string(format!("/proc/{}/status", client.id())).unwrap_or_default();
        if status
            .lines()
            .filter_map(|line| line.strip_prefix("SigCgt:"))
            .any(|mask| u64::from_str_radix(mask.trim(), 16).unwrap() & 2 != 0)
        {
            unsafe {
                libc::kill(client.id() as i32, libc::SIGINT);
            }
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    while client.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if client.try_wait().unwrap().is_none() {
        let _ = client.kill();
    }
    let result = client.wait().unwrap();
    let trace = f.trace();
    if !trace.contains("kill attached INT") {
        let _ = f.run(&["kill", "attached"]);
    }
    assert!(
        result.success() && trace.contains("kill attached INT"),
        "{trace}"
    );
}

#[test]
fn detached_tty_keeps_interactive_input_on_restart_and_start() {
    use std::os::unix::fs::FileTypeExt;
    let f = Fixture::new();
    f.ok(&["run", "-dit", "--name", "shell", "fixture"]);
    f.ok(&["create", "-it", "--name", "saved", "fixture"]);
    f.ok(&["start", "saved"]);
    for name in ["shell", "saved"] {
        let bundle = f.home().join("containers").join(name);
        let input = || {
            let id = fs::read_to_string(bundle.join("current-execution")).unwrap();
            let fifo = bundle.join("executions").join(id).join("stdin");
            assert!(fifo.metadata().unwrap().file_type().is_fifo());
            fifo
        };
        let old = input();
        f.ok(&["restart", name]);
        assert_ne!(input(), old);
        f.ok(&["stop", name]);
    }
}

fn attach_input(f: &Fixture, args: &[&str], bytes: &[u8]) -> Output {
    use std::io::Write;
    let mut child = f
        .command(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(bytes);
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(15));
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    child.wait_with_output().unwrap()
}

#[test]
fn attach_detach_keys_keep_stdin_available_for_next_client() {
    let f = Fixture::new();
    f.ok(&["run", "-dit", "--name", "echoer", "fixture"]);
    let first = attach_input(&f, &["attach", "echoer"], b"first-\x10\x11ignored");
    let second = attach_input(
        &f,
        &["container", "attach", "--detach-keys", "x,x,y", "echoer"],
        b"xxxyignored",
    );
    let last = attach_input(&f, &["attach", "echoer"], b"-end\n");
    for detached in [first, second] {
        assert_eq!(detached.status.code(), Some(1));
        assert_eq!(detached.stderr, b"read escape sequence\n");
    }
    assert_eq!(last.stdout, b"received first-x-end\n");
}

#[test]
fn attach_detach_keys_validate_and_preserve_non_terminal_bytes() {
    let f = Fixture::new();
    f.ok(&["run", "-di", "--name", "echoer", "fixture"]);
    let bad = attach_input(&f, &["attach", "--detach-keys", "ctrl-blah", "echoer"], b"");
    let last = attach_input(&f, &["attach", "echoer"], b"\x10\x11\n");
    assert_eq!(last.stdout, b"received \x10\x11\n");
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("invalid detach key"));
}

#[test]
fn attach_detach_keys_restore_client_terminal() {
    use std::{
        io::Write,
        os::fd::{AsRawFd, FromRawFd},
    };
    let f = Fixture::new();
    f.ok(&["run", "-dit", "--name", "echoer", "fixture"]);
    let (mut master, mut slave) = (-1, -1);
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        },
        0
    );
    let mut master = unsafe { fs::File::from_raw_fd(master) };
    let slave = unsafe { fs::File::from_raw_fd(slave) };
    let flags = || {
        let mut attr = std::mem::MaybeUninit::uninit();
        assert_eq!(
            unsafe { libc::tcgetattr(slave.as_raw_fd(), attr.as_mut_ptr()) },
            0
        );
        unsafe { attr.assume_init().c_lflag }
    };
    let original = flags();
    let mut child = f
        .command(&["attach", "echoer"])
        .stdin(slave.try_clone().unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while flags() & libc::ICANON != 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let raw = flags();
    master.write_all(&[16]).unwrap();
    thread::sleep(Duration::from_millis(30));
    master.write_all(&[17]).unwrap();
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    let result = child.wait().unwrap();
    let _ = attach_input(&f, &["attach", "echoer"], b"bye\n");
    assert_eq!(raw & (libc::ICANON | libc::ECHO), 0);
    assert_eq!(result.code(), Some(1));
    assert_eq!(flags(), original);
}

#[test]
fn detached_start_observes_pid_written_during_final_state_poll() {
    let f = Fixture::new();
    f.create("quick", false);
    f.ok(&["start", "quick"]);
    assert_eq!(f.ok(&["wait", "quick"]), "23\n");
}

#[test]
fn logs_keep_stdout_and_stderr_separate_for_detached_runs() {
    let f = Fixture::new();
    f.ok(&["run", "-d", "--name", "splitter", "fixture"]);
    assert_eq!(f.ok(&["wait", "splitter"]), "0\n");
    let logs = f.run(&["logs", "splitter"]);
    assert!(
        logs.status.success(),
        "{}",
        String::from_utf8_lossy(&logs.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&logs.stdout), "out-before\n");
    assert_eq!(String::from_utf8_lossy(&logs.stderr), "err-before\n");
}

#[test]
fn attach_routes_stdout_and_stderr_to_matching_client_streams() {
    let f = Fixture::new();
    f.ok(&["run", "-di", "--name", "splitter", "fixture"]);
    let output = attach_input(&f, &["attach", "splitter"], b"x\n");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stdout.ends_with("out:x\n") && !stdout.contains("err"),
        "{stdout:?}"
    );
    assert!(
        stderr.ends_with("err:x\n") && !stderr.contains("out"),
        "{stderr:?}"
    );
}

fn pty(rows: u16, cols: u16) -> (fs::File, fs::File) {
    use std::os::fd::FromRawFd;
    let (mut master, mut slave) = (-1, -1);
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size,
        )
    };
    assert_eq!(opened, 0);
    unsafe { (fs::File::from_raw_fd(master), fs::File::from_raw_fd(slave)) }
}

fn window(terminal: &fs::File) -> (u16, u16) {
    use std::os::fd::AsRawFd;
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCGWINSZ, &mut size) },
        0
    );
    (size.ws_row, size.ws_col)
}

fn set_window(terminal: &fs::File, rows: u16, cols: u16) {
    use std::os::fd::AsRawFd;
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    assert_eq!(
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) },
        0
    );
}

fn await_window(terminal: &fs::File, expected: (u16, u16)) -> (u16, u16) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while window(terminal) != expected && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    window(terminal)
}

fn terminal_path(terminal: &fs::File) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", terminal.as_raw_fd())).unwrap()
}

/// Runs `client` on a terminal slave and checks that the workload's terminal
/// follows the client's window size on connect and after SIGWINCH.
fn assert_resizes_workload(f: &Fixture, mut client: Command, workload: &fs::File) {
    let (terminal, terminal_slave) = pty(33, 101);
    let mut child = client
        .stdin(terminal_slave.try_clone().unwrap())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let initial = await_window(workload, (33, 101));
    // A real client receives SIGWINCH from its controlling terminal.
    set_window(&terminal, 40, 120);
    unsafe { libc::kill(child.id() as i32, libc::SIGWINCH) };
    let changed = await_window(workload, (40, 120));
    f.ok(&["kill", "resizer"]);
    let deadline = Instant::now() + Duration::from_secs(3);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        (initial, changed),
        ((33, 101), (40, 120)),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn attach_resizes_the_workload_terminal_on_connect_and_window_changes() {
    let f = Fixture::new();
    let (workload, workload_slave) = pty(24, 80);
    let run = f
        .command(&["run", "-dit", "--name", "resizer", "fixture"])
        .env("BOCKER_TEST_PTS", terminal_path(&workload_slave))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_resizes_workload(&f, f.command(&["attach", "resizer"]), &workload);
}

#[test]
fn foreground_tty_run_resizes_the_workload_terminal_from_the_client() {
    let f = Fixture::new();
    let (workload, workload_slave) = pty(24, 80);
    let mut run = f.command(&["run", "-it", "--name", "resizer", "fixture"]);
    run.env("BOCKER_TEST_PTS", terminal_path(&workload_slave));
    assert_resizes_workload(&f, run, &workload);
}

fn caught_signals(pid: u32) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .map(|mask| u64::from_str_radix(mask.trim(), 16).unwrap())
        .unwrap_or(0)
}

fn signal_bit(signal: i32) -> u64 {
    1 << (signal - 1)
}

#[test]
fn attach_proxies_catchable_signals_but_not_child_pipe_or_fault_signals() {
    let f = Fixture::new();
    f.create("attached", false);
    f.ok(&["start", "attached"]);
    let mut client = f
        .command(&["attach", "--no-stdin", "attached"])
        .spawn()
        .unwrap();
    let forwarded = [
        libc::SIGHUP,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGABRT,
        libc::SIGALRM,
        libc::SIGTERM,
        libc::SIGCONT,
        libc::SIGTSTP,
        libc::SIGTTIN,
        libc::SIGTTOU,
        libc::SIGXCPU,
        libc::SIGPWR,
    ]
    .into_iter()
    .map(signal_bit)
    .fold(0, |mask, bit| mask | bit);
    // Rust's runtime catches SIGSEGV itself to report stack overflows.
    let kept = [libc::SIGCHLD, libc::SIGPIPE, libc::SIGTRAP, libc::SIGWINCH]
        .into_iter()
        .map(signal_bit)
        .fold(0, |mask, bit| mask | bit);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut caught = 0;
    while client.try_wait().unwrap().is_none() && Instant::now() < deadline {
        caught = caught_signals(client.id());
        if caught & signal_bit(libc::SIGINT) != 0 {
            unsafe { libc::kill(client.id() as i32, libc::SIGALRM) };
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    while client.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if client.try_wait().unwrap().is_none() {
        let _ = client.kill();
    }
    let result = client.wait().unwrap();
    let trace = f.trace();
    if !trace.contains("kill attached") {
        let _ = f.run(&["kill", "attached"]);
    }
    assert_eq!(caught & forwarded, forwarded, "caught mask {caught:x}");
    assert_eq!(caught & kept, 0, "caught mask {caught:x}");
    assert!(
        result.success() && trace.contains("kill attached ALRM"),
        "{trace}"
    );
}

/// Runs a foreground TTY client on a new terminal, sends `keys` once the
/// client has made the terminal raw, and returns the client's output and the
/// terminal flags before and after.
fn detach_foreground(
    f: &Fixture,
    args: &[&str],
    keys: &[u8],
) -> (Output, libc::tcflag_t, libc::tcflag_t) {
    use std::{io::Write, os::fd::AsRawFd};
    let (mut terminal, terminal_slave) = pty(24, 80);
    let flags = || {
        let mut attr = std::mem::MaybeUninit::uninit();
        assert_eq!(
            unsafe { libc::tcgetattr(terminal_slave.as_raw_fd(), attr.as_mut_ptr()) },
            0
        );
        unsafe { attr.assume_init().c_lflag }
    };
    let original = flags();
    // Capture output in files: a runtime left behind by a client that did not
    // detach would keep pipes open and block collection.
    let (stdout, stderr) = (tempfile::tempfile().unwrap(), tempfile::tempfile().unwrap());
    let mut child = f
        .command(args)
        .stdin(terminal_slave.try_clone().unwrap())
        .stdout(stdout.try_clone().unwrap())
        .stderr(stderr.try_clone().unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while flags() & libc::ICANON != 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    for key in keys {
        terminal.write_all(&[*key]).unwrap();
        thread::sleep(Duration::from_millis(30));
    }
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    let status = child.wait().unwrap();
    let read = |mut file: fs::File| {
        use std::io::{Read, Seek};
        let mut bytes = Vec::new();
        file.rewind().unwrap();
        file.read_to_end(&mut bytes).unwrap();
        bytes
    };
    let output = Output {
        status,
        stdout: read(stdout),
        stderr: read(stderr),
    };
    (output, original, flags())
}

fn runtime_status(f: &Fixture, name: &str) -> String {
    fs::read_to_string(f.home().join("runtime").join(name).join("state")).unwrap_or_default()
}

#[test]
fn foreground_tty_run_detaches_with_default_keys_and_keeps_running() {
    let f = Fixture::new();
    let (output, original, restored) = detach_foreground(
        &f,
        &["run", "-it", "--name", "attached", "fixture"],
        &[16, 17],
    );
    let status = runtime_status(&f, "attached");
    let _ = f.run(&["kill", "attached"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(status.trim(), r#"{"status":"running"}"#);
    assert_eq!(restored, original);
}

#[test]
fn foreground_tty_start_detaches_with_custom_keys() {
    let f = Fixture::new();
    f.ok(&["create", "-it", "--name", "attached", "fixture"]);
    let args = ["start", "-ai", "--detach-keys", "ctrl-a,ctrl-b", "attached"];
    let (output, _, _) = detach_foreground(&f, &args, &[1, 2]);
    let status = runtime_status(&f, "attached");
    let _ = f.run(&["kill", "attached"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(status.trim(), r#"{"status":"running"}"#);
}

#[test]
fn foreground_tty_run_reports_the_workload_exit_status() {
    let f = Fixture::new();
    let (output, _, _) = detach_foreground(&f, &["run", "-it", "--name", "exits", "fixture"], &[]);
    assert_eq!(
        output.status.code(),
        Some(37),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn foreground_tty_run_rm_removes_the_container_after_a_detached_exit() {
    let f = Fixture::new();
    let args = ["run", "--rm", "-it", "--name", "attached", "fixture"];
    let (output, _, _) = detach_foreground(&f, &args, &[16, 17]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bundle = f.home().join("containers/attached");
    assert!(bundle.exists(), "container removed while still running");
    f.ok(&["kill", "attached"]);
    let deadline = Instant::now() + Duration::from_secs(3);
    while bundle.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!bundle.exists(), "container was not removed after exiting");
}

/// Runs `command` on a running container that another process removes at the
/// given moment.
fn while_removed(command: &str, moment: &str) -> (Output, Duration) {
    let f = Fixture::new();
    fs::write(f.home().join("going.hold"), "").unwrap();
    f.ok(&["run", "-d", "--name", "going", "fixture"]);
    fs::write(f.home().join("going.removed"), moment).unwrap();
    let start = Instant::now();
    let output = f.run(&[command, "going"]);
    (output, start.elapsed())
}

#[test]
fn stop_and_kill_succeed_when_the_container_is_removed_meanwhile() {
    let moments = [
        "before-signal",
        "after-signal",
        "before-read",
        "during-read",
    ];
    let mut failures = Vec::new();
    for command in ["stop", "kill"] {
        for moment in moments {
            let (output, took) = while_removed(command, moment);
            let stderr = String::from_utf8_lossy(&output.stderr);
            // A stop that misses the removal waits for its 10 seconds.
            if !output.status.success() || !stderr.is_empty() || took > Duration::from_secs(5) {
                failures.push(format!("{command}, {moment}, {took:?}: {stderr}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn kill_says_a_container_removed_before_the_signal_is_not_running() {
    let (output, _) = while_removed("kill", "while-running");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("container going is not running"),
        "{stderr}"
    );
}

#[test]
fn commands_skip_a_container_removed_while_they_list_them() {
    let f = Fixture::new();
    f.create("kept", false);
    // Listed in the folder, but gone when its record is read.
    std::os::unix::fs::symlink("missing", f.home().join("containers/going")).unwrap();
    f.ok(&["stop", "kept"]);
}

fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn runs(f: &Fixture, name: &str) -> usize {
    f.trace().matches(&format!("run {name}\n")).count()
}

fn inspect(f: &Fixture, name: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", name])).unwrap()[0].clone()
}

#[test]
fn on_failure_restarts_until_the_retry_limit_and_a_manual_start_resets_it() {
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "exits",
        "--restart",
        "on-failure:2",
        "fixture",
    ]);
    f.ok(&["start", "exits"]);
    eventually("two restarts", || runs(&f, "exits") == 3);
    thread::sleep(Duration::from_millis(800));
    assert_eq!(runs(&f, "exits"), 3, "{}", f.trace());
    let state = inspect(&f, "exits");
    assert_eq!(
        state["HostConfig"]["RestartPolicy"],
        serde_json::json!({"Name": "on-failure", "MaximumRetryCount": 2})
    );
    assert_eq!(state["RestartCount"], 2);
    assert_eq!(f.ok(&["wait", "exits"]), "37\n");

    f.ok(&["start", "exits"]);
    eventually("a fresh retry budget", || runs(&f, "exits") == 6);
    thread::sleep(Duration::from_millis(800));
    assert_eq!(runs(&f, "exits"), 6, "{}", f.trace());
    assert_eq!(inspect(&f, "exits")["RestartCount"], 2);
}

#[test]
fn on_failure_restarts_a_container_that_exits_before_its_start_returns() {
    // "quick" is gone before `start` first sees it running, so `start` still
    // holds the operation lock when the monitor wants to restart it.
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "quick",
        "--restart",
        "on-failure:2",
        "fixture",
    ]);
    let began = Instant::now();
    f.ok(&["start", "quick"]);
    assert!(began.elapsed() < Duration::from_secs(5), "start hung");
    eventually("two restarts", || runs(&f, "quick") == 3);
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(runs(&f, "quick"), 3, "{}", f.trace());
    assert_eq!(inspect(&f, "quick")["RestartCount"], 2);
    assert_eq!(f.ok(&["wait", "quick"]), "23\n");
}

#[test]
fn a_restart_policy_does_not_retry_a_container_the_runtime_refused() {
    let f = Fixture::new();
    let began = Instant::now();
    let output = f.run(&[
        "run",
        "-d",
        "--name",
        "refused",
        "--restart",
        "always",
        "fixture",
    ]);
    assert_eq!(output.status.code(), Some(125));
    assert!(began.elapsed() < Duration::from_secs(5), "run hung");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(runs(&f, "refused"), 1, "{}", f.trace());
}

#[test]
fn always_restarts_until_a_manual_stop() {
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "exits",
        "--restart",
        "always",
        "fixture",
    ]);
    f.ok(&["start", "exits"]);
    eventually("repeated restarts", || runs(&f, "exits") >= 3);
    f.ok(&["stop", "exits"]);
    thread::sleep(Duration::from_millis(600));
    let settled = runs(&f, "exits");
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(runs(&f, "exits"), settled, "{}", f.trace());
    assert!(inspect(&f, "exits")["RestartCount"].as_u64().unwrap() >= 2);
}

#[test]
fn containers_without_a_restart_policy_run_once() {
    let f = Fixture::new();
    f.ok(&["create", "--name", "exits", "fixture"]);
    f.ok(&["start", "exits"]);
    assert_eq!(f.ok(&["wait", "exits"]), "37\n");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(runs(&f, "exits"), 1);
    let state = inspect(&f, "exits");
    assert_eq!(state["RestartCount"], 0);
    assert_eq!(state["HostConfig"]["RestartPolicy"]["Name"], "no");
}

#[test]
fn restart_policies_are_validated_before_a_container_is_created() {
    let f = Fixture::new();
    for (policy, message) in [
        ("sometimes", "invalid restart policy"),
        ("on-failure:x", "invalid restart policy"),
        ("on-failure:-1", "invalid restart policy"),
        (
            "always:3",
            "maximum retry count cannot be used with the restart policy 'always'",
        ),
    ] {
        let output = f.run(&["create", "--name", "bad", "--restart", policy, "fixture"]);
        assert!(!output.status.success(), "{policy} was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{policy}: {stderr}");
    }
    let output = f.run(&[
        "run",
        "--rm",
        "--restart",
        "always",
        "--name",
        "bad",
        "fixture",
    ]);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("conflicting options: --restart and --rm")
    );
    assert!(!f.home().join("containers/bad").exists());
}

#[test]
fn health_checks_probe_the_workload_and_report_status() {
    let f = Fixture::new();
    f.ok(&[
        "run",
        "-d",
        "--name",
        "attached",
        "--health-cmd",
        "probe --quick",
        "--health-interval",
        "100ms",
        "--health-retries",
        "2",
        "fixture",
    ]);
    let healthy = || inspect(&f, "attached")["State"]["Health"]["Status"] == "healthy";
    eventually("a healthy status", healthy);
    assert!(
        ps_row(&f.ok(&["ps"]), "attached")["STATUS"].ends_with(" (healthy)"),
        "{}",
        f.ok(&["ps"])
    );
    let probe: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(f.home().join("runtime/attached/probe.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        probe["args"],
        serde_json::json!(["/bin/sh", "-c", "probe --quick"])
    );
    assert_eq!(probe["terminal"], false);
    let state = inspect(&f, "attached");
    let last = state["State"]["Health"]["Log"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["ExitCode"], 0);
    assert_eq!(last["Output"], "probe-output\n");
    assert_eq!(
        state["Config"]["Healthcheck"]["Test"],
        serde_json::json!(["CMD-SHELL", "probe --quick"])
    );

    fs::write(f.home().join("attached.probe-exit"), "1").unwrap();
    eventually("an unhealthy status", || {
        inspect(&f, "attached")["State"]["Health"]["Status"] == "unhealthy"
    });
    let state = inspect(&f, "attached");
    assert!(state["State"]["Health"]["FailingStreak"].as_u64().unwrap() >= 2);
    assert!(state["State"]["Health"]["Log"].as_array().unwrap().len() <= 5);
    assert!(ps_row(&f.ok(&["ps"]), "attached")["STATUS"].ends_with(" (unhealthy)"));

    fs::remove_file(f.home().join("attached.probe-exit")).unwrap();
    eventually("recovery", healthy);
    f.ok(&["stop", "attached"]);
    assert!(ps_row(&f.ok(&["ps", "-a"]), "attached")["STATUS"].starts_with("Exited ("));
}

#[test]
fn health_checks_time_out_and_honor_the_start_period() {
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "attached",
        "--health-cmd",
        "probe",
        "--health-interval",
        "100ms",
        "--health-timeout",
        "200ms",
        "--health-retries",
        "1",
        "--health-start-period",
        "1s",
        "fixture",
    ]);
    fs::write(f.home().join("attached.probe-exit"), "1").unwrap();
    f.ok(&["start", "attached"]);
    // Failures inside the start period do not count against the container.
    thread::sleep(Duration::from_millis(600));
    assert_eq!(
        inspect(&f, "attached")["State"]["Health"]["Status"],
        "starting"
    );
    eventually("an unhealthy status after the start period", || {
        inspect(&f, "attached")["State"]["Health"]["Status"] == "unhealthy"
    });
    fs::remove_file(f.home().join("attached.probe-exit")).unwrap();
    fs::write(f.home().join("attached.probe-sleep"), "").unwrap();
    eventually("a timed-out probe", || {
        inspect(&f, "attached")["State"]["Health"]["Log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| {
                entry["ExitCode"] == -1
                    && entry["Output"]
                        .as_str()
                        .unwrap()
                        .contains("exceeded timeout")
            })
    });
    f.ok(&["stop", "attached"]);
}

#[test]
fn image_health_checks_merge_with_overrides_and_can_be_disabled() {
    let f = Fixture::new();
    let context = f.root.path().join("health");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM fixture\nHEALTHCHECK --interval=100ms --retries=4 CMD [\"probe\", \"image\"]\n",
    )
    .unwrap();
    f.ok(&["build", "-t", "checked", context.to_str().unwrap()]);
    f.ok(&["run", "-d", "--name", "attached", "checked"]);
    eventually("an image probe", || {
        inspect(&f, "attached")["State"]["Health"]["Status"] == "healthy"
    });
    let probe: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(f.home().join("runtime/attached/probe.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(probe["args"], serde_json::json!(["probe", "image"]));
    f.ok(&["stop", "attached"]);

    f.ok(&[
        "create",
        "--name",
        "tuned",
        "--health-retries",
        "7",
        "checked",
    ]);
    let check = &inspect(&f, "tuned")["Config"]["Healthcheck"];
    assert_eq!(check["Test"], serde_json::json!(["CMD", "probe", "image"]));
    assert_eq!(check["Retries"], 7);
    assert_eq!(check["Interval"], 100_000_000);

    f.ok(&["create", "--name", "quiet", "--no-healthcheck", "checked"]);
    let state = inspect(&f, "quiet");
    assert_eq!(
        state["Config"]["Healthcheck"]["Test"],
        serde_json::json!(["NONE"])
    );
    assert!(state["State"]["Health"].is_null());

    for (args, message) in [
        (vec!["--health-interval", "5x"], "invalid health interval"),
        (
            vec!["--no-healthcheck", "--health-cmd", "true"],
            "--no-healthcheck conflicts with health options",
        ),
        (vec!["--health-retries", "-1"], "--health-retries"),
    ] {
        let mut command = vec!["create", "--name", "bad"];
        command.extend(args);
        command.push("checked");
        let output = f.run(&command);
        assert!(!output.status.success(), "{command:?} was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{command:?}: {stderr}");
    }
}

#[test]
fn update_changes_stored_limits_and_live_resources() {
    let f = Fixture::new();
    f.create("attached", false);
    assert_eq!(
        f.ok(&[
            "update",
            "--memory",
            "64m",
            "--cpus",
            "0.5",
            "--restart",
            "on-failure:3",
            "attached"
        ]),
        "attached\n"
    );
    let config: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(f.home().join("containers/attached/config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(config["linux"]["resources"]["memory"]["limit"], 67108864);
    assert_eq!(config["linux"]["resources"]["cpu"]["quota"], 50000);
    assert_eq!(
        inspect(&f, "attached")["HostConfig"]["RestartPolicy"]["MaximumRetryCount"],
        3
    );
    assert!(
        !f.home().join("trace").exists(),
        "a stopped container needs no runtime call"
    );

    f.ok(&["start", "attached"]);
    f.ok(&["container", "update", "--pids-limit", "20", "attached"]);
    assert!(f.trace().contains("update attached\n"), "{}", f.trace());
    let live: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(f.home().join("runtime/attached/resources.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(live["pids"]["limit"], 20);
    assert_eq!(live["memory"]["limit"], 67108864);
    assert_eq!(inspect(&f, "attached")["HostConfig"]["PidsLimit"], 20);

    for (args, message) in [
        (
            vec!["update", "attached"],
            "you must provide one or more flags when using this command",
        ),
        (
            vec!["update", "--memory-swap", "32m", "attached"],
            "minimum memoryswap limit should be larger than memory limit",
        ),
        (
            vec!["update", "--restart", "sometimes", "attached"],
            "invalid restart policy",
        ),
    ] {
        let output = f.run(&args);
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }
    let output = f.run(&["update", "--cpus", "1", "missing", "attached"]);
    assert!(!output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "attached\n");
    f.ok(&["stop", "attached"]);
}

#[test]
fn exec_user_must_fit_the_container_id_mapping() {
    let f = Fixture::new();
    f.create("attached", false);
    f.ok(&["start", "attached"]);
    f.ok(&["exec", "-u", "0:0", "attached", "id"]);
    let process: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(f.home().join("runtime/attached/probe.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(process["user"], serde_json::json!({"uid": 0, "gid": 0}));
    assert_eq!(process["args"], serde_json::json!(["id"]));
    let output = f.run(&["exec", "--user", "1000", "attached", "id"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("user 1000 is outside the container's ID mapping"),
        "{stderr}"
    );
    f.ok(&["stop", "attached"]);
}

fn volume_names(f: &Fixture) -> Vec<String> {
    f.ok(&["volume", "ls", "-q"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn compose_volumes_live_in_the_volume_store_and_migrate_legacy_data() {
    let f = Fixture::new();
    let project = f.root.path().join("project");
    fs::create_dir_all(project.join("src")).unwrap();
    let file = project.join("compose.yaml");
    fs::write(
        &file,
        "services:\n  web:\n    image: fixture\n    volumes: ['data:/data', 'cache:/cache:ro', './src:/src']\nvolumes:\n  data: {}\n  cache: {}\n",
    )
    .unwrap();
    // Data written by earlier releases under volumes/<project>/<volume>.
    fs::create_dir_all(f.home().join("volumes/demo/data")).unwrap();
    fs::write(f.home().join("volumes/demo/data/old.txt"), "kept").unwrap();
    let compose = |args: &[&str]| {
        let mut all = vec!["compose", "-p", "demo", "-f", file.to_str().unwrap()];
        all.extend(args);
        f.ok(&all)
    };
    compose(&["up", "-d"]);
    let inspected: serde_json::Value =
        serde_json::from_str(&f.ok(&["volume", "inspect", "demo_data"])).unwrap();
    assert_eq!(inspected[0]["Labels"]["com.docker.compose.project"], "demo");
    assert_eq!(inspected[0]["Labels"]["com.docker.compose.volume"], "data");
    let mountpoint = std::path::PathBuf::from(inspected[0]["Mountpoint"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(mountpoint.join("old.txt")).unwrap(),
        "kept"
    );
    assert!(
        !f.home().join("volumes/demo").exists(),
        "legacy directory remains"
    );
    let spec: serde_json::Value = serde_json::from_slice(
        &fs::read(f.home().join("containers/demo-web-1/config.json")).unwrap(),
    )
    .unwrap();
    let mounts = spec["mounts"].as_array().unwrap();
    let find = |destination: &str| {
        mounts
            .iter()
            .find(|m| m["destination"] == destination)
            .unwrap_or_else(|| panic!("{destination}: {mounts:?}"))
    };
    assert_eq!(find("/data")["source"], mountpoint.to_str().unwrap());
    assert!(
        find("/cache")["options"]
            .as_array()
            .unwrap()
            .contains(&"ro".into())
    );
    assert_eq!(
        find("/src")["source"],
        project
            .join("src")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    let busy = f.run(&["volume", "rm", "demo_data"]);
    assert!(String::from_utf8_lossy(&busy.stderr).contains("volume is in use"));

    compose(&["down"]);
    assert!(volume_names(&f).contains(&"demo_data".to_owned()));
    f.ok(&["volume", "create", "unrelated"]);
    compose(&["down", "--volumes"]);
    assert_eq!(volume_names(&f), ["unrelated"]);
}

#[test]
fn auto_removed_containers_take_their_anonymous_volumes_with_them() {
    let f = Fixture::new();
    f.run(&[
        "run",
        "--rm",
        "--name",
        "exits",
        "-v",
        "/scratch",
        "-v",
        "keep:/keep",
        "fixture",
    ]);
    assert!(!f.home().join("containers/exits").exists());
    assert_eq!(volume_names(&f), ["keep"]);
}

#[test]
fn port_lists_tcp_and_udp_bindings() {
    let f = Fixture::new();
    f.create("attached", false);
    f.ok(&["start", "attached"]);
    // The relay writes ports.json once it joins the container; stand in for it.
    // The second entry has no protocol, as written by earlier releases.
    fs::write(
        f.home().join("containers/attached/ports.json"),
        r#"[{"address":"127.0.0.1:5353","target":53,"protocol":"udp"},{"address":"127.0.0.1:8080","target":80}]"#,
    )
    .unwrap();
    assert_eq!(
        f.ok(&["port", "attached"]),
        "53/udp -> 127.0.0.1:5353\n80/tcp -> 127.0.0.1:8080\n"
    );
    assert_eq!(f.ok(&["port", "attached", "53/udp"]), "127.0.0.1:5353\n");
    assert_eq!(f.ok(&["port", "attached", "80"]), "127.0.0.1:8080\n");
    let missing = f.run(&["port", "attached", "53"]);
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("does not publish port 53/tcp"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let bad = f.run(&["port", "attached", "53/sctp"]);
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unsupported protocol"));
    f.ok(&["kill", "attached"]);
}

fn network_names(f: &Fixture) -> Vec<String> {
    f.ok(&["network", "ls", "--format", "{{.Name}}"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn compose_creates_project_networks_with_service_aliases() {
    let f = Fixture::new();
    let project = f.root.path().join("netproject");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("compose.yaml");
    fs::write(
        &file,
        "services:\n  web:\n    image: fixture\n    networks: [front]\n  db:\n    image: fixture\n    networks:\n      back:\n        aliases: [database]\n      front: {}\n  cache:\n    image: fixture\nnetworks:\n  front: {}\n  back:\n    internal: true\n",
    )
    .unwrap();
    let compose = |args: &[&str]| {
        let mut all = vec!["compose", "-p", "demo", "-f", file.to_str().unwrap()];
        all.extend(args);
        f.ok(&all)
    };
    compose(&["up", "-d"]);
    assert_eq!(
        network_names(&f),
        ["demo_back", "demo_default", "demo_front", "host", "none"]
    );
    let back: serde_json::Value =
        serde_json::from_str(&f.ok(&["network", "inspect", "demo_back"])).unwrap();
    assert_eq!(back[0]["Internal"], true);
    assert_eq!(back[0]["Labels"]["com.docker.compose.project"], "demo");
    assert_eq!(back[0]["Labels"]["com.docker.compose.network"], "back");
    let networks = |container: &str| {
        let inspected: serde_json::Value =
            serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", container])).unwrap()[0]
                .clone();
        inspected["NetworkSettings"]["Networks"].clone()
    };
    let web = networks("demo-web-1");
    assert_eq!(web["demo_front"]["Aliases"], serde_json::json!(["web"]));
    assert!(web.get("demo_default").is_none(), "{web}");
    let db = networks("demo-db-1");
    assert_eq!(
        db["demo_back"]["Aliases"],
        serde_json::json!(["db", "database"])
    );
    assert_eq!(db["demo_front"]["Aliases"], serde_json::json!(["db"]));
    assert_eq!(
        networks("demo-cache-1")["demo_default"]["Aliases"],
        serde_json::json!(["cache"])
    );
    // A second up keeps the existing networks.
    compose(&["up", "-d"]);
    // A one-off container joins the networks without the service's names.
    compose(&["run", "--name", "plain", "db"]);
    compose(&["run", "--name", "named", "--use-aliases", "db"]);
    let plain = networks("plain");
    for network in ["demo_back", "demo_front"] {
        assert!(plain[network].is_object(), "{plain}");
        assert!(!plain[network].to_string().contains("\"db\""), "{plain}");
    }
    assert_eq!(networks("named")["demo_back"]["Aliases"][1], "database");
    assert_eq!(networks("named")["demo_front"]["Aliases"][0], "db");
    compose(&["down"]);
    assert_eq!(network_names(&f), ["host", "none"]);
}

/// The bundle mounts at `destination`, as (source, options).
fn mounts_at(f: &Fixture, container: &str, destination: &str) -> Vec<(String, serde_json::Value)> {
    let config: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            f.home()
                .join("containers")
                .join(container)
                .join("config.json"),
        )
        .unwrap(),
    )
    .unwrap();
    config["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|mount| mount["destination"] == destination)
        .map(|mount| {
            (
                mount["source"].as_str().unwrap().to_owned(),
                mount["options"].clone(),
            )
        })
        .collect()
}

#[test]
fn networked_containers_get_generated_resolver_and_hosts_files() {
    let f = Fixture::new();
    f.ok(&["network", "create", "--subnet", "10.40.0.0/24", "app"]);
    f.ok(&["network", "create", "--subnet", "10.41.0.0/24", "other"]);
    f.ok(&["create", "--name", "web", "--network", "app", "fixture"]);
    f.ok(&["network", "connect", "other", "web"]);
    f.ok(&["start", "web"]);

    let bundle = f.home().join("containers/web").canonicalize().unwrap();
    let resolv = fs::read_to_string(bundle.join("resolv.conf")).unwrap();
    assert!(resolv.contains("nameserver 127.0.0.11\n"), "{resolv}");
    assert!(resolv.contains("options ndots:0\n"), "{resolv}");
    let hosts = fs::read_to_string(bundle.join("hosts")).unwrap();
    for line in ["127.0.0.1\tlocalhost", "10.40.0.2\tweb", "10.41.0.2\tweb"] {
        assert!(hosts.lines().any(|l| l == line), "{line:?} in {hosts}");
    }
    for (file, destination) in [("resolv.conf", "/etc/resolv.conf"), ("hosts", "/etc/hosts")] {
        let mounts = mounts_at(&f, "web", destination);
        assert_eq!(mounts.len(), 1, "{mounts:?}");
        assert_eq!(mounts[0].0, bundle.join(file).to_str().unwrap());
        assert!(mounts[0].1.as_array().unwrap().contains(&"ro".into()));
    }

    // A restart writes them again without adding mounts.
    f.ok(&["kill", "web"]);
    f.ok(&["start", "web"]);
    assert_eq!(mounts_at(&f, "web", "/etc/hosts").len(), 1);

    // Leaving every network removes them.
    f.ok(&["kill", "web"]);
    f.ok(&["network", "disconnect", "app", "web"]);
    f.ok(&["network", "disconnect", "other", "web"]);
    f.ok(&["start", "web"]);
    assert!(mounts_at(&f, "web", "/etc/hosts").is_empty());
    assert!(mounts_at(&f, "web", "/etc/resolv.conf").is_empty());

    // A mount the user chose for one of the files wins.
    let own = f.root.path().join("own-hosts");
    fs::write(&own, "127.0.0.1 localhost\n").unwrap();
    let volume = format!("{}:/etc/hosts:ro", own.display());
    f.ok(&[
        "create",
        "--name",
        "own",
        "--network",
        "app",
        "-v",
        &volume,
        "fixture",
    ]);
    f.ok(&["start", "own"]);
    let hosts = mounts_at(&f, "own", "/etc/hosts");
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_eq!(hosts[0].0, own.canonicalize().unwrap().to_str().unwrap());
    assert_eq!(mounts_at(&f, "own", "/etc/resolv.conf").len(), 1);

    // An isolated container keeps the image's files.
    f.create("isolated", false);
    f.ok(&["start", "isolated"]);
    assert!(mounts_at(&f, "isolated", "/etc/hosts").is_empty());
    f.ok(&["kill", "web"]);
    f.ok(&["kill", "own"]);
    f.ok(&["kill", "isolated"]);
}

#[test]
fn compose_rejects_undefined_networks_and_mixed_network_modes() {
    let f = Fixture::new();
    let project = f.root.path().join("badnet");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("compose.yaml");
    for (text, message) in [
        (
            "services:\n  web: { image: fixture, networks: [missing] }\n",
            "undefined network",
        ),
        (
            "services:\n  web: { image: fixture, network_mode: host, networks: [front] }\nnetworks:\n  front: {}\n",
            "network_mode",
        ),
        (
            "services:\n  web: { image: fixture }\nnetworks:\n  front: { driver: overlay }\n",
            "unsupported network driver",
        ),
    ] {
        fs::write(&file, text).unwrap();
        let result = f.run(&["compose", "-f", file.to_str().unwrap(), "config"]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && stderr.contains(message),
            "{text}: {stderr}"
        );
    }
}

#[test]
fn inspect_prints_an_array_for_one_or_more_containers() {
    let f = Fixture::new();
    f.create("alpha", false);
    f.create("beta", false);
    let both: serde_json::Value =
        serde_json::from_str(&f.ok(&["inspect", "beta", "alpha"])).unwrap();
    let names: Vec<_> = both
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["Name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["/beta", "/alpha"]);
    let one: serde_json::Value = serde_json::from_str(&f.ok(&["inspect", "alpha"])).unwrap();
    assert_eq!(one.as_array().unwrap().len(), 1);
    assert_eq!(one[0]["State"]["Status"], "created");
    assert_eq!(
        f.ok(&["container", "inspect", "alpha"]),
        f.ok(&["inspect", "alpha"])
    );

    // Docker prints what it found, then fails for the missing name.
    let partial = f.run(&["inspect", "alpha", "ghost"]);
    assert!(!partial.status.success());
    let found: serde_json::Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(found[0]["Name"], "/alpha");
    assert_eq!(found.as_array().unwrap().len(), 1);
    let stderr = String::from_utf8_lossy(&partial.stderr);
    assert!(stderr.contains("no such object: ghost"), "{stderr}");
    let none = f.run(&["inspect", "ghost"]);
    assert!(!none.status.success());
    assert_eq!(String::from_utf8_lossy(&none.stdout).trim(), "[]");
}

/// Splits `ps` table output into rows keyed by header, using the header's
/// column offsets as Docker's aligned output requires.
fn ps_rows(text: &str) -> Vec<std::collections::BTreeMap<String, String>> {
    let mut lines = text.lines();
    let header = lines.next().expect("ps header");
    let columns = [
        "CONTAINER ID",
        "IMAGE",
        "COMMAND",
        "CREATED",
        "STATUS",
        "PORTS",
        "NAMES",
    ];
    let starts: Vec<usize> = columns
        .iter()
        .map(|column| header.find(column).unwrap_or_else(|| panic!("{header}")))
        .collect();
    assert!(starts.windows(2).all(|pair| pair[0] < pair[1]), "{header}");
    lines
        .map(|line| {
            let chars: Vec<char> = line.chars().collect();
            columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    let end = starts.get(index + 1).copied().unwrap_or(chars.len());
                    let cell: String = chars[starts[index].min(chars.len())..end.min(chars.len())]
                        .iter()
                        .collect();
                    ((*column).to_owned(), cell.trim().to_owned())
                })
                .collect()
        })
        .collect()
}

fn ps_row(text: &str, name: &str) -> std::collections::BTreeMap<String, String> {
    ps_rows(text)
        .into_iter()
        .find(|row| row["NAMES"] == name)
        .unwrap_or_else(|| panic!("no {name} in\n{text}"))
}

#[test]
fn ps_prints_docker_columns_and_status_text() {
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "fresh",
        "fixture",
        "sh",
        "-c",
        "echo something long enough",
    ]);
    let all = f.ok(&["ps", "-a"]);
    assert!(all.starts_with("CONTAINER ID   IMAGE     COMMAND"), "{all}");
    let fresh = ps_row(&all, "fresh");
    assert_eq!(fresh["IMAGE"], "fixture");
    assert_eq!(fresh["STATUS"], "Created");
    assert!(fresh["CREATED"].ends_with(" ago"), "{fresh:?}");
    assert_eq!(fresh["CONTAINER ID"].len(), 12);
    // Docker quotes the command and cuts it to 20 characters.
    let command = &fresh["COMMAND"];
    assert!(
        command.starts_with('"') && command.ends_with("…\""),
        "{command}"
    );
    assert_eq!(command.chars().count(), 22, "{command}");
    let full = ps_row(&f.ok(&["ps", "-a", "--no-trunc"]), "fresh");
    assert!(
        full["COMMAND"].ends_with("sh -c 'echo something long enough'\""),
        "{full:?}"
    );
    assert_eq!(full["CONTAINER ID"].len(), 64);
    // Created containers only appear with -a.
    assert!(ps_rows(&f.ok(&["ps"])).is_empty());

    f.create("attached", false);
    f.ok(&["start", "attached"]);
    fs::write(
        f.home().join("containers/attached/ports.json"),
        r#"[{"address":"127.0.0.1:8081","target":8081},{"address":"127.0.0.1:8080","target":8080},{"address":"127.0.0.1:8000","target":80},{"address":"127.0.0.1:5353","target":53,"protocol":"udp"}]"#,
    )
    .unwrap();
    let running = ps_row(&f.ok(&["ps"]), "attached");
    assert!(running["STATUS"].starts_with("Up "), "{running:?}");
    assert_eq!(
        running["PORTS"],
        "127.0.0.1:8080-8081->8080-8081/tcp, 127.0.0.1:5353->53/udp, 127.0.0.1:8000->80/tcp"
    );
    assert_eq!(
        lines(&f.ok(&["ps", "-q"])),
        [&identity(&f, "attached")[..12]]
    );
    f.ok(&["pause", "attached"]);
    let paused = ps_row(&f.ok(&["ps"]), "attached");
    assert!(
        paused["STATUS"].starts_with("Up ") && paused["STATUS"].ends_with(" (Paused)"),
        "{paused:?}"
    );
    f.ok(&["unpause", "attached"]);
    f.ok(&["kill", "attached"]);

    let exited = f.run(&["run", "--name", "exits", "fixture"]);
    assert_eq!(exited.status.code(), Some(37));
    let row = ps_row(&f.ok(&["ps", "-a"]), "exits");
    assert!(
        row["STATUS"].starts_with("Exited (37) ") && row["STATUS"].ends_with(" ago"),
        "{row:?}"
    );
    assert_eq!(row["PORTS"], "");
}

#[test]
fn ps_filters_and_formats_running_and_exited_containers() {
    let f = Fixture::new();
    f.create("attached", false);
    f.create("paused", false);
    f.ok(&["start", "attached", "paused"]);
    f.ok(&["pause", "paused"]);
    f.create("fresh", false);
    let exited = f.run(&["run", "--name", "exits", "fixture"]);
    assert_eq!(exited.status.code(), Some(37));
    fs::write(
        f.home().join("containers/attached/ports.json"),
        r#"[{"address":"127.0.0.1:8080","target":80}]"#,
    )
    .unwrap();
    fs::write(
        f.home().join("containers/attached/rootfs/added"),
        vec![b'x'; 1500],
    )
    .unwrap();

    let names = |args: &[&str]| {
        lines(&f.ok(&[&["ps", "--format", "{{.Names}} {{.State}}"], args].concat()))
    };
    assert_eq!(names(&[]), ["paused paused", "attached running"]);
    assert_eq!(names(&["-f", "status=running"]), ["attached running"]);
    assert_eq!(names(&["-f", "status=paused"]), ["paused paused"]);
    assert_eq!(names(&["-f", "status=exited"]), ["exits exited"]);
    assert_eq!(names(&["-a", "-f", "exited=37"]), ["exits exited"]);
    assert!(names(&["-a", "-f", "exited=0"]).is_empty());
    // As in the Engine API, only a status filter implies --all.
    assert!(names(&["-f", "exited=37"]).is_empty());
    assert_eq!(names(&["-f", "publish=80"]), ["attached running"]);
    assert_eq!(names(&["-l"]), ["exits exited"]);
    assert_eq!(names(&["-n", "2"]), ["exits exited", "fresh created"]);

    let row = f.ok(&[
        "ps",
        "-f",
        "name=attached",
        "--format",
        "{{.Ports}}|{{.Status}}|{{.Size}}",
    ]);
    let cells: Vec<_> = row.trim_end().split('|').collect();
    assert_eq!(cells[0], "127.0.0.1:8080->80/tcp");
    assert!(cells[1].starts_with("Up "), "{row}");
    assert_eq!(cells[2], "1.5kB (virtual 1.51kB)");

    assert_eq!(
        f.ok(&["inspect", "-f", "{{.State.Status}}", "attached", "exits"]),
        "running\nexited\n"
    );
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn generated(f: &Fixture, container: &str, file: &str) -> String {
    let bundle = f.home().join("containers").join(container);
    fs::read_to_string(bundle.join(file)).unwrap()
}

#[test]
fn dns_options_and_extra_hosts_shape_a_networked_containers_files() {
    let f = Fixture::new();
    f.ok(&["network", "create", "--subnet", "10.42.0.0/24", "app"]);
    f.ok(&[
        "create",
        "--name",
        "web",
        "--network",
        "app",
        "--dns",
        "192.0.2.53",
        "--dns-search",
        "corp.example",
        "--dns-search",
        "lab.example",
        "--dns-option",
        "timeout:2",
        "--add-host",
        "db.local:10.9.9.9",
        "--add-host",
        "v6=[2001:db8::9]",
        "--add-host",
        "gw:host-gateway",
        "fixture",
    ]);
    let start = f
        .command(&["start", "web"])
        .env("BOCKER_HOST_GATEWAY_IP", "192.0.2.1")
        .output()
        .unwrap();
    assert!(
        start.status.success(),
        "{}",
        String::from_utf8_lossy(&start.stderr)
    );

    // The embedded resolver stays the nameserver; it forwards to --dns.
    assert_eq!(
        generated(&f, "web", "resolv.conf"),
        "# Generated by Bocker.\nnameserver 127.0.0.11\nsearch corp.example lab.example\noptions timeout:2 ndots:0\n"
    );
    let hosts = generated(&f, "web", "hosts");
    assert!(
        hosts.ends_with("10.42.0.2\tweb\n10.9.9.9\tdb.local\n2001:db8::9\tv6\n192.0.2.1\tgw\n"),
        "{hosts}"
    );

    // An ndots option of the user's replaces Bocker's default.
    f.ok(&[
        "create",
        "--name",
        "dots",
        "--network",
        "app",
        "--dns-opt",
        "ndots:3",
        "fixture",
    ]);
    f.ok(&["start", "dots"]);
    assert!(
        generated(&f, "dots", "resolv.conf").ends_with("\noptions ndots:3\n"),
        "{}",
        generated(&f, "dots", "resolv.conf")
    );
    f.ok(&["kill", "web"]);
    f.ok(&["kill", "dots"]);
}

#[test]
fn dns_options_and_extra_hosts_apply_without_a_user_defined_network() {
    let f = Fixture::new();
    // Isolated: the --dns servers are the nameservers, and "." drops search.
    f.ok(&[
        "create",
        "--name",
        "isolated",
        "--dns",
        "192.0.2.53",
        "--dns-search",
        ".",
        "--add-host",
        "db:10.1.1.1",
        "fixture",
    ]);
    f.ok(&["start", "isolated"]);
    let resolv = generated(&f, "isolated", "resolv.conf");
    assert!(resolv.contains("nameserver 192.0.2.53\n"), "{resolv}");
    assert!(!resolv.contains("search"), "{resolv}");
    assert!(!resolv.contains("127.0.0.11"), "{resolv}");
    let hosts = generated(&f, "isolated", "hosts");
    assert!(hosts.starts_with("127.0.0.1\tlocalhost\n"), "{hosts}");
    assert!(hosts.ends_with("10.1.1.1\tdb\n"), "{hosts}");
    assert_eq!(mounts_at(&f, "isolated", "/etc/resolv.conf").len(), 1);
    assert_eq!(mounts_at(&f, "isolated", "/etc/hosts").len(), 1);

    // Host networking keeps the host's files unless an option changes them.
    f.ok(&["create", "--name", "plain", "--network", "host", "fixture"]);
    f.ok(&["start", "plain"]);
    let host_resolv = std::path::Path::new("/etc/resolv.conf")
        .canonicalize()
        .unwrap();
    let plain = mounts_at(&f, "plain", "/etc/resolv.conf");
    assert_eq!(plain.len(), 1, "{plain:?}");
    assert_eq!(plain[0].0, host_resolv.to_str().unwrap());
    assert!(mounts_at(&f, "plain", "/etc/hosts").is_empty());

    f.ok(&[
        "create",
        "--name",
        "tuned",
        "--network",
        "host",
        "--dns-option",
        "rotate",
        "--add-host",
        "db:10.2.2.2",
        "fixture",
    ]);
    f.ok(&["start", "tuned"]);
    let resolv = generated(&f, "tuned", "resolv.conf");
    assert!(resolv.ends_with("options rotate\n"), "{resolv}");
    // The host's nameservers stay.
    let host_text = fs::read_to_string("/etc/resolv.conf").unwrap();
    for line in host_text.lines().filter(|l| l.starts_with("nameserver")) {
        assert!(resolv.contains(line), "{line} in {resolv}");
    }
    let tuned = mounts_at(&f, "tuned", "/etc/resolv.conf");
    assert_eq!(tuned.len(), 1, "{tuned:?}");
    let hosts = generated(&f, "tuned", "hosts");
    assert!(
        hosts.starts_with(&fs::read_to_string("/etc/hosts").unwrap()),
        "{hosts}"
    );
    assert!(hosts.ends_with("10.2.2.2\tdb\n"), "{hosts}");
    for name in ["isolated", "plain", "tuned"] {
        f.ok(&["kill", name]);
    }
}

#[test]
fn compose_services_take_dns_options_and_extra_hosts() {
    let f = Fixture::new();
    let project = f.root.path().join("dnsproject");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("compose.yaml");
    fs::write(
        &file,
        "services:
  web:
    image: fixture
    dns: 192.0.2.53
    dns_search: corp.example
    dns_opt: [timeout:2]
    extra_hosts:
      - db:10.9.9.9
  api:
    image: fixture
    dns: [192.0.2.53, 192.0.2.54]
    dns_search: [a.example, b.example]
    extra_hosts:
      db: 10.9.9.9
      v6: \"2001:db8::9\"
",
    )
    .unwrap();
    let compose = |args: &[&str]| {
        let mut all = vec!["compose", "-p", "dns", "-f", file.to_str().unwrap()];
        all.extend(args);
        f.ok(&all)
    };
    compose(&["up", "-d"]);
    let record = |container: &str| {
        serde_json::from_str::<serde_json::Value>(&f.ok(&["inspect", container])).unwrap()[0]
            ["HostConfig"]
            .clone()
    };
    let web = record("dns-web-1");
    assert_eq!(web["Dns"], serde_json::json!(["192.0.2.53"]));
    assert_eq!(web["DnsSearch"], serde_json::json!(["corp.example"]));
    assert_eq!(web["DnsOptions"], serde_json::json!(["timeout:2"]));
    assert_eq!(web["ExtraHosts"], serde_json::json!(["db:10.9.9.9"]));
    let api = record("dns-api-1");
    assert_eq!(api["Dns"], serde_json::json!(["192.0.2.53", "192.0.2.54"]));
    assert_eq!(
        api["DnsSearch"],
        serde_json::json!(["a.example", "b.example"])
    );
    assert_eq!(
        api["ExtraHosts"],
        serde_json::json!(["db:10.9.9.9", "v6:2001:db8::9"])
    );
    // Both are on the project network, so the resolver stays in front.
    let hosts = generated(&f, "dns-api-1", "hosts");
    assert!(
        hosts.ends_with("10.9.9.9\tdb\n2001:db8::9\tv6\n"),
        "{hosts}"
    );
    compose(&["down"]);
}

// Compose `driver_opts` make host-folder volumes, as `volume create -o`
// does: `type: none`, `o: bind` and an absolute `device`.
#[test]
fn compose_driver_opts_make_host_folder_volumes() {
    let f = Fixture::new();
    let project = f.root.path().join("project");
    let folder = f.root.path().join("folder");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("note.txt"), "mine").unwrap();
    let file = project.join("compose.yaml");
    let write = |device: &std::path::Path| {
        fs::write(
            &file,
            format!(
                "services:\n  web:\n    image: fixture\n    volumes: ['data:/data']\nvolumes:\n  data:\n    driver: local\n    driver_opts:\n      type: none\n      o: bind\n      device: {}\n",
                device.display()
            ),
        )
        .unwrap();
    };
    write(&folder);
    let compose = |args: &[&str]| {
        let mut all = vec!["compose", "-p", "demo", "-f", file.to_str().unwrap()];
        all.extend(args);
        f.run(&all)
    };
    let up = compose(&["up", "-d"]);
    assert!(
        up.status.success(),
        "{}",
        String::from_utf8_lossy(&up.stderr)
    );
    let inspected: serde_json::Value =
        serde_json::from_str(&f.ok(&["volume", "inspect", "demo_data"])).unwrap();
    assert_eq!(
        inspected[0]["Options"],
        serde_json::json!({"type": "none", "o": "bind", "device": folder.display().to_string()})
    );
    assert_eq!(inspected[0]["Labels"]["com.docker.compose.volume"], "data");
    let spec: serde_json::Value = serde_json::from_slice(
        &fs::read(f.home().join("containers/demo-web-1/config.json")).unwrap(),
    )
    .unwrap();
    let data = spec["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["destination"] == "/data")
        .unwrap()
        .clone();
    assert_eq!(data["source"], folder.to_str().unwrap());

    // The volume exists with that folder, so another folder is refused.
    let elsewhere = f.root.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    write(&elsewhere);
    assert!(compose(&["down"]).status.success());
    let changed = compose(&["up", "-d"]);
    let stderr = String::from_utf8_lossy(&changed.stderr);
    assert!(
        stderr.contains("volume demo_data exists with other driver options; remove it (bocker compose down --volumes, or bocker volume rm demo_data) to create it from the Compose file"),
        "{stderr}"
    );
    write(&folder);
    assert!(compose(&["down", "--volumes"]).status.success());
    assert!(!volume_names(&f).contains(&"demo_data".to_owned()));
    assert_eq!(
        fs::read_to_string(folder.join("note.txt")).unwrap(),
        "mine",
        "down --volumes leaves the folder"
    );
}

#[test]
fn compose_refuses_volume_options_it_cannot_mount() {
    let f = Fixture::new();
    let project = f.root.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("compose.yaml");
    let check = |volume: &str, want: &str| {
        fs::write(
            &file,
            format!("services:\n  web:\n    image: fixture\n    volumes: ['data:/data']\nvolumes:\n  data:\n{volume}"),
        )
        .unwrap();
        let out = f.run(&[
            "compose",
            "-p",
            "demo",
            "-f",
            file.to_str().unwrap(),
            "up",
            "-d",
        ]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && stderr.contains(want),
            "{volume}: {stderr}"
        );
    };
    check(
        "    driver: nfs\n",
        "volume data: unsupported volume driver \"nfs\"",
    );
    check(
        "    driver_opts:\n      type: nfs\n      device: ':/x'\n",
        "volume data: only host-folder volumes are supported",
    );
    check(
        "    driver_opts:\n      type: none\n      o: bind\n      device: ./data\n",
        "volume data: volume device must be an absolute path, not \"./data\"",
    );
    assert!(volume_names(&f).is_empty(), "nothing was created");
}

/// A mounted cgroup v2 hierarchy: the host's own, or a hybrid host's.
fn cgroup_v2() -> &'static str {
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
    ["/sys/fs/cgroup", "/sys/fs/cgroup/unified"]
        .into_iter()
        .find(|path| {
            mounts.lines().any(|line| {
                let fields: Vec<_> = line.split(' ').collect();
                fields[1] == *path && fields[2] == "cgroup2"
            })
        })
        .expect("a cgroup v2 mount")
}

#[test]
fn a_failed_start_on_a_cgroup_v1_host_says_containers_need_cgroup_v2() {
    let f = Fixture::new();
    let explanation = "Bocker containers need cgroup v2";
    // A directory that isn't a cgroup v2 mount, as on a cgroup v1 host.
    let v1 = tempfile::tempdir().unwrap();
    let start = |root: &str, args: &[&str]| {
        let output = f
            .command(args)
            .env("BOCKER_CGROUP_ROOT_PATH", root)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    f.ok(&["create", "--name", "refused", "fixture"]);
    let v1_path = v1.path().to_str().unwrap();

    let (code, detached) = start(v1_path, &["start", "refused"]);
    assert_ne!(code, Some(0));
    assert!(detached.contains("see bocker logs refused"), "{detached}");
    assert!(detached.contains(explanation), "{detached}");
    assert!(detached.contains(v1_path), "{detached}");

    let (code, attached) = start(v1_path, &["start", "--attach", "refused"]);
    assert_eq!(code, Some(1));
    assert!(attached.contains("failed to create cgroup"), "{attached}");
    assert_eq!(attached.matches(explanation).count(), 1, "{attached}");

    // With cgroup v2, the failure has another cause.
    for args in [&["start", "refused"][..], &["start", "--attach", "refused"]] {
        let (code, other) = start(cgroup_v2(), args);
        assert_ne!(code, Some(0));
        assert!(!other.contains("cgroup v2"), "{other}");
    }

    // A workload that ran and failed isn't a cgroup problem.
    f.ok(&["create", "--name", "exits", "fixture"]);
    let (code, ran) = start(v1_path, &["start", "--attach", "exits"]);
    assert_eq!(code, Some(37));
    assert!(!ran.contains("cgroup v2"), "{ran}");
}

#[test]
fn a_finished_test_leaves_no_monitor_or_workload_running() {
    let f = Fixture::new();
    f.ok(&["run", "-d", "--name", "attached", "fixture"]);
    let root = f.root.path().to_str().unwrap().to_owned();
    let running = || {
        fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter_map(|entry| fs::read(entry.path().join("cmdline")).ok())
            .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
            .filter(|line| line.contains(&root))
            .collect::<Vec<_>>()
    };
    assert!(!running().is_empty());
    drop(f);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !running().is_empty() {
        assert!(Instant::now() < deadline, "still running: {:?}", running());
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn compose_up_passes_interpolated_values_and_env_files_to_the_container() {
    let f = Fixture::new();
    let project = f.root.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let context = f.root.path().join("with-env");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM fixture\nENV CLEARED=image KEPT=image\n",
    )
    .unwrap();
    f.ok(&["build", "-t", "with-env", context.to_str().unwrap()]);
    let file = project.join("compose.yaml");
    fs::write(
        &file,
        "services:\n  web:\n    image: ${IMAGE}\n    command: [serve, '${LEVEL}', '$$HOME']\n    env_file: web.env\n    network_mode: none\n    environment: [LEVEL, 'A=${LEVEL}', CLEARED]\n",
    )
    .unwrap();
    fs::write(project.join(".env"), "IMAGE=with-env\nLEVEL=010\n").unwrap();
    fs::write(project.join("web.env"), "A=file\nB=file\n").unwrap();
    f.ok(&[
        "compose",
        "-p",
        "demo",
        "-f",
        file.to_str().unwrap(),
        "up",
        "-d",
    ]);
    let config = &inspect(&f, "demo-web-1")["Config"];
    assert_eq!(config["Cmd"], serde_json::json!(["serve", "010", "$HOME"]));
    let env: Vec<&str> = config["Env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for expected in ["LEVEL=010", "A=010", "B=file", "KEPT=image"] {
        assert!(env.contains(&expected), "{expected}: {env:?}");
    }
    assert!(!env.iter().any(|v| v.starts_with("CLEARED")), "{env:?}");
}

/// A project whose services run without a network, in containers named after
/// the services, for the tests of dependency conditions.
struct Dependent {
    f: Fixture,
    file: std::path::PathBuf,
}

/// A health check that runs often and gives up at the first failure.
const CHECK: &str = "healthcheck: { test: probe, interval: 100ms, retries: 1 }";

impl Dependent {
    /// `web` depends on `dep` under `condition`; `dep` has `options` too.
    fn new(condition: &str, options: &str) -> Self {
        let f = Fixture::new();
        let file = f.root.path().join("compose.yaml");
        let project = Self { f, file };
        project.write(condition, options);
        project.set("web.hold", "");
        project
    }

    fn write(&self, condition: &str, options: &str) {
        let options = if options.is_empty() {
            String::new()
        } else {
            format!("    {options}\n")
        };
        fs::write(
            &self.file,
            format!(
                "services:\n  web:\n    image: fixture\n    container_name: web\n    network_mode: none\n    depends_on: {{ dep: {{ {condition} }} }}\n  dep:\n    image: fixture\n    container_name: dep\n    network_mode: none\n{options}"
            ),
        )
        .unwrap();
    }

    /// Controls the stand-in runtime (`dep.hold`, `dep.probe-exit`).
    fn set(&self, name: &str, value: &str) {
        fs::write(self.f.home().join(name), value).unwrap();
    }

    fn spawn(&self) -> std::process::Child {
        self.f
            .command(&["compose", "-p", "demo", "-f", self.file.to_str().unwrap()])
            .args(["up", "-d"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Runs `up -d`, which must end by itself: exit status, stdout, stderr.
    fn up(&self) -> (i32, String, String) {
        finish(self.spawn())
    }

    fn exists(&self, container: &str) -> bool {
        self.f.home().join("containers").join(container).exists()
    }
}

fn finish(mut child: std::process::Child) -> (i32, String, String) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let output = child.wait_with_output().unwrap();
            panic!("up did not finish: {output:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn compose_waits_until_a_dependency_is_healthy() {
    let p = Dependent::new(
        "condition: service_healthy",
        "healthcheck: { test: probe, interval: 100ms, retries: 1000 }",
    );
    p.set("dep.hold", "");
    p.set("dep.probe-exit", "1");
    let mut up = p.spawn();
    eventually("the dependency", || {
        fs::read_to_string(p.f.home().join("trace")).is_ok_and(|t| t.contains("exec dep\n"))
    });
    thread::sleep(Duration::from_millis(500));
    assert!(up.try_wait().unwrap().is_none(), "up did not wait");
    assert_eq!(runs(&p.f, "web"), 0);
    p.set("dep.probe-exit", "0");
    let (code, stdout, stderr) = finish(up);
    assert_eq!((code, stdout.as_str()), (0, "dep\nweb\n"), "{stderr}");
    assert_eq!(stderr, "Container dep Waiting\nContainer dep Healthy\n");
    assert_eq!(runs(&p.f, "web"), 1);

    // A dependency that is healthy already holds nothing up.
    let began = Instant::now();
    let (code, _, stderr) = p.up();
    assert_eq!(code, 0, "{stderr}");
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!((runs(&p.f, "dep"), runs(&p.f, "web")), (1, 1));
    p.f.ok(&["stop", "dep", "web"]);
}

#[test]
fn compose_fails_when_a_dependency_becomes_unhealthy_or_exits() {
    let p = Dependent::new("condition: service_healthy", CHECK);
    p.set("dep.hold", "");
    p.set("dep.probe-exit", "1");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("dependency failed to start: container dep is unhealthy"),
        "{stderr}"
    );
    assert_eq!(runs(&p.f, "web"), 0);
    assert!(!p.exists("dep"), "the new container was not rolled back");

    // It exits before its first health check.
    p.write(
        "condition: service_healthy",
        "healthcheck: { test: probe, interval: 1m }",
    );
    p.set("dep.run-exit", "3");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("dependency failed to start: container dep exited (3)"),
        "{stderr}"
    );
    assert_eq!(runs(&p.f, "web"), 0);
}

#[test]
fn compose_judges_a_restarted_dependency_by_its_new_health() {
    let p = Dependent::new("condition: service_healthy", CHECK);
    p.set("dep.hold", "");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 0, "{stderr}");
    p.f.ok(&["stop", "dep", "web"]);
    p.set("dep.probe-exit", "1");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("container dep is unhealthy"), "{stderr}");
    assert_eq!(runs(&p.f, "web"), 1);
    // Containers from an earlier up are not rolled back.
    assert!(p.exists("dep") && p.exists("web"));
    p.f.ok(&["stop", "dep"]);
}

#[test]
fn compose_refuses_a_healthy_condition_without_a_health_check() {
    let p = Dependent::new("condition: service_healthy", "");
    p.set("dep.hold", "");
    for options in ["", "healthcheck: { disable: true }"] {
        p.write("condition: service_healthy", options);
        let (code, _, stderr) = p.up();
        assert_eq!(code, 1, "{stderr}");
        assert!(
            stderr.contains(
                "dependency failed to start: container dep has no healthcheck configured"
            ),
            "{options}: {stderr}"
        );
        assert_eq!(runs(&p.f, "web"), 0);
    }
    // The image's own check counts.
    let context = p.f.root.path().join("health");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM fixture\nHEALTHCHECK --interval=100ms CMD [\"probe\"]\n",
    )
    .unwrap();
    p.f.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
    p.write("condition: service_healthy", "");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 0, "{stderr}");
    p.f.ok(&["stop", "dep", "web"]);
}

#[test]
fn compose_waits_until_a_dependency_completes() {
    let p = Dependent::new("condition: service_completed_successfully", "");
    p.set("dep.run-exit", "0");
    for expected in 1..=2 {
        // A finished one-shot service runs again on every up, as in Docker.
        let (code, stdout, stderr) = p.up();
        assert_eq!((code, stdout.as_str()), (0, "dep\nweb\n"), "{stderr}");
        assert_eq!(stderr, "Container dep Waiting\nContainer dep Exited\n");
        assert_eq!((runs(&p.f, "dep"), runs(&p.f, "web")), (expected, 1));
        let trace = p.f.trace();
        assert!(trace.find("run dep").unwrap() < trace.find("run web").unwrap());
    }
    p.f.ok(&["stop", "web"]);
    p.set("dep.run-exit", "3");
    let (code, _, stderr) = p.up();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("service \"dep\" didn't complete successfully: exit 3"),
        "{stderr}"
    );
    assert_eq!(runs(&p.f, "web"), 1);
}

#[test]
fn compose_waits_through_automatic_restarts_of_a_dependency() {
    let p = Dependent::new(
        "condition: service_completed_successfully",
        "restart: on-failure",
    );
    p.set("dep.run-exit", "3");
    let up = p.spawn();
    eventually("a restart", || {
        p.f.home().join("trace").exists() && runs(&p.f, "dep") >= 2
    });
    p.set("dep.run-exit", "0");
    let (code, _, stderr) = finish(up);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(runs(&p.f, "web"), 1);
    p.f.ok(&["stop", "web"]);
}

#[test]
fn compose_continues_without_an_optional_dependency() {
    let p = Dependent::new("condition: service_healthy, required: false", CHECK);
    p.set("dep.hold", "");
    p.set("dep.probe-exit", "1");
    let (code, stdout, stderr) = p.up();
    assert_eq!((code, stdout.as_str()), (0, "dep\nweb\n"), "{stderr}");
    assert!(
        stderr.contains(
            "bocker: warning: optional dependency \"dep\" failed to start: container dep is unhealthy"
        ),
        "{stderr}"
    );
    p.f.ok(&["stop", "dep", "web"]);
}

#[test]
fn compose_stops_waiting_when_the_dependency_disappears() {
    let p = Dependent::new(
        "condition: service_healthy",
        "healthcheck: { test: probe, interval: 100ms, retries: 1000 }",
    );
    p.set("dep.hold", "");
    p.set("dep.probe-exit", "1");
    let up = p.spawn();
    eventually("the first probe", || {
        fs::read_to_string(p.f.home().join("trace")).is_ok_and(|t| t.contains("exec dep\n"))
    });
    p.f.ok(&["rm", "--force", "dep"]);
    let (code, _, stderr) = finish(up);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("dependency failed to start: container dep "),
        "{stderr}"
    );
    assert_eq!(runs(&p.f, "web"), 0);
}

#[test]
fn compose_up_starts_active_and_named_services_and_down_removes_them_all() {
    let f = Fixture::new();
    let file = f.root.path().join("compose.yaml");
    let service = |name: &str, more: &str| {
        format!(
            "  {name}: {{ image: fixture, container_name: {name}, network_mode: none{more} }}\n"
        )
    };
    fs::write(
        &file,
        format!(
            "services:\n{}{}{}{}{}",
            service("web", ", depends_on: { db: { required: false } }"),
            service("db", ", profiles: [data]"),
            // Its missing dependency matters only while its profile is on.
            service("broken", ", profiles: [broken], depends_on: [missing]"),
            // Naming a service turns on its profiles, so `admin` finds `db`.
            service("admin", ", profiles: [data, tools], depends_on: [db]"),
            service("other", ", profiles: [tools]"),
        ),
    )
    .unwrap();
    let compose = |args: &[&str]| {
        let mut all = vec!["compose", "-p", "demo", "-f", file.to_str().unwrap()];
        all.extend(args);
        f.ok(&all)
    };
    assert_eq!(compose(&["up", "-d"]), "web\n");
    assert_eq!(compose(&["up", "-d", "admin"]), "db\nadmin\n");
    assert_eq!(compose(&["up", "-d", "other"]), "other\n");
    let names = |text: &str| {
        text.lines()
            .skip(1)
            .map(|line| line.split_whitespace().next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_aligned(
        &compose(&["ps"]),
        &[
            "NAME", "IMAGE", "COMMAND", "SERVICE", "CREATED", "STATUS", "PORTS",
        ],
    );
    assert_eq!(names(&compose(&["ps"])), ["admin", "db", "other", "web"]);
    assert_eq!(compose(&["ps", "--services"]), "admin\ndb\nother\nweb\n");
    compose(&["down"]);
    assert_eq!(names(&compose(&["ps"])), Vec::<String>::new());
    assert!(!f.home().join("containers/admin").exists());
    // With its profile on, the optional dependency starts first.
    assert_eq!(
        compose(&["--profile", "data", "up", "-d", "web"]),
        "db\nweb\n"
    );
    compose(&["down"]);
    assert!(!f.home().join("containers/db").exists());
}

#[test]
fn start_refreshes_the_init_mount_and_wraps_the_command_once() {
    let f = Fixture::new();
    f.ok(&["create", "--init", "--name", "service", "fixture"]);
    let path = f.home().join("containers/service/config.json");
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    let mut spec = read();
    for mount in spec["mounts"].as_array_mut().unwrap() {
        if mount["destination"] == "/sbin/docker-init" {
            // As after an npm upgrade that moved Bocker.
            mount["source"] = "/old/version/bocker".into();
        }
    }
    fs::write(&path, spec.to_string()).unwrap();
    for _ in 0..2 {
        f.ok(&["restart", "service"]);
        let spec = read();
        assert_eq!(
            spec["process"]["args"],
            serde_json::json!(["/sbin/docker-init", "--", "/payload"])
        );
        let sources: Vec<_> = spec["mounts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|mount| mount["destination"] == "/sbin/docker-init")
            .map(|mount| mount["source"].as_str().unwrap().to_owned())
            .collect();
        let binary = f.root.path().join("bocker").canonicalize().unwrap();
        assert_eq!(sources, [binary.to_str().unwrap()]);
    }
    assert_eq!(
        f.ok(&["ps", "--no-trunc", "--format", "{{.Command}}"]),
        "\"/payload\"\n"
    );
}

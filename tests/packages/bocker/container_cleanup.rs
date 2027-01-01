//! What is left of a container after its end: its exit status, its events, and
//! with `--rm` nothing, also when its client is gone.

mod stand_in;

use std::{
    fs,
    io::Read,
    os::fd::FromRawFd,
    path::PathBuf,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

use stand_in::Engine;

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(10), "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The actions of a container's events, with the exit status of `die`.
fn events(engine: &Engine, name: &str) -> Vec<String> {
    let filter = format!("container={name}");
    let format = "{{.Action}} {{.Actor.Attributes.exitCode}}";
    let args = ["events", "--since", "1h", "--until", "0s", "--format"];
    engine
        .ok(&[&args[..], &[format, "--filter", &filter]].concat())
        .lines()
        .map(|line| line.replace("<no value>", "").trim().to_owned())
        .collect()
}

fn status(engine: &Engine, name: &str) -> String {
    let filter = format!("name={name}");
    let args = ["ps", "-a", "--filter", &filter, "--format", "{{.Status}}"];
    engine.ok(&args).trim().to_owned()
}

/// Waits for the end of a removal, whose event comes after the folder is gone.
fn removed(engine: &Engine, name: &str) {
    eventually(name, || {
        events(engine, name)
            .iter()
            .any(|action| action == "destroy")
    });
    assert_eq!(status(engine, name), "");
}

/// A workload that ends with status 4 once its file is there.
struct Workload {
    end: PathBuf,
    script: String,
}

impl Workload {
    fn new(engine: &Engine, name: &str) -> Self {
        let end = engine.path(&format!("{name}.end"));
        let script = format!(
            "while [ ! -e '{}' ]; do sleep 0.05; done; exit 4",
            end.display()
        );
        Self { end, script }
    }

    fn end(&self) {
        fs::write(&self.end, "").unwrap();
    }
}

/// Starts a client, and waits until its container runs.
fn client(engine: &Engine, name: &str, args: &[&str], input: Stdio) -> Child {
    let child = engine
        .command(args)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    eventually("the container runs", || {
        status(engine, name).starts_with("Up")
    });
    // The client takes signals a moment later.
    thread::sleep(Duration::from_millis(200));
    child
}

fn run<'a>(options: &[&'a str], name: &'a str, script: &'a str) -> Vec<&'a str> {
    let shell = ["--name", name, "fixture", "/bin/sh", "-c", script];
    [&["run"], options, &shell].concat()
}

/// The side of a terminal that a person has, and the one of a program.
fn terminal() -> (fs::File, fs::File) {
    let (mut near, mut far) = (0, 0);
    let none = std::ptr::null_mut();
    let opened = unsafe { libc::openpty(&mut near, &mut far, none, none.cast(), none.cast()) };
    assert_eq!(opened, 0);
    for fd in [near, far] {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    unsafe { (fs::File::from_raw_fd(near), fs::File::from_raw_fd(far)) }
}

fn signal(child: &Child, number: i32) {
    unsafe { libc::kill(child.id() as i32, number) };
}

fn give_up(child: &mut Child) {
    for _ in 0..3 {
        assert!(child.try_wait().unwrap().is_none());
        signal(child, libc::SIGINT);
        thread::sleep(Duration::from_millis(200));
    }
    let mut ended = None;
    eventually("the client gives up", || {
        ended = child.try_wait().unwrap();
        ended.is_some()
    });
    assert_eq!(ended.unwrap().code(), Some(1));
    let mut error = String::new();
    let mut stderr = child.stderr.take().unwrap();
    stderr.read_to_string(&mut error).unwrap();
    assert!(error.contains("got 3 SIGTERM/SIGINTs"), "{error}");
}

/// Signals reach the workload of the stand-in only as its end, so these leave
/// it alone.
fn ignore_signals(engine: &Engine) {
    let (runtime, real) = (engine.path("youki"), engine.path("stand-in"));
    fs::rename(&runtime, &real).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$3\" = kill ]; then exit 0; fi\nexec '{}' \"$@\"\n",
        real.display()
    );
    fs::write(&runtime, script).unwrap();
    fs::set_permissions(&runtime, fs::metadata(&real).unwrap().permissions()).unwrap();
}

#[test]
fn a_container_outlives_its_killed_client_and_keeps_its_exit_status() {
    let engine = Engine::new();
    let workload = Workload::new(&engine, "kept");
    let args = run(&[], "kept", &workload.script);
    let mut child = client(&engine, "kept", &args, Stdio::null());
    child.kill().unwrap();
    child.wait().unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(status(&engine, "kept").starts_with("Up"));
    workload.end();
    eventually("its end is known", || {
        status(&engine, "kept").starts_with("Exited (4)")
    });
    assert_eq!(engine.ok(&["wait", "kept"]), "4\n");
    assert_eq!(events(&engine, "kept"), ["create", "start", "die 4"]);
    engine.ok(&["rm", "kept"]);
}

#[test]
fn rm_removes_a_container_whose_client_is_gone() {
    let engine = Engine::new();
    ignore_signals(&engine);
    for (name, tty, killed) in [
        ("killed", false, true),
        ("given-up", false, false),
        ("killed-tty", true, true),
        ("given-up-tty", true, false),
    ] {
        let workload = Workload::new(&engine, name);
        let (_near, far) = terminal();
        let (options, input): (&[&str], _) = if tty {
            (&["--rm", "-it"], far.into())
        } else {
            (&["--rm"], Stdio::null())
        };
        let args = run(options, name, &workload.script);
        let mut child = client(&engine, name, &args, input);
        if killed {
            child.kill().unwrap();
            child.wait().unwrap();
        } else {
            give_up(&mut child);
        }
        assert!(status(&engine, name).starts_with("Up"), "{name}");
        workload.end();
        removed(&engine, name);
        let seen = events(&engine, name);
        assert_eq!(seen[seen.len() - 2..], ["die 4", "destroy"], "{name}");
    }
}

#[test]
fn an_attached_start_also_removes_a_container_made_with_rm() {
    let engine = Engine::new();
    let workload = Workload::new(&engine, "made");
    let args = run(&["--rm"], "made", &workload.script);
    engine.ok(&[&["create"], &args[1..]].concat());
    let mut child = client(&engine, "made", &["start", "-a", "made"], Stdio::null());
    child.kill().unwrap();
    child.wait().unwrap();
    workload.end();
    removed(&engine, "made");
}

/// The kernel doesn't end the other processes in a PID namespace of the host.
#[test]
fn processes_in_a_shared_namespace_end_when_the_client_is_gone() {
    let engine = Engine::new();
    let workload = Workload::new(&engine, "shared");
    let root = engine.path("cgroups");
    let folder = root.join("up/shared");
    let script = format!(": > {}/cgroup.procs; {}", folder.display(), workload.script);
    fs::create_dir(&root).unwrap();
    let options = ["--pid=host", "--cgroup-parent", "/up"];
    let mut child = engine
        .command(&run(&options, "shared", &script))
        .env("BOCKER_CGROUP_ROOT_PATH", &root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    eventually("the workload runs", || folder.join("cgroup.procs").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    workload.end();
    engine.ok(&["wait", "shared"]);
    let ended = fs::read_to_string(folder.join("cgroup.kill"));
    assert_eq!(ended.unwrap(), "1");
}

/// As in Docker, `stop` comes just before `die`, also when a process that
/// keeps the output open delays the end.
#[test]
fn stop_comes_before_die() {
    let engine = Engine::new();
    let state = engine.path("store/runtime/slow/state");
    let script = format!(
        "while ! grep -q stopped '{}'; do sleep 0.05; done; sleep 30 & exit 4",
        state.display()
    );
    engine.ok(&run(&["-d"], "slow", &script));
    engine.ok(&["stop", "slow"]);
    assert_eq!(
        events(&engine, "slow"),
        ["create", "start", "kill", "stop", "die 4"]
    );
}

#[test]
fn a_removed_container_has_all_its_events() {
    let engine = Engine::new();
    for turn in 0..5 {
        let forced = format!("forced-{turn}");
        engine.start(&forced);
        engine.ok(&["rm", "-f", &forced]);
        assert_eq!(
            events(&engine, &forced),
            ["create", "start", "kill", "die 0", "destroy"]
        );
        let stopped = format!("stopped-{turn}");
        engine.ok(&["run", "-d", "--rm", "--name", &stopped, "fixture"]);
        engine.ok(&["stop", &stopped]);
        removed(&engine, &stopped);
        assert_eq!(
            events(&engine, &stopped),
            ["create", "start", "kill", "stop", "die 0", "destroy"]
        );
    }
}

/// A `stop` that is gone before the container ends didn't stop it.
#[test]
fn an_interrupted_stop_leaves_no_event() {
    let engine = Engine::new();
    let workload = Workload::new(&engine, "stubborn");
    engine.ok(&run(&["-d"], "stubborn", &workload.script));
    ignore_signals(&engine);
    let args = ["stop", "-t", "60", "stubborn"];
    let mut stop = client(&engine, "stubborn", &args, Stdio::null());
    eventually("the signal", || {
        events(&engine, "stubborn").contains(&"kill".into())
    });
    stop.kill().unwrap();
    stop.wait().unwrap();
    workload.end();
    engine.ok(&["wait", "stubborn"]);
    assert_eq!(
        events(&engine, "stubborn"),
        ["create", "start", "kill", "die 4"]
    );
}

/// A container keeps its folder when it is renamed, and another one can get
/// its old name.
#[test]
fn a_renamed_container_keeps_its_own_events() {
    let engine = Engine::new();
    engine.start("old");
    engine.ok(&["rename", "old", "new"]);
    engine.ok(&["create", "--name", "old", "fixture"]);
    engine.ok(&["stop", "new"]);
    assert_eq!(events(&engine, "new"), ["rename", "kill", "stop", "die 0"]);
    assert_eq!(events(&engine, "old"), ["create", "start", "create"]);
}

//! `--log-driver`, `--log-opt`, `-a` and `--health-start-interval` of `run`
//! and `create`. The expected output and statuses are those of Docker
//! 29.10.2, except where Bocker refuses an option.

mod stand_in;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Output, Stdio},
};

use serde_json::{Value, json};
use stand_in::Engine;

/// Runs a shell command in the foreground, with text as its input.
fn run(engine: &Engine, options: &[&str], script: &str, input: &str) -> Output {
    let program = ["fixture", "/bin/sh", "-c", script];
    let mut client = engine
        .command(&[&["run", "--name", "c"], options, &program].concat())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A client that refuses its options reads no input.
    let _ = client.stdin.take().unwrap().write_all(input.as_bytes());
    client.wait_with_output().unwrap()
}

fn inspect(engine: &Engine, name: &str) -> Value {
    serde_json::from_str::<Value>(&engine.ok(&["inspect", name])).unwrap()[0].take()
}

/// All that the store keeps of a container's output.
fn kept(engine: &Engine, name: &str) -> Vec<u8> {
    let folder = engine.path("store/containers").join(name);
    let mut all = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap().starts_with("output") {
            all.extend(fs::read(entry.path()).unwrap());
        }
    }
    all
}

const COUNT: &str = "i=0; while [ $i -lt 300 ]; do echo line-$i; i=$((i+1)); done";

#[test]
fn the_kept_output_has_the_size_that_was_asked_for() {
    let engine = Engine::new();
    let all: String = (0..300).map(|i| format!("line-{i}\n")).collect();
    let options = ["--log-opt", "max-size=1k", "--log-opt", "max-file=2"];
    for (name, mode) in [("front", vec![]), ("back", vec!["-d"])] {
        let program = ["--name", name, "fixture", "/bin/sh", "-c", COUNT];
        let shown = engine.ok(&[&["run"], &mode[..], &options, &program].concat());
        engine.ok(&["wait", name]);
        if mode.is_empty() {
            assert_eq!(shown, all);
        }
        // Only the last lines, each of them whole.
        let logs = engine.ok(&["logs", name]);
        assert!(all.ends_with(&logs) && logs.starts_with("line-"), "{logs}");
        assert!(logs.contains("line-299\n") && !logs.contains("line-0\n"));
        assert!((1000..=2100).contains(&kept(&engine, name).len()));
        assert_eq!(engine.ok(&["logs", "-n", "1", name]), "line-299\n");
    }
    assert_eq!(
        inspect(&engine, "back")["HostConfig"]["LogConfig"],
        json!({"Type": "json-file", "Config": {"max-size": "1k", "max-file": "2"}})
    );
}

#[test]
fn who_follows_the_output_gets_all_of_it() {
    let engine = Engine::new();
    let options = [
        "--log-opt=max-size=200",
        "--log-opt=max-file=20",
        "fixture",
        "/bin/sh",
        "-c",
    ];
    let script =
        "read go; i=0; while [ $i -lt 30 ]; do echo line-$i; i=$((i+1)); /bin/sleep 0.01; done";
    engine.ok(&[&["run", "-di", "--name", "c"], &options[..], &[script]].concat());
    let mut follow = engine
        .command(&["logs", "-f", "c"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut attach = engine
        .command(&["attach", "c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    attach.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    let all: Vec<String> = (0..30).map(|i| format!("line-{i}")).collect();
    for client in [&mut follow, &mut attach] {
        let lines = BufReader::new(client.stdout.take().unwrap()).lines();
        assert_eq!(lines.map(Result::unwrap).collect::<Vec<_>>(), all);
        assert!(client.wait().unwrap().success());
    }
}

#[test]
fn without_a_log_driver_nothing_is_kept() {
    let engine = Engine::new();
    let front = run(&engine, &["--log-driver", "none"], "echo secret", "");
    assert_eq!(front.stdout, b"secret\n");
    let back = [
        "--log-driver=none",
        "--name",
        "back",
        "fixture",
        "/bin/sh",
        "-c",
    ];
    engine.ok(&[&["run", "-di"], &back[..], &["read go; echo secret"]].concat());
    // `attach` still shows it.
    let mut attach = engine
        .command(&["attach", "back"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    attach.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    assert_eq!(attach.wait_with_output().unwrap().stdout, b"secret\n");
    for name in ["c", "back"] {
        assert!(kept(&engine, name).is_empty());
        let (status, error) = engine.error(&["logs", name]);
        assert_eq!(status, 1);
        assert!(error.contains("does not support reading"), "{error}");
        let config = inspect(&engine, name)["HostConfig"]["LogConfig"].take();
        assert_eq!(config, json!({"Type": "none", "Config": {}}));
    }
}

#[test]
fn log_options_are_checked_before_the_container_is_made() {
    let engine = Engine::new();
    for (options, reason) in [
        (&["--log-driver=syslog"][..], "json-file, local or none"),
        (
            &["--log-driver=none", "--log-opt=max-size=1k"],
            "driver none",
        ),
        (&["--log-opt=max-size=x"], "max-size"),
        (&["--log-opt=max-size=0"], "positive"),
        (&["--log-opt=max-file=0"], "less than 1"),
        (&["--log-opt=max-file=x"], "max-file"),
        (&["--log-opt=compress=true"], "compress"),
        (&["--log-opt=tag=x"], "not supported"),
        (&["--log-opt=bad=1"], "unknown log opt 'bad'"),
    ] {
        let (status, error) = engine.error(&[&["run"], options, &["fixture"]].concat());
        assert_eq!(status, 125, "{options:?}");
        assert!(error.contains(reason), "{options:?}: {error}");
    }
    assert_eq!(engine.ok(&["ps", "-aq"]), "");
    for options in [
        &["--log-driver="][..],
        &["--log-driver=local"],
        &[
            "--log-opt=max-size=1k",
            "--log-opt=max-file=3",
            "--log-opt=compress=true",
        ],
    ] {
        engine.ok(&[&["create"], options, &["fixture"]].concat());
    }
}

#[test]
fn attach_chooses_the_streams_that_are_shown() {
    let engine = Engine::new();
    let script = "read x; echo \"got $x\"; echo err >&2; exit 3";
    // The output, and what `inspect` says of stdin, stdout and stderr.
    for (options, stdout, stderr, streams) in [
        (&[][..], "got \n", "err\n", [false, true, true]),
        (&["-a", "stdout"], "got \n", "", [false, true, false]),
        (&["-a", "STDERR"], "", "err\n", [false, false, true]),
        (&["-a", "stdin"], "", "", [true, false, false]),
        (&["-i", "-a", "stdin"], "", "", [true, false, false]),
        (
            &["-i", "--attach=stdout"],
            "got hello\n",
            "",
            [true, true, false],
        ),
        (&["-i"], "got hello\n", "err\n", [true, true, true]),
    ] {
        let result = run(&engine, options, script, "hello\n");
        assert_eq!(result.status.code(), Some(3), "{options:?}");
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            stdout,
            "{options:?}"
        );
        assert_eq!(
            String::from_utf8(result.stderr).unwrap(),
            stderr,
            "{options:?}"
        );
        let config = inspect(&engine, "c")["Config"].take();
        let shown = ["AttachStdin", "AttachStdout", "AttachStderr"].map(|key| config[key] == true);
        assert_eq!(shown, streams, "{options:?}");
        // The logs have both.
        let logs = engine.run(&["logs", "c"]);
        assert!(logs.stdout.starts_with(b"got ") && logs.stderr == b"err\n");
        engine.ok(&["rm", "c"]);
    }
}

#[test]
fn attach_does_not_go_with_detach_or_other_streams() {
    let engine = Engine::new();
    let (status, error) = engine.error(&["run", "-d", "-a", "stdout", "fixture"]);
    assert_eq!(status, 1);
    assert!(error.contains("--attach and --detach"), "{error}");
    let (status, error) = engine.error(&["run", "-a", "bad", "fixture"]);
    assert_eq!(status, 125);
    assert!(error.contains("STDIN, STDOUT and STDERR"), "{error}");
    assert_eq!(engine.ok(&["ps", "-aq"]), "");

    engine.ok(&["run", "-d", "--name", "back", "fixture"]);
    assert_eq!(inspect(&engine, "back")["Config"]["AttachStdout"], false);
    engine.ok(&["create", "-a", "stderr", "--name", "made", "fixture"]);
    assert_eq!(inspect(&engine, "made")["Config"]["AttachStderr"], true);
}

#[test]
fn the_start_period_has_an_interval_of_its_own() {
    let engine = Engine::new();
    let health = ["--health-cmd", "x", "--health-start-interval"];
    let create = |name: &str, more: &[&str]| {
        let name = ["--name", name];
        engine.run(&[&["create"], &name[..], &health, more, &["fixture"]].concat())
    };
    assert!(create("c", &["1s500ms"]).status.success());
    let check = inspect(&engine, "c")["Config"]["Healthcheck"].take();
    assert_eq!(check["StartInterval"], 1_500_000_000_u64);
    for wrong in ["x", "1us"] {
        assert_eq!(create("d", &[wrong]).status.code(), Some(125));
    }

    // The first check comes long before the usual interval is over.
    let health = ["--health-cmd=exit 0", "--health-interval=1h"];
    let start = ["--health-start-period=1h", "--health-start-interval=50ms"];
    engine.ok(&[
        &["run", "-d", "--name", "h"],
        &health[..],
        &start,
        &["fixture"],
    ]
    .concat());
    let healthy = || inspect(&engine, "h")["State"]["Health"]["Status"] == "healthy";
    assert!((0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        healthy()
    }));
}

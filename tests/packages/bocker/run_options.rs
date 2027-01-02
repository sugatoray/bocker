//! Options of `run` and `create` that are about the container's identity and
//! life: `--rm`, `--hostname`, `--domainname`, `--cidfile`, `--annotation`
//! and `-q`. Also what Docker does without being asked: `HOSTNAME`, quotes in
//! `ps`, and the refusal of `-it` without a terminal.

mod stand_in;

use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use stand_in::Engine;

fn sh<'a>(options: &[&'a str], script: &'a str) -> Vec<&'a str> {
    [&["run"], options, &["fixture", "/bin/sh", "-c", script]].concat()
}

fn inspect(engine: &Engine, name: &str) -> Value {
    let text = engine.ok(&["inspect", name]);
    serde_json::from_str::<Value>(&text).unwrap()[0].take()
}

fn names(engine: &Engine) -> String {
    engine.ok(&["ps", "-a", "--format", "{{.Names}}"])
}

/// Waits until no container is left.
fn all_removed(engine: &Engine) {
    let began = Instant::now();
    while !names(engine).is_empty() {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{}",
            names(engine)
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_detached_run_can_remove_itself() {
    let engine = Engine::new();
    engine.ok(&sh(&["-d", "--rm", "--name", "brief"], "sleep 0.5"));
    assert_eq!(
        inspect(&engine, "brief")["HostConfig"]["AutoRemove"],
        json!(true)
    );
    assert_eq!(engine.ok(&["wait", "brief"]), "0\n");
    all_removed(&engine);
    // Also when it ends before the command does.
    for _ in 0..3 {
        engine.ok(&sh(&["-d", "--rm"], "exit 0"));
    }
    all_removed(&engine);
    // And when it is stopped.
    engine.ok(&["run", "-d", "--rm", "--name", "box", "fixture"]);
    engine.ok(&["stop", "-t", "1", "box"]);
    all_removed(&engine);
}

#[test]
fn a_detached_run_that_cannot_start_removes_its_container() {
    let engine = Engine::new();
    // The program of the runtime exits before it has a process.
    fs::write(engine.path("youki"), "#!/bin/sh\nexit 7\n").unwrap();
    engine.error(&["run", "-d", "--rm", "fixture"]);
    assert_eq!(names(&engine), "");
}

#[test]
fn a_created_container_can_remove_itself_after_its_run() {
    let engine = Engine::new();
    let create = |options: &[&str]| {
        let args = [
            &["create", "--rm", "--name", "once"],
            options,
            &["fixture", "/bin/sh", "-c", "echo hi; exit 4"],
        ]
        .concat();
        engine.ok(&args);
        assert_eq!(names(&engine), "once\n");
        assert_eq!(
            inspect(&engine, "once")["HostConfig"]["AutoRemove"],
            json!(true)
        );
    };
    create(&[]);
    engine.ok(&["start", "once"]);
    all_removed(&engine);
    // An attached start still shows the output and the status.
    for options in [&[][..], &["-i"], &["-it"]] {
        create(options);
        let attached = if options.is_empty() { "-a" } else { "-ai" };
        let result = engine.run(&["start", attached, "once"]);
        assert_eq!(result.status.code(), Some(4), "{options:?} {result:?}");
        assert_eq!(result.stdout, b"hi\n", "{options:?}");
        assert!(result.stderr.is_empty(), "{options:?} {result:?}");
        all_removed(&engine);
    }
    for command in ["create", "run"] {
        let (_, error) = engine.error(&[command, "--rm", "--restart", "always", "fixture"]);
        assert!(error.contains("--restart and --rm"), "{error}");
    }
    assert_eq!(names(&engine), "");
}

#[test]
fn hostname_and_domainname_reach_the_container() {
    let engine = Engine::new();
    let script = "echo \"$HOSTNAME\"";
    assert_eq!(engine.ok(&sh(&["--rm", "-h", "web"], script)), "web\n");
    assert_eq!(
        engine.ok(&sh(&["--rm", "--hostname=web.example.com"], script)),
        "web.example.com\n"
    );
    // Without the option, or with an empty one, it is the container's name.
    assert_eq!(engine.ok(&sh(&["--rm", "--name", "box"], script)), "box\n");
    assert_eq!(
        engine.ok(&sh(&["--rm", "-h", "", "--name", "box"], script)),
        "box\n"
    );
    // The caller's own variable wins.
    assert_eq!(
        engine.ok(&sh(&["--rm", "-h", "web", "-e", "HOSTNAME=mine"], script)),
        "mine\n"
    );

    engine.ok(&[
        "create",
        "--name",
        "named",
        "-h",
        "web",
        "--domainname",
        "example.com",
        "--add-host",
        "db:10.0.0.1",
        "-e",
        "A=b",
        "fixture",
    ]);
    let spec = fs::read(engine.path("store/containers/named/config.json")).unwrap();
    let spec: Value = serde_json::from_slice(&spec).unwrap();
    assert_eq!(spec["hostname"], "web");
    assert_eq!(spec["domainname"], "example.com");
    let config = &inspect(&engine, "named")["Config"];
    assert_eq!(config["Hostname"], "web");
    assert_eq!(config["Domainname"], "example.com");
    // Docker does not show the variable that it adds.
    let env = config["Env"].as_array().unwrap();
    assert!(env.contains(&json!("A=b")), "{env:?}");
    assert!(
        !env.iter()
            .any(|v| v.as_str().unwrap().starts_with("HOSTNAME")),
        "{env:?}"
    );

    let long = "a".repeat(65);
    for option in ["--hostname", "--domainname"] {
        let (_, error) = engine.error(&["create", option, &long, "fixture"]);
        assert!(error.contains("64"), "{error}");
    }
    // `-h` is the host name, and `--help` the help.
    for command in ["run", "create"] {
        let (_, error) = engine.error(&[command, "-h"]);
        assert!(error.contains("--hostname"), "{error}");
        let help = engine.ok(&[command, "--help"]);
        assert!(help.contains("-h, --hostname <NAME>"), "{help}");
        assert!(help.contains("  --help"), "{help}");
    }
}

#[test]
fn an_image_of_a_container_does_not_keep_what_bocker_added() {
    let engine = Engine::new();
    engine.ok(&["create", "-t", "--name", "box", "-e", "A=b", "fixture"]);
    engine.ok(&["commit", "box", "saved"]);
    let env = engine.ok(&["image", "inspect", "saved"]);
    assert!(env.contains("A=b"), "{env}");
    assert!(!env.contains("HOSTNAME="), "{env}");
    assert!(!env.contains("TERM="), "{env}");
}

#[test]
fn a_terminal_comes_with_its_type() {
    let engine = Engine::new();
    let script = "echo \"$TERM\"";
    let with = |options: &[&str]| {
        engine
            .command(&sh(options, script))
            .env_remove("TERM")
            .output()
            .unwrap()
            .stdout
    };
    assert_eq!(with(&["--rm", "-t"]), b"xterm\n");
    assert_eq!(with(&["--rm", "-t", "-e", "TERM=vt100"]), b"vt100\n");
    assert_ne!(with(&["--rm"]), b"xterm\n");
}

#[test]
fn cidfile_gets_the_id_of_a_new_container() {
    let engine = Engine::new();
    for (command, name) in [("run", "one"), ("create", "two")] {
        let file = engine.path(name);
        let path = file.to_str().unwrap();
        engine.ok(&[
            command,
            "--cidfile",
            path,
            "--name",
            name,
            "fixture",
            "/bin/sh",
            "-c",
            ":",
        ]);
        let id = fs::read_to_string(&file).unwrap();
        assert_eq!(id, inspect(&engine, name)["Id"].as_str().unwrap());
        assert_eq!(id.len(), 64);

        // A file that is there is never replaced.
        let (_, error) = engine.error(&[command, "--cidfile", path, "fixture"]);
        assert!(
            error.contains(path) && error.contains("container ID file"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), id);
    }
    assert_eq!(names(&engine).lines().count(), 2);

    // Without a container, there is no file.
    let file = engine.path("none");
    let path = file.to_str().unwrap();
    engine.error(&["create", "--cidfile", path, "--name", "one", "fixture"]);
    engine.error(&["run", "--cidfile", path, "--pull", "never", "missing"]);
    assert!(!file.exists());
    let (_, error) = engine.error(&["create", "--cidfile", "/nowhere/id", "fixture"]);
    assert!(error.contains("/nowhere/id"), "{error}");
    assert_eq!(names(&engine).lines().count(), 2);
    engine.ok(&["create", "--cidfile", "", "fixture"]);
}

#[test]
fn annotations_reach_the_runtime() {
    let engine = Engine::new();
    engine.ok(&[
        "create",
        "--name",
        "noted",
        "--annotation",
        "a.b=c=d",
        "--annotation",
        "bare",
        "--annotation",
        "x=1",
        "--annotation=x=2",
        "fixture",
    ]);
    let expected = json!({"a.b": "c=d", "bare": "", "x": "2"});
    let spec = fs::read(engine.path("store/containers/noted/config.json")).unwrap();
    let spec: Value = serde_json::from_slice(&spec).unwrap();
    assert_eq!(spec["annotations"], expected);
    assert_eq!(
        inspect(&engine, "noted")["HostConfig"]["Annotations"],
        expected
    );
    for empty in ["=v", ""] {
        let (_, error) = engine.error(&["create", "--annotation", empty, "fixture"]);
        assert!(error.contains("annotation"), "{error}");
    }
}

#[test]
fn ps_quotes_arguments_as_docker_does() {
    let engine = Engine::new();
    let create = |name: &str, command: &[&str]| {
        engine.ok(&[&["create", "--name", name, "fixture"], command].concat());
        engine.ok(&[
            "ps",
            "-a",
            "--no-trunc",
            "--filter",
            &format!("name={name}"),
            "--format",
            "{{.Command}}",
        ])
    };
    assert_eq!(
        create(
            "first",
            &["sh", "-c", "echo \"a b\"; x=1", "it's", "a\tb", ""]
        ),
        "\"sh -c 'echo \\\"a b\\\"; x=1' it's a\\tb \"\n"
    );
    assert_eq!(
        create(
            "second",
            &["a\x1bb\x01\x7f\x07\x08\x0c\x0b\r\n", "é", "x\\", " "]
        ),
        "\"a\\x1bb\\x01\\x7f\\a\\b\\f\\v\\r\\n é x\\\\ ' '\"\n"
    );
    // The name of the program has no quotes of its own.
    assert_eq!(
        create("third", &["/my program", "x"]),
        "\"/my program x\"\n"
    );
}

#[test]
fn a_terminal_needs_one_on_the_input() {
    let engine = Engine::new();
    engine.start("box");
    let before = names(&engine);
    let refused = [
        sh(&["-it"], "echo no"),
        sh(&["--rm", "-i", "-t"], "echo no"),
        vec!["exec", "-it", "box", "/bin/sh", "-c", "echo no"],
    ];
    for args in refused {
        let result = engine.run(&args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        assert!(result.stdout.is_empty(), "{args:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("stdin is not a terminal"), "{error}");
    }
    assert_eq!(names(&engine), before);

    // Each of the two alone, and both in the background, work without one.
    assert_eq!(engine.ok(&sh(&["--rm", "-t"], "echo yes")), "yes\n");
    assert_eq!(engine.ok(&sh(&["--rm", "-i"], "echo yes")), "yes\n");
    engine.ok(&sh(&["-dit"], "echo yes"));
    engine.ok(&["exec", "-t", "box", "/bin/sh", "-c", "echo yes"]);
    engine.ok(&["exec", "-d", "-it", "box", "/bin/sh", "-c", "echo yes"]);
}

#[test]
fn quiet_is_accepted_and_hides_the_pull() {
    let engine = Engine::new();
    for command in ["run", "create"] {
        for quiet in ["-q", "--quiet"] {
            let result = engine.run(&[command, quiet, "fixture", "/bin/sh", "-c", ":"]);
            assert!(result.status.success(), "{result:?}");
            assert!(result.stderr.is_empty(), "{result:?}");
        }
    }
}

/// A process hands the signals that it ignores down to the ones it starts, and
/// a shell can't `trap` those. A script ignores SIGINT for what it starts with
/// `&`, and nohup ignores SIGHUP.
#[test]
fn a_container_does_not_ignore_the_signals_that_the_caller_ignores() {
    let engine = Engine::new();
    let ignoring = |args: &[&str]| {
        let bocker = engine.command(args);
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "trap '' HUP INT USR2; exec \"$0\" \"$@\""])
            .arg(bocker.get_program())
            .args(bocker.get_args());
        for (name, value) in bocker.get_envs() {
            command.env(name, value.unwrap());
        }
        let result = command.output().unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let script = "trap 'echo got it' HUP; trap 'echo got it' INT; trap 'echo got it' USR2; \
                  kill -HUP $$; kill -INT $$; kill -USR2 $$";
    ignoring(&[
        "run", "-d", "--name", "box", "fixture", "/bin/sh", "-c", script,
    ]);
    engine.ok(&["wait", "box"]);
    assert_eq!(engine.ok(&["logs", "box"]), "got it\n".repeat(3));

    engine.start("idle");
    let printed = ignoring(&["exec", "idle", "/bin/sh", "-c", script]);
    assert_eq!(printed, "got it\n".repeat(3));
}

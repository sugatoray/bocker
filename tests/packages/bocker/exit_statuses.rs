//! Exit statuses are those of Docker 29.10.2 for the same command lines.

mod stand_in;

use stand_in::Engine;

/// Runs each command line, and compares its status.
fn check(engine: &Engine, cases: &[(i32, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(expected, line)| {
            let args: Vec<&str> = line.split_whitespace().collect();
            let result = engine.run(&args);
            let code = result.status.code();
            (code != Some(*expected)).then(|| {
                let error = String::from_utf8_lossy(&result.stderr).into_owned();
                format!("bocker {line}: {code:?}, not {expected}: {error}")
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_wrong_command_line_returns_what_docker_returns() {
    let engine = Engine::new();
    check(
        &engine,
        &[
            // A wrong option, or a wrong value of one.
            (125, "--nosuch"),
            (125, "ps --nosuch"),
            (125, "run --nosuch fixture"),
            (125, "run -h"),
            (125, "create --nosuch fixture"),
            (125, "create -p foo fixture"),
            (125, "create --rm --restart always fixture"),
            (125, "exec --nosuch box ls"),
            (125, "stop -t x box"),
            (125, "build --nosuch ."),
            (125, "container prune --nosuch"),
            // A missing or an extra argument, or an unknown command.
            (1, "run"),
            (1, "container run"),
            (1, "exec"),
            (1, "exec box"),
            (1, "rm"),
            (1, "rm -f"),
            (1, "build"),
            (1, "tag a"),
            (1, "ps extra"),
            (1, "nosuch"),
            (1, "container nosuch"),
            (1, "help nosuch"),
            // Compose has one status for all of them.
            (1, "compose --nosuch"),
            (1, "compose ps --nosuch"),
            (1, "compose nosuch"),
            (1, "compose exec"),
            // Help.
            (0, ""),
            (0, "container"),
            (0, "image"),
            (0, "volume"),
            (0, "network"),
            (0, "system"),
            (0, "compose"),
            (0, "help"),
            (0, "run --help"),
        ],
    );
    let help = engine.run(&["container"]);
    assert!(String::from_utf8_lossy(&help.stderr).contains("Usage: bocker container"));
}

#[test]
fn only_run_returns_125_when_bocker_fails() {
    let engine = Engine::new();
    engine.start("box");
    check(
        &engine,
        &[
            (125, "run --name box fixture"),
            (125, "run --pull never gone:1"),
            (125, "container run --pull never gone:1"),
            (125, "workspace --pull never gone:1"),
            (1, "create --name box fixture"),
            (1, "create --pull never gone:1"),
            (1, "create --name a/b fixture"),
            (1, "exec GONE ls"),
            (1, "logs GONE"),
            (1, "stop GONE"),
            (1, "start GONE"),
            (1, "start -a GONE"),
            (1, "restart GONE"),
            (1, "rm GONE"),
            (1, "rm box"),
            (1, "kill GONE"),
            (1, "wait GONE"),
            (1, "cp GONE:/x ."),
            (1, "attach GONE"),
            (1, "port GONE"),
            (1, "port box 80"),
            (1, "update box"),
            (1, "stop GONE box"),
            (1, "tag gone:1 x:1"),
            (1, "save gone:1"),
            (1, "load -i /no-file"),
            (1, "history gone:1"),
            (1, "volume inspect gone"),
            (1, "network connect gone box"),
            (1, "build /no-folder"),
            (1, "compose -f /no-file up"),
        ],
    );
}

#[test]
fn a_forced_removal_of_nothing_succeeds() {
    let engine = Engine::new();
    engine.start("box");
    let forced = |args: &[&str]| {
        let result = engine.run(args);
        assert_eq!(result.status.code(), Some(0), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&result.stderr), "", "{args:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    assert_eq!(forced(&["rm", "-f", "GONE", "box"]), "box\n");
    assert_eq!(forced(&["container", "rm", "-f", "box"]), "");
    assert_eq!(forced(&["volume", "rm", "-f", "gone"]), "gone\n");
    assert_eq!(forced(&["network", "rm", "-f", "gone"]), "");
}

#[test]
fn a_program_that_cannot_start_returns_127_or_126() {
    let engine = Engine::new();
    let missing = "exec: \"nosuch\": executable file not found in $PATH\n";
    let denied = "exec: \"/etc/passwd\": permission denied\n";
    let fails = |args: &[&str], code: i32, text: &str| {
        let (status, error) = engine.error(args);
        assert_eq!(status, code, "{args:?}: {error}");
        assert!(error.ends_with(text), "{args:?}: {error}");
    };
    for options in [&["--rm"][..], &["--rm", "-t"], &["-d", "--rm"]] {
        let run = [&["run"], options, &["fixture"]].concat();
        fails(&[&run[..], &["nosuch"]].concat(), 127, missing);
        fails(&[&run[..], &["/etc/passwd"]].concat(), 126, denied);
    }
    assert_eq!(engine.ok(&["ps", "-aq"]), "");

    // Nothing but `run` passes the status on.
    fails(
        &["run", "-d", "--name", "made", "fixture", "nosuch"],
        127,
        missing,
    );
    assert_eq!(engine.ok(&["wait", "made"]), "127\n");
    fails(&["start", "made"], 1, missing);
    fails(&["start", "-a", "made"], 1, missing);
    fails(&["restart", "made"], 1, missing);

    engine.start("box");
    fails(&["exec", "box", "nosuch"], 127, missing);
    fails(&["exec", "-t", "box", "nosuch"], 127, missing);
    fails(&["exec", "box", "/etc/passwd"], 126, denied);
    fails(
        &["exec", "-w", "/no-folder", "box", "/bin/sh"],
        127,
        "can't use the working directory \"/no-folder\" of the container\n",
    );
    fails(
        &["exec", "-w", "here", "box", "/bin/sh"],
        128,
        "must be an absolute path\n",
    );
    fails(&["exec", "-d", "box", "nosuch"], 1, missing);
}

#[test]
fn a_program_may_return_the_statuses_of_a_failure() {
    let engine = Engine::new();
    engine.start("box");
    for code in [1, 125, 126, 127, 255] {
        let script = format!("echo 'x not found in $PATH' >&2; exit {code}");
        let words = ["/bin/sh", "-c", &script];
        for start in [&["run", "--rm", "fixture"][..], &["exec", "box"]] {
            let result = engine.error(&[start, &words].concat());
            assert_eq!(result, (code, "x not found in $PATH\n".into()));
        }
    }
}

#[test]
fn compose_passes_on_only_the_status_of_an_exec() {
    let engine = Engine::new();
    let file = engine.path("compose.yaml");
    std::fs::write(
        &file,
        "name: demo\nservices:\n  web: {image: fixture, network_mode: none}\n  bad: {image: fixture, network_mode: none, command: [nosuch]}\n",
    )
    .unwrap();
    let status = |args: &[&str]| {
        let file = ["compose", "-f", file.to_str().unwrap()];
        engine.run(&[&file, args].concat()).status.code().unwrap()
    };
    assert_eq!(status(&["up", "-d", "web"]), 0);
    assert_eq!(status(&["exec", "-T", "web", "nosuch"]), 127);
    assert_eq!(status(&["exec", "-T", "web", "/etc/passwd"]), 126);
    assert_eq!(status(&["exec", "-T", "web", "/bin/sh", "-c", "exit 5"]), 5);
    assert_eq!(status(&["exec", "-d", "web", "nosuch"]), 1);
    assert_eq!(status(&["run", "--rm", "-T", "web", "nosuch"]), 1);
    assert_eq!(status(&["up", "-d", "bad"]), 1);
    assert_eq!(status(&["logs", "nope"]), 1);
}

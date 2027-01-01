//! `bocker exec`: its settings, and commands that go on without the client.

mod stand_in;

use std::{
    fs::{self, File},
    io::{Read, Write},
    os::fd::{FromRawFd, OwnedFd},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use stand_in::Engine;

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(10), "no {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// The `exec_die` events of a store, one line each.
fn ends(engine: &Engine) -> String {
    engine.ok(&[
        "events",
        "--since",
        "1h",
        "--until",
        "0s",
        "--filter",
        "event=exec_die",
    ])
}

/// A client whose input and output are a new terminal, and that terminal.
fn in_terminal(mut command: Command) -> (Child, File) {
    let (mut master, mut slave) = (0, 0);
    let size = libc::winsize {
        ws_row: 33,
        ws_col: 101,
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
    for fd in [master, slave] {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let child = command
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave)
        .spawn()
        .unwrap();
    (child, unsafe { File::from_raw_fd(master) })
}

/// Everything the client prints until it ends.
fn rest(mut terminal: &File) -> String {
    let mut output = Vec::new();
    let mut buffer = [0; 4096];
    // A terminal without clients fails with EIO.
    while let Ok(count @ 1..) = terminal.read(&mut buffer) {
        output.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8_lossy(&output).into_owned()
}

#[test]
fn variables_come_from_files_and_options_in_dockers_order() {
    let engine = Engine::new();
    engine.ok(&[
        "run", "-d", "--name", "box", "-e", "BASE=1", "-e", "GONE=1", "fixture",
    ]);
    fs::write(
        engine.path("one.env"),
        "# a comment\nFILE=one\nBASE=file\nFROM_HOST\nNOT_SET\n  INDENTED=1\n",
    )
    .unwrap();
    fs::write(engine.path("two.env"), "FILE=two\nOTHER=two\n").unwrap();
    let output = engine
        .command(&[
            "exec",
            "--env-file",
            "one.env",
            "--env-file=two.env",
            "-e",
            "OTHER=option",
            "--env",
            "PASSED",
            // Not set here, so it goes away, as in Docker.
            "-e",
            "GONE",
            "box",
            "/bin/sh",
            "-c",
            "echo $FILE,$BASE,$FROM_HOST,${NOT_SET-none},$INDENTED,$OTHER,$PASSED,${GONE-gone},$FROM_IMAGE",
        ])
        .env("FROM_HOST", "host")
        .env("PASSED", "passed")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "two,file,host,none,1,option,passed,gone,yes\n"
    );

    let (_, error) = engine.error(&["exec", "--env-file", "no.env", "box", "/bin/sh"]);
    assert!(error.contains("no.env"), "{error}");
    let (_, error) = engine.error(&["exec", "-e", "=x", "box", "/bin/sh"]);
    assert!(
        error.contains("invalid environment variable: =x"),
        "{error}"
    );
}

#[test]
fn the_working_directory_is_an_absolute_path() {
    let engine = Engine::new();
    engine.start("box");
    let folder = engine.context().canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    for option in ["-w", "--workdir"] {
        assert_eq!(
            engine.ok(&["exec", option, folder, "box", "/bin/sh", "-c", "pwd"]),
            format!("{folder}\n")
        );
    }
    // An empty one leaves the container's, as in Docker.
    engine.ok(&["exec", "-w", "", "box", "/bin/sh", "-c", "true"]);
    assert_eq!(engine.exec_process("box")["cwd"], "/");
    let (_, error) = engine.error(&["exec", "-w", "etc", "box", "/bin/sh"]);
    assert!(error.contains("must be an absolute path"), "{error}");
}

#[test]
fn privileged_gives_every_capability() {
    let engine = Engine::new();
    engine.start("box");
    engine.ok(&["exec", "box", "/bin/sh", "-c", "true"]);
    let plain = engine.exec_process("box");
    assert_eq!(plain["noNewPrivileges"], true);
    engine.ok(&["exec", "--privileged", "box", "/bin/sh", "-c", "true"]);
    let process = engine.exec_process("box");
    assert_eq!(process["noNewPrivileges"], false);
    for set in ["bounding", "effective", "permitted"] {
        let names = process["capabilities"][set].as_array().unwrap();
        assert!(names.iter().any(|name| name == "CAP_SYS_ADMIN"), "{set}");
        assert!(names.len() > 35, "{set}: {names:?}");
    }
}

#[test]
fn detach_leaves_the_command_running_and_records_its_end() {
    let engine = Engine::new();
    engine.start("box");
    let (go, done) = (engine.path("go"), engine.path("done"));
    let script = format!(
        "echo hidden; echo hidden >&2; while [ ! -e {} ]; do sleep 0.02; done; echo $X > {}; exit 6",
        go.display(),
        done.display()
    );
    let output = engine.run(&[
        "exec", "-d", "-i", "-e", "X=set", "box", "/bin/sh", "-c", &script,
    ]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(ends(&engine), "");
    fs::write(go, "").unwrap();
    wait_for("end of the command", || text(&done) == "set\n");
    wait_for("exec_die event", || ends(&engine).contains("exitCode=6"));
    // Its process file is gone.
    let bundle = engine.path("store/containers/box");
    wait_for("cleanup", || {
        !fs::read_dir(&bundle).unwrap().flatten().any(|entry| {
            let name = entry.file_name().into_string().unwrap();
            name.starts_with("exec-") || name.starts_with(".tmp")
        })
    });
}

#[test]
fn a_detached_command_that_cannot_start_is_an_error() {
    let engine = Engine::new();
    engine.start("box");
    let (_, error) = engine.error(&["exec", "-d", "box", "nosuch"]);
    assert!(error.contains("not found in $PATH"), "{error}");
    let (_, error) = engine.error(&["exec", "-d", "missing", "/bin/sh"]);
    assert!(error.contains("missing"), "{error}");
}

#[test]
fn a_detached_command_can_have_a_terminal() {
    let engine = Engine::new();
    engine.start("box");
    let seen = engine.path("seen");
    // More output than a terminal holds, which nobody reads.
    let script = format!(
        "i=0; while [ $i -lt 20000 ]; do echo $i; i=$((i+1)); done; \
         if [ -t 0 ] && [ -t 1 ]; then result=terminal; fi; echo $result > {}",
        seen.display()
    );
    engine.ok(&["exec", "-dt", "box", "/bin/sh", "-c", &script]);
    wait_for("terminal", || text(&seen) == "terminal\n");
}

#[test]
fn an_interactive_terminal_has_the_clients_size_and_returns_the_exit_status() {
    let engine = Engine::new();
    engine.start("box");
    let (mut child, mut terminal) = in_terminal(engine.command(&[
        "exec",
        "-it",
        "box",
        "/bin/sh",
        "-c",
        "sleep 0.3; stty size; read line; echo \"got $line\"; exit 9",
    ]));
    terminal.write_all(b"word\r").unwrap();
    let output = rest(&terminal);
    assert_eq!(child.wait().unwrap().code(), Some(9), "{output}");
    assert!(output.contains("33 101\r\n"), "{output:?}");
    assert!(output.contains("got word\r\n"), "{output:?}");
    assert!(ends(&engine).contains("exitCode=9"));
}

#[test]
fn detach_keys_leave_an_interactive_command_running() {
    let engine = Engine::new();
    engine.start("box");
    for (index, (keys, typed)) in [(Some("a,b"), &b"xab"[..]), (None, b"\x10\x11")]
        .into_iter()
        .enumerate()
    {
        let (up, go, done) = (
            engine.path(&format!("up{index}")),
            engine.path(&format!("go{index}")),
            engine.path(&format!("done{index}")),
        );
        let script = format!(
            "echo > {}; while [ ! -e {} ]; do sleep 0.02; done; echo late; echo late > {}; exit 4",
            up.display(),
            go.display(),
            done.display()
        );
        let mut args = vec!["exec", "-i", "-t"];
        if let Some(keys) = keys {
            args.extend(["--detach-keys", keys]);
        }
        args.extend(["box", "/bin/sh", "-c", &script]);
        let (mut child, mut terminal) = in_terminal(engine.command(&args));
        wait_for("start", || up.exists());
        terminal.write_all(typed).unwrap();
        let output = rest(&terminal);
        assert_eq!(child.wait().unwrap().code(), Some(1), "{output}");
        assert!(output.contains("read escape sequence"), "{output}");
        assert!(!done.exists());
        fs::write(go, "").unwrap();
        wait_for("end of the command", || text(&done) == "late\n");
        wait_for("exec_die event", || {
            ends(&engine).matches("exitCode=4").count() == index + 1
        });
    }
}

#[test]
fn invalid_detach_keys_are_refused_before_the_command_runs() {
    let engine = Engine::new();
    engine.start("box");
    let mark = engine.path("mark");
    let script = format!("echo > {}", mark.display());
    for mode in ["-d", "-i"] {
        let result = engine
            .command(&[
                "exec",
                mode,
                "--detach-keys",
                "bad",
                "box",
                "/bin/sh",
                "-c",
                &script,
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains("invalid detach key"), "{error}");
    }
    assert!(!mark.exists());
}

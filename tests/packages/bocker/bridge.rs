//! The command bridge: `bocker guest-agent` runs commands for a client that
//! sets BOCKER_HOST, as Bocker on macOS and Windows will do with its Linux VM.
//! Here the agent listens on a Unix socket in place of vsock.

use std::{
    fs,
    io::{Cursor, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

struct Agent {
    child: Child,
    socket: PathBuf,
    _temp: tempfile::TempDir,
}

impl Agent {
    fn start(exec: Option<&str>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let socket = temp.path().join("agent.sock");
        let mut command = Command::new(BOCKER);
        command
            .args(["guest-agent", "--listen"])
            .arg(format!("unix:{}", socket.display()))
            .env("BOCKER_HOME", temp.path().join("state"))
            .env("HOME", temp.path().join("guest-home"))
            .stdin(Stdio::null());
        if let Some(exec) = exec {
            command.args(["--exec", exec]);
        }
        let child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !socket.exists() {
            assert!(
                Instant::now() < deadline,
                "the agent didn't create its socket"
            );
            thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            socket,
            _temp: temp,
        }
    }

    fn client(&self) -> Command {
        let mut command = Command::new(BOCKER);
        command
            .env_remove("BOCKER_SHARES")
            .env("BOCKER_HOST", format!("unix://{}", self.socket.display()));
        command
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn rootfs(path: &Path) {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(5);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "hello.txt", Cursor::new(b"hello"))
        .unwrap();
    fs::write(path, archive.into_inner().unwrap()).unwrap();
}

fn with_input(mut command: Command, input: &[u8]) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    output
}

#[test]
fn runs_bocker_commands_in_the_guest() {
    let agent = Agent::start(None);
    let local = Command::new(BOCKER).arg("--version").output().unwrap();
    let remote = agent.client().arg("--version").output().unwrap();
    assert!(remote.status.success(), "{}", text(&remote.stderr));
    assert_eq!(text(&remote.stdout), text(&local.stdout));

    let missing = agent
        .client()
        .args(["inspect", "no-such-container"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1), "{}", text(&missing.stderr));
    assert!(
        text(&missing.stderr).contains("no-such-container"),
        "{}",
        text(&missing.stderr)
    );
    assert!(missing.stdout.is_empty() || text(&missing.stdout).trim() == "[]");
}

#[test]
fn a_client_returns_the_statuses_of_the_guest() {
    let agent = Agent::start(None);
    for (code, line) in [
        (0, "container"),
        (0, "rm -f gone"),
        (1, "rm gone"),
        (1, "run"),
        (1, "nosuch"),
        (125, "ps --nosuch"),
        (125, "run --pull never gone"),
    ] {
        let output = agent.client().args(line.split(' ')).output().unwrap();
        let error = text(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{line}: {error}");
    }
}

#[test]
fn rewrites_shared_paths_and_forwards_input() {
    let agent = Agent::start(None);
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let guest = temp.path().join("guest");
    fs::create_dir_all(host.join("project")).unwrap();
    fs::create_dir_all(guest.join("project")).unwrap();
    // The archive exists only where the guest sees the share.
    rootfs(&guest.join("project/rootfs.tar"));
    let shares = format!("{}={}", host.display(), guest.display());

    let client = |args: &[&str]| {
        let mut command = agent.client();
        command
            .env("BOCKER_SHARES", &shares)
            .current_dir(host.join("project"))
            .args(args);
        command
    };
    let relative = client(&["import", "rootfs.tar", "relative:local"])
        .output()
        .unwrap();
    assert!(relative.status.success(), "{}", text(&relative.stderr));
    let absolute_path = host.join("project/rootfs.tar");
    let absolute = client(&["import", absolute_path.to_str().unwrap(), "absolute:local"])
        .output()
        .unwrap();
    assert!(absolute.status.success(), "{}", text(&absolute.stderr));
    let piped = with_input(
        client(&["import", "-", "piped:local"]),
        &fs::read(guest.join("project/rootfs.tar")).unwrap(),
    );
    assert!(piped.status.success(), "{}", text(&piped.stderr));

    let images = client(&["images", "--format", "{{.Repository}}"])
        .output()
        .unwrap();
    let mut names: Vec<_> = text(&images.stdout).lines().map(str::to_owned).collect();
    names.sort();
    assert_eq!(names, ["absolute", "piped", "relative"]);

    let elsewhere = client(&["import", "/opt/elsewhere/rootfs.tar", "nope:local"])
        .output()
        .unwrap();
    assert_eq!(elsewhere.status.code(), Some(1));
    assert_eq!(
        text(&elsewhere.stderr),
        format!(
            "bocker: /opt/elsewhere/rootfs.tar is not in a folder shared with the Bocker VM ({})\n",
            host.display()
        )
    );
    let mount = ["run", "-v", "/opt/elsewhere:/data", "relative"];
    let refused = client(&mount).output().unwrap();
    assert_eq!(refused.status.code(), Some(125));
}

#[test]
fn passes_output_exit_status_environment_and_directory() {
    let agent = Agent::start(Some("/bin/sh"));
    let output = agent
        .client()
        .args([
            "-c",
            "echo out; echo err >&2; echo \"$GREETING|$HOME|$PATH\"; exit 7",
        ])
        .env("GREETING", "hello")
        .env("HOME", "/client/home")
        .env("PATH", "/client/bin:/usr/bin:/bin")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(text(&output.stderr), "err\n");
    let lines: Vec<_> = text(&output.stdout).lines().map(str::to_owned).collect();
    assert_eq!(lines[0], "out");
    let fields: Vec<_> = lines[1].split('|').collect();
    assert_eq!(fields[0], "hello");
    assert!(fields[1].ends_with("guest-home"), "{}", fields[1]);
    assert!(!fields[2].contains("/client/bin"), "{}", fields[2]);

    let killed = agent
        .client()
        .args(["-c", "kill -TERM $$"])
        .output()
        .unwrap();
    assert_eq!(killed.status.code(), Some(143));

    // Without a share for the working directory, commands run in an empty one.
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("file"), "x").unwrap();
    let unshared = agent
        .client()
        .env("BOCKER_SHARES", "/nowhere=/nowhere")
        .current_dir(temp.path())
        .args(["-c", "ls -A | wc -l"])
        .output()
        .unwrap();
    assert!(unshared.status.success(), "{}", text(&unshared.stderr));
    assert_eq!(text(&unshared.stdout).trim(), "0");
}

#[test]
fn forwards_large_input_and_end_of_file() {
    let agent = Agent::start(Some("/bin/sh"));
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let mut command = agent.client();
    command.args(["-c", "cat"]);
    let output = with_input(command, &data);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        output.stdout == data,
        "got {} bytes back",
        output.stdout.len()
    );
}

#[test]
fn forwards_signals_to_the_command() {
    let agent = Agent::start(Some("/bin/sh"));
    let mut child = agent
        .client()
        .args([
            "-c",
            "trap 'echo got-int; exit 3' INT; echo ready; while :; do sleep 0.1; done",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut seen = Vec::new();
    let mut buffer = [0; 64];
    while !text(&seen).contains("ready") {
        let n = stdout.read(&mut buffer).unwrap();
        assert!(n > 0, "the command ended early");
        seen.extend_from_slice(&buffer[..n]);
    }
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    stdout.read_to_end(&mut seen).unwrap();
    let status = child.wait().unwrap();
    assert!(text(&seen).contains("got-int"), "{}", text(&seen));
    assert_eq!(status.code(), Some(3));
}

fn winsize(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn read_until(master: &mut fs::File, seen: &mut Vec<u8>, needle: &str) {
    let mut buffer = [0; 256];
    let deadline = Instant::now() + Duration::from_secs(20);
    while !text(seen).contains(needle) {
        assert!(
            Instant::now() < deadline,
            "no {needle:?} in {:?}",
            text(seen)
        );
        match master.read(&mut buffer) {
            Ok(0) | Err(_) => panic!("terminal closed before {needle:?}: {:?}", text(seen)),
            Ok(n) => seen.extend_from_slice(&buffer[..n]),
        }
    }
}

#[test]
fn gives_the_command_a_terminal_that_follows_resizes() {
    let agent = Agent::start(Some("/bin/sh"));
    let (mut master_fd, mut slave_fd) = (0, 0);
    let size = winsize(33, 101);
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
            )
        },
        0
    );
    let master = unsafe { OwnedFd::from_raw_fd(master_fd) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave_fd) };
    let mut client = agent.client();
    client
        .args([
            "-c",
            "test -t 0 && test -t 1 && echo tty-yes; stty size; trap 'stty size; exit 0' WINCH; echo ready; while :; do sleep 0.1; done",
        ])
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave));
    unsafe {
        client.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = client.spawn().unwrap();
    drop(client);
    let mut master = fs::File::from(master);
    let mut seen = Vec::new();
    read_until(&mut master, &mut seen, "ready");
    assert!(text(&seen).contains("tty-yes"), "{}", text(&seen));
    assert!(text(&seen).contains("33 101"), "{}", text(&seen));
    let bigger = winsize(40, 120);
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &bigger) };
    read_until(&mut master, &mut seen, "40 120");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn reports_an_unreachable_guest() {
    let output = Command::new(BOCKER)
        .env("BOCKER_HOST", "unix:///nonexistent/bocker.sock")
        .arg("ps")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr)
            .starts_with("bocker: can't reach the Bocker VM at unix:///nonexistent/bocker.sock: "),
        "{}",
        text(&output.stderr)
    );
    let output = Command::new(BOCKER)
        .env("BOCKER_HOST", "tcp://example:1")
        .arg("ps")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        "bocker: BOCKER_HOST must be unix:///PATH, vsock://CID:PORT or wsl://DISTRIBUTION, not \"tcp://example:1\"\n"
    );
}

/// `bocker run -it alpine ls | head` gets no terminal in the guest, because its
/// output is none. The guest still has to know that the input is one.
#[test]
fn tells_the_guest_that_only_the_input_is_a_terminal() {
    let agent = Agent::start(Some("/bin/sh"));
    let ask = |input: Stdio| {
        let output = agent
            .client()
            .env("BOCKER_TERMINAL_INPUT", "not this")
            .args(["-c", "echo \"[$BOCKER_TERMINAL_INPUT]\""])
            .stdin(input)
            .output()
            .unwrap();
        text(&output.stdout).to_owned()
    };
    let (mut master, mut slave) = (0, 0);
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &winsize(33, 101),
        )
    };
    assert_eq!(opened, 0);
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    assert_eq!(ask(slave.into()), "[1]\n");
    assert_eq!(ask(Stdio::null()), "[]\n");
}

/// `version` runs in the guest, so the client says which version it is.
#[test]
fn tells_the_guest_the_clients_version() {
    let agent = Agent::start(Some("/bin/sh"));
    let output = agent
        .client()
        .env("BOCKER_CLIENT_VERSION", "not this")
        .args(["-c", "echo \"$BOCKER_CLIENT_VERSION\""])
        .output()
        .unwrap();
    let sent = text(&output.stdout);
    let expected = format!("{} linux ", env!("CARGO_PKG_VERSION"));
    assert!(sent.starts_with(&expected), "{sent}");
}

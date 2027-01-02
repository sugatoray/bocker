//! `logs`: its options, the time of each line, and the output of containers
//! that run in the foreground.

mod stand_in;

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use stand_in::Engine;

/// Runs a shell command in a detached container until its end.
fn ran(engine: &Engine, name: &str, script: &str) {
    engine.ok(&[
        "run", "-d", "--name", name, "fixture", "/bin/sh", "-c", script,
    ]);
    engine.ok(&["wait", name]);
}

/// Splits a line of `logs -t` into its time and its text.
fn timed(line: &str) -> (DateTime<Utc>, &str) {
    let (time, text) = line.split_once(' ').unwrap();
    // Always nine digits, as in Docker, so that the lines are aligned.
    assert_eq!(time.len(), "2027-01-01T08:26:13.662454387Z".len(), "{time}");
    (time.parse().unwrap(), text)
}

fn now() -> DateTime<Utc> {
    SystemTime::now().into()
}

fn rfc3339(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn frames(engine: &Engine, name: &str) -> PathBuf {
    engine
        .path("store/containers")
        .join(name)
        .join("output.frames")
}

/// A frame without a time, as Bocker wrote it before 0.37.0.
fn old_frame(stream: u8, text: &str) -> Vec<u8> {
    let mut frame = vec![stream, 0, 0, 0];
    frame.extend((text.len() as u32).to_be_bytes());
    frame.extend(text.as_bytes());
    frame
}

#[test]
fn tail_shows_the_last_lines_of_both_streams() {
    let engine = Engine::new();
    ran(
        &engine,
        "talk",
        "echo one; sleep 0.1; echo two >&2; sleep 0.1; echo three; printf partial",
    );
    let all = "one\nthree\npartial";
    for tail in ["all", "-1", "", "many", "9"] {
        assert_eq!(
            engine.ok(&["logs", "--tail", tail, "talk"]),
            all,
            "{tail:?}"
        );
    }
    assert_eq!(engine.ok(&["logs", "-n", "1", "talk"]), "partial");
    assert_eq!(engine.ok(&["logs", "-n2", "talk"]), "three\npartial");
    assert_eq!(engine.ok(&["logs", "--tail", "0", "talk"]), "");
    let three = engine.run(&["container", "logs", "--tail=3", "talk"]);
    assert_eq!(three.stdout, b"three\npartial");
    assert_eq!(three.stderr, b"two\n");
}

#[test]
fn timestamps_and_details_go_before_each_line() {
    let engine = Engine::new();
    let before = now();
    ran(
        &engine,
        "talk",
        "printf 'one\\ntwo\\n'; sleep 0.3; printf th; sleep 0.3; echo ree; printf end",
    );
    let after = now();
    let output = engine.ok(&["logs", "-t", "talk"]);
    assert!(!output.ends_with('\n'), "{output:?}");
    let lines: Vec<_> = output.lines().map(timed).collect();
    let texts: Vec<_> = lines.iter().map(|(_, text)| *text).collect();
    assert_eq!(texts, ["one", "two", "three", "end"]);
    assert!(lines.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    assert!(before <= lines[0].0 && lines[3].0 <= after, "{output}");
    // A line has the time of its end.
    assert!(
        lines[2].0 - lines[1].0 >= TimeDelta::milliseconds(550),
        "{output}"
    );

    // Docker puts the details after the time. Without any, only their space
    // is there.
    assert_eq!(
        engine.ok(&["logs", "--details", "talk"]),
        " one\n two\n three\n end"
    );
    let both = engine.ok(&["logs", "--details", "--timestamps", "-n", "1", "talk"]);
    assert_eq!(timed(&both).1, " end");
}

#[test]
fn since_and_until_choose_lines_by_their_time() {
    let engine = Engine::new();
    ran(
        &engine,
        "talk",
        "echo one; sleep 0.2; echo two; sleep 0.2; echo three",
    );
    let output = engine.ok(&["logs", "-t", "talk"]);
    let times: Vec<_> = output.lines().map(|line| timed(line).0).collect();
    let second = rfc3339(times[1]);
    let logs = |args: &[&str]| engine.ok(&[&["logs"], args, &["talk"]].concat());
    assert_eq!(logs(&["--since", &second]), "two\nthree\n");
    assert_eq!(logs(&["--until", &second]), "one\ntwo\n");
    assert_eq!(logs(&["--since", &second, "--until", &second]), "two\n");
    let seconds = format!(
        "{}.{:09}",
        times[1].timestamp(),
        times[1].timestamp_subsec_nanos()
    );
    assert_eq!(logs(&["--since", &seconds]), "two\nthree\n");
    assert_eq!(logs(&["--since", "1h"]), "one\ntwo\nthree\n");
    assert_eq!(logs(&["--until", "1h"]), "");
    assert_eq!(logs(&["--since=-1h"]), "");
    assert_eq!(logs(&["--until=-1h"]), "one\ntwo\nthree\n");
    assert_eq!(logs(&["--since", "2013-01-02T13:23Z"]), "one\ntwo\nthree\n");
    // Nothing and zero are no limit.
    for none in ["", "0"] {
        assert_eq!(
            logs(&["--since", none, "--until", none]),
            "one\ntwo\nthree\n"
        );
    }
    // Docker takes the last lines first.
    assert_eq!(logs(&["-n", "2", "--until", &second]), "two\n");
    assert_eq!(logs(&["-n", "1", "--until", &second]), "");

    for option in ["--since", "--until"] {
        let (_, error) = engine.error(&["logs", option, "soon", "talk"]);
        assert!(
            error.contains(&option[2..]) && error.contains("soon"),
            "{error}"
        );
    }
}

#[test]
fn output_from_older_releases_has_no_time_but_is_still_shown() {
    let engine = Engine::new();
    engine.ok(&[
        "create", "--name", "old", "fixture", "/bin/sh", "-c", "echo new",
    ]);
    let file = frames(&engine, "old");
    fs::write(file.with_file_name("output.log"), "oldest\n").unwrap();
    let mut content = old_frame(1, "par");
    content.extend(old_frame(2, "warning\n"));
    content.extend(old_frame(1, "tial\n"));
    fs::write(&file, content).unwrap();
    engine.ok(&["start", "old"]);
    engine.ok(&["wait", "old"]);

    let all = engine.run(&["logs", "old"]);
    assert_eq!(
        String::from_utf8_lossy(&all.stdout),
        "oldest\npartial\nnew\n"
    );
    assert_eq!(all.stderr, b"warning\n");
    let times = engine.ok(&["logs", "-t", "old"]);
    let lines: Vec<_> = times.lines().collect();
    assert_eq!(lines[0], "0001-01-01T00:00:00.000000000Z oldest");
    assert_eq!(lines[1], "0001-01-01T00:00:00.000000000Z partial");
    assert_eq!(timed(lines[2]).1, "new");
    // Lines without a time may be of any time, so no limit hides them.
    assert_eq!(
        engine.ok(&["logs", "--since=-1h", "old"]),
        "oldest\npartial\n"
    );
    assert_eq!(engine.ok(&["logs", "-n", "2", "old"]), "partial\nnew\n");
}

#[test]
fn each_run_ends_its_last_line() {
    let engine = Engine::new();
    ran(&engine, "twice", "printf x");
    engine.ok(&["start", "twice"]);
    engine.ok(&["wait", "twice"]);
    assert_eq!(engine.ok(&["logs", "twice"]), "xx");
    assert_eq!(engine.ok(&["logs", "-n", "1", "twice"]), "x");
}

#[test]
fn a_container_that_never_ran_has_empty_logs() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "idle", "fixture"]);
    assert_eq!(engine.ok(&["logs", "idle"]), "");
    assert_eq!(engine.ok(&["logs", "-f", "idle"]), "");
}

/// Waits for a child, and fails if it takes too long.
fn within(mut child: Child, limit: Duration) -> (Option<i32>, String, String) {
    let began = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if began.elapsed() > limit {
            child.kill().unwrap();
            panic!("still running after {limit:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn spawn(engine: &Engine, args: &[&str]) -> Child {
    engine
        .command(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn follow_takes_the_other_options_too() {
    let engine = Engine::new();
    let script = "echo one; echo two; sleep 1.5; echo three; printf end";
    engine.ok(&[
        "run", "-d", "--name", "slow", "fixture", "/bin/sh", "-c", script,
    ]);
    thread::sleep(Duration::from_millis(300));
    let limit = Duration::from_secs(10);
    let tail = spawn(&engine, &["logs", "-f", "-n", "1", "slow"]);
    let none = spawn(&engine, &["logs", "-f", "-t", "--tail", "0", "slow"]);
    assert_eq!(within(tail, limit).1, "two\nthree\nend");
    let none = within(none, limit).1;
    let texts: Vec<_> = none.lines().map(|line| timed(line).1).collect();
    assert_eq!(texts, ["three", "end"]);

    // A time to end at ends it, also while the container is silent.
    engine.start("silent");
    let until = rfc3339(now() + TimeDelta::milliseconds(500));
    let bounded = spawn(&engine, &["logs", "-f", "--until", &until, "silent"]);
    assert_eq!(within(bounded, Duration::from_secs(4)).0, Some(0));
}

#[test]
fn foreground_runs_save_what_they_show() {
    let engine = Engine::new();
    let result = engine.run(&[
        "run",
        "--name",
        "front",
        "fixture",
        "/bin/sh",
        "-c",
        "echo out; echo err >&2; printf end; exit 3",
    ]);
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(result.stdout, b"out\nend");
    assert_eq!(result.stderr, b"err\n");
    let logs = engine.run(&["logs", "front"]);
    assert_eq!(logs.stdout, b"out\nend");
    assert_eq!(logs.stderr, b"err\n");

    // An attached start adds to them.
    engine.run(&["start", "-a", "front"]);
    let both = engine.run(&["logs", "front"]);
    assert_eq!(both.stdout, b"out\nendout\nend");
}

#[test]
fn a_foreground_run_passes_on_input_and_large_output() {
    let engine = Engine::new();
    let mut child = engine
        .command(&[
            "run", "-i", "--name", "copy", "fixture", "/bin/sh", "-c", "exec cat",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let data: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    let (mut input, sent) = (child.stdin.take().unwrap(), data.clone());
    let writer = thread::spawn(move || input.write_all(&sent).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.stdout == data);
    assert!(engine.run(&["logs", "copy"]).stdout == data);
}

#[test]
fn a_foreground_run_ends_when_nobody_reads_its_output() {
    let engine = Engine::new();
    let mut child = spawn(
        &engine,
        &["run", "--name", "loud", "fixture", "/bin/sh", "-c", "yes"],
    );
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "y\n");
    within(child, Duration::from_secs(10));
}

/// Makes the stand-in runtime pass signals to the workload, which writes its
/// process ID to `workload.pid`.
fn pass_signals(engine: &Engine) -> String {
    let (runtime, real) = (engine.path("youki"), engine.path("stand-in"));
    let pid = engine.path("workload.pid");
    fs::rename(&runtime, &real).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$3\" = kill ]; then\n  for signal in \"$@\"; do :; done\n  \
         echo \"$signal\" >> '{0}.signals'\n  exec /bin/kill -s \"$signal\" \"$(/bin/cat '{0}')\"\nfi\n\
         exec '{1}' \"$@\"\n",
        pid.display(),
        real.display()
    );
    fs::write(&runtime, script).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    pid.to_str().unwrap().to_owned()
}

fn signal(child: &Child, number: i32) {
    unsafe { libc::kill(child.id() as i32, number) };
}

/// Starts a foreground run, and reads its first line of output.
fn foreground(engine: &Engine, options: &[&str], script: &str) -> (Child, impl BufRead + use<>) {
    let args = [&["run"], options, &["fixture", "/bin/sh", "-c", script]].concat();
    let mut child = spawn(engine, &args);
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert_eq!(line, "up\n");
    // The signals count once the container runs, which the runtime says later.
    thread::sleep(Duration::from_millis(200));
    (child, output)
}

#[test]
fn a_foreground_run_passes_signals_on_and_shows_the_end() {
    let engine = Engine::new();
    let pid = pass_signals(&engine);
    let script = format!(
        "echo $$ > '{pid}'; trap 'echo bye; exit 3' TERM INT; echo up; \
         while :; do sleep 0.05; done"
    );
    for number in [libc::SIGTERM, libc::SIGINT] {
        let (child, mut output) = foreground(&engine, &["--rm"], &script);
        signal(&child, number);
        assert_eq!(within(child, Duration::from_secs(5)).0, Some(3));
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "bye\n");
    }
    let sent = fs::read_to_string(format!("{pid}.signals")).unwrap();
    assert_eq!(sent, "TERM\nINT\n");
}

#[test]
fn three_signals_end_a_foreground_run_that_ignores_them() {
    let engine = Engine::new();
    let pid = pass_signals(&engine);
    let script = format!(
        "echo $$ > '{pid}'; trap '' TERM INT; echo up; \
         for i in 1 2 3 4 5 6 7 8 9 10; do sleep 0.5; done"
    );
    let (mut child, _output) = foreground(&engine, &["--name", "stubborn"], &script);
    for _ in 0..2 {
        signal(&child, libc::SIGINT);
        thread::sleep(Duration::from_millis(300));
        assert!(child.try_wait().unwrap().is_none());
    }
    signal(&child, libc::SIGINT);
    let (status, _, error) = within(child, Duration::from_secs(2));
    assert_eq!(status, Some(1));
    assert!(error.contains("3 SIGTERM/SIGINTs"), "{error}");
    unsafe {
        let pid = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
        libc::kill(pid, libc::SIGKILL);
    }
}

#[test]
fn without_the_signal_proxy_a_signal_ends_only_the_client() {
    let engine = Engine::new();
    let pid = pass_signals(&engine);
    let script = format!("echo $$ > '{pid}'; echo up; sleep 1; echo done > '{pid}.done'");
    let (child, _output) = foreground(&engine, &["--sig-proxy=false"], &script);
    signal(&child, libc::SIGTERM);
    assert_eq!(within(child, Duration::from_secs(1)).0, None);
    let (done, began) = (format!("{pid}.done"), Instant::now());
    while fs::metadata(&done).is_err() {
        assert!(began.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(20));
    }
    assert!(fs::metadata(format!("{pid}.signals")).is_err());
}

struct Service {
    child: Child,
    socket: PathBuf,
}

impl Service {
    fn start(engine: &Engine) -> Self {
        let socket = engine.path("s/docker.sock");
        let host = format!("unix://{}", socket.display());
        let child = engine
            .command(&["system", "service", "--host", &host])
            .spawn()
            .unwrap();
        let began = Instant::now();
        while UnixStream::connect(&socket).is_err() {
            assert!(began.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(20));
        }
        Self { child, socket }
    }

    /// The status and the output (by stream) of a request for logs.
    fn logs(&self, name: &str, query: &str) -> (u16, Vec<(u8, String)>) {
        let output = Command::new("curl")
            .args(["-s", "-w", "%{http_code}", "--unix-socket"])
            .arg(&self.socket)
            .arg(format!("http://d/v1.47/containers/{name}/logs?{query}"))
            .output()
            .unwrap()
            .stdout;
        let (mut body, status) = output.split_at(output.len() - 3);
        let status = std::str::from_utf8(status).unwrap().parse().unwrap();
        let mut frames = Vec::new();
        while status == 200 && !body.is_empty() {
            let length = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
            let text = String::from_utf8(body[8..8 + length].to_vec()).unwrap();
            frames.push((body[0], text));
            body = &body[8 + length..];
        }
        (status, frames)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_engine_api_reads_logs_with_the_same_options() {
    let engine = Engine::new();
    ran(
        &engine,
        "talk",
        "printf 'one\\ntwo\\n'; sleep 0.2; echo err >&2; sleep 0.2; echo three",
    );
    let service = Service::start(&engine);
    let frames = |query: &str| {
        let (status, frames) = service.logs("talk", &format!("stdout=1&stderr=1&{query}"));
        assert_eq!(status, 200, "{query}");
        frames
    };
    let one = |stream: u8, text: &str| (stream, text.to_owned());
    // One frame for each line, as in Docker.
    let all = [
        one(1, "one\n"),
        one(1, "two\n"),
        one(2, "err\n"),
        one(1, "three\n"),
    ];
    assert_eq!(frames(""), all);
    for query in ["tail=all", "tail=-1", "tail=many", "since=0&until=0"] {
        assert_eq!(frames(query), all, "{query}");
    }
    assert_eq!(frames("tail=2"), all[2..]);
    // The last lines count on both streams, before one is left out.
    let (_, tail) = service.logs("talk", "stdout=1&tail=2");
    assert_eq!(tail, all[3..]);

    let times = frames("timestamps=1");
    let second = timed(&times[2].1);
    assert_eq!(second.1, "err\n");
    let at = format!(
        "{}.{:09}",
        second.0.timestamp(),
        second.0.timestamp_subsec_nanos()
    );
    assert_eq!(frames(&format!("since={at}")), all[2..]);
    assert_eq!(frames(&format!("until={at}")), all[..3]);
    assert_eq!(frames("details=1&tail=1"), [one(1, " three\n")]);
    assert_eq!(service.logs("talk", "stdout=1&since=soon").0, 400);
    assert!(DateTime::<Utc>::from(SystemTime::now()) > second.0);
}

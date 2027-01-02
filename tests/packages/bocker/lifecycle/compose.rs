//! Compose commands on a project's containers: `stop`, `restart`, `exec`,
//! `run` and an attached `up`.

use super::*;

/// A project `demo` whose services run without a network, in containers named
/// after the services.
struct Project {
    f: Fixture,
}

impl Project {
    /// Services with their extra options, in flow style.
    fn new(services: &[(&str, &str)]) -> Self {
        let project = Self { f: Fixture::new() };
        project.write(services);
        project
    }

    fn write(&self, services: &[(&str, &str)]) {
        let mut text = String::from("services:\n");
        for (name, options) in services {
            text += &format!(
                "  {name}: {{ image: fixture, container_name: {name}, network_mode: none{options} }}\n"
            );
        }
        self.file(&text);
    }

    fn file(&self, text: &str) {
        fs::write(self.f.root.path().join("compose.yaml"), text).unwrap();
    }

    /// Controls the stand-in runtime (`web.hold`, `web.run-exit`).
    fn set(&self, name: &str, value: &str) {
        fs::write(self.f.home().join(name), value).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let file = self.f.root.path().join("compose.yaml");
        let mut command = self
            .f
            .command(&["compose", "-p", "demo", "-f", file.to_str().unwrap()]);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn spawn(&self, args: &[&str]) -> std::process::Child {
        self.command(args).spawn().unwrap()
    }

    /// Exit status, stdout and stderr of a command that ends by itself.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        finish(self.spawn(args))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        stdout
    }

    fn error(&self, args: &[&str]) -> String {
        let (code, _, stderr) = self.run(args);
        assert_ne!(code, 0, "{args:?}: {stderr}");
        stderr
    }

    /// A container's stored `config.json` or `container.json`.
    fn stored(&self, name: &str, file: &str) -> serde_json::Value {
        let path = self.f.home().join("containers").join(name).join(file);
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn args(&self, name: &str) -> serde_json::Value {
        self.stored(name, "config.json")["process"]["args"].clone()
    }

    /// What the runtime did since the last call.
    fn trace(&self) -> String {
        let trace = self.f.trace();
        fs::write(self.f.home().join("trace"), "").unwrap();
        trace
    }

    fn containers(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.f.home().join("containers"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    /// Whether the runtime has the container in this state. It can be asked while the container starts.
    fn is(&self, name: &str, status: &str) -> bool {
        fs::read_to_string(self.f.home().join("runtime").join(name).join("state"))
            .is_ok_and(|state| state.contains(status))
    }

    fn started(&self, name: &str) {
        eventually(name, || self.is(name, "running"));
    }
}

fn signal(child: &std::process::Child, signal: i32) {
    assert_eq!(unsafe { libc::kill(child.id() as i32, signal) }, 0);
}

fn sorted(text: &str) -> Vec<&str> {
    let mut lines: Vec<_> = text.lines().collect();
    lines.sort();
    lines
}

#[test]
fn stop_and_restart_follow_the_dependency_order() {
    let p = Project::new(&[
        ("web", ", depends_on: [db]"),
        ("db", ""),
        ("job", ", profiles: [jobs]"),
    ]);
    for name in ["web", "db", "job"] {
        p.set(&format!("{name}.hold"), "");
    }
    // Before `up` there is nothing to stop.
    assert_eq!(p.ok(&["stop"]), "");
    p.ok(&["--profile", "jobs", "up", "-d"]);
    p.trace();

    // Services of a profile count, whether it is on now or not.
    assert_eq!(p.ok(&["stop"]), "web\njob\ndb\n");
    assert_eq!(p.trace(), "kill web TERM\nkill job TERM\nkill db TERM\n");
    assert_eq!(p.containers(), ["db", "job", "web"]);
    assert!(p.is("web", "stopped"));

    assert_eq!(p.ok(&["restart"]), "db\njob\nweb\n");
    for name in ["web", "db", "job"] {
        assert!(p.is(name, "running"));
    }
    p.trace();
    // A named service leaves its dependencies alone.
    assert_eq!(p.ok(&["restart", "--timeout", "3", "web"]), "web\n");
    assert_eq!(p.trace(), "kill web TERM\ndelete web\nrun web\n");
    assert_eq!(p.ok(&["stop", "-t", "3", "web"]), "web\n");
    assert!(p.is("db", "running"));

    for command in ["stop", "restart"] {
        let stderr = p.error(&[command, "web", "gone"]);
        assert!(stderr.contains("no such service: gone"), "{stderr}");
    }
    assert_eq!(p.trace(), "kill web TERM\n");
    let stderr = p.error(&["stop", "-t", "-2"]);
    assert!(stderr.contains("stop timeout must be -1"), "{stderr}");
    p.ok(&["down"]);
}

#[test]
fn exec_runs_a_command_in_a_running_service() {
    let p = Project::new(&[("web", ", environment: { A: file, B: file }")]);
    p.set("web.hold", "");
    let stderr = p.error(&["exec", "web", "ls"]);
    assert!(
        stderr.contains("service \"web\" is not running"),
        "{stderr}"
    );
    let stderr = p.error(&["exec", "gone", "ls"]);
    assert!(stderr.contains("no such service: gone"), "{stderr}");
    p.ok(&["up", "-d"]);
    p.set("web.probe-exit", "7");
    let result = finish(
        p.command(&[
            "exec",
            "-e",
            "A=flag",
            "-e",
            "SHELL_VALUE",
            "-e",
            "UNSET_VALUE",
            "-w",
            "/srv",
            "web",
            "ls",
            "-e",
            "--user",
        ])
        .env("SHELL_VALUE", "shell")
        .env_remove("UNSET_VALUE")
        .spawn()
        .unwrap(),
    );
    assert_eq!((result.0, result.1.as_str()), (7, "probe-output\n"));
    let process: serde_json::Value =
        serde_json::from_slice(&fs::read(p.f.home().join("runtime/web/probe.json")).unwrap())
            .unwrap();
    assert_eq!(process["args"], serde_json::json!(["ls", "-e", "--user"]));
    assert_eq!(process["cwd"], "/srv");
    // Without a terminal of its own, it gets none.
    assert_eq!(process["terminal"], false);
    let env = process["env"].as_array().unwrap();
    for expected in ["A=flag", "B=file", "SHELL_VALUE=shell"] {
        assert!(env.contains(&expected.into()), "{expected}: {env:?}");
    }
    assert!(!process["env"].to_string().contains("UNSET_VALUE"));

    // In the background neither its output nor its status comes back.
    let stderr = p.error(&["exec", "-d", "web", "ls"]);
    assert!(stderr.contains("exec in web"), "{stderr}");
    p.set("web.probe-exit", "0");
    p.trace();
    assert_eq!(p.ok(&["exec", "-d", "web", "ls"]), "");
    eventually("the command", || p.f.trace() == "exec web\n");
    p.ok(&["down"]);
}

#[test]
fn run_starts_the_dependencies_and_then_a_container_of_its_own() {
    let p = Project::new(&[
        (
            "web",
            ", depends_on: [db], command: [serve], restart: always, ports: ['8099:80'], environment: { A: file, B: file }, cap_drop: [CHOWN], working_dir: /app",
        ),
        ("db", ""),
        ("other", ""),
    ]);
    p.set("db.hold", "");
    p.set("once.run-exit", "9");
    let result = finish(
        p.command(&[
            "run",
            "--name",
            "once",
            "-e",
            "A=flag",
            "-e",
            "SHELL_VALUE",
            "-l",
            "team=blue",
            "--cap-add",
            "SYS_CHROOT",
            "--cap-drop",
            "KILL",
            "-u",
            "0",
            "-w",
            "/srv",
            "web",
            "check",
            "--rm",
            "-x",
        ])
        .env("SHELL_VALUE", "shell")
        .spawn()
        .unwrap(),
    );
    assert_eq!((result.0, result.1.as_str()), (9, ""), "{}", result.2);
    assert_eq!(p.trace(), "run db\nrun once\n");
    assert_eq!(p.containers(), ["db", "once"]);
    let once = p.stored("once", "container.json");
    let config = p.stored("once", "config.json");
    let process = &config["process"];
    assert_eq!(process["args"], serde_json::json!(["check", "--rm", "-x"]));
    assert_eq!(process["cwd"], "/srv");
    let capabilities = process["capabilities"]["bounding"].as_array().unwrap();
    assert!(capabilities.contains(&"CAP_SYS_CHROOT".into()));
    assert!(!capabilities.contains(&"CAP_KILL".into()));
    let env = process["env"].as_array().unwrap();
    for expected in ["A=flag", "B=file", "SHELL_VALUE=shell"] {
        assert!(env.contains(&expected.into()), "{expected}: {env:?}");
    }
    // The service's ports and restart policy are for the service itself.
    assert!(!p.f.home().join("containers/once/publish.json").exists());
    assert!(once["restart_policy"].is_null());
    let labels = &once["labels"];
    assert_eq!(labels["team"], "blue");
    assert_eq!(labels["com.docker.compose.project"], "demo");
    assert_eq!(labels["com.docker.compose.service"], "web");
    assert_eq!(labels["com.docker.compose.oneoff"], "True");

    // Without a name it gets one, and without a command the service's.
    let (code, _, stderr) = p.run(&["run", "--no-deps", "web"]);
    assert_eq!(code, 0, "{stderr}");
    let trace = p.trace();
    let name = trace.strip_prefix("run ").unwrap().trim();
    assert_eq!(name.len(), "demo-web-run-".len() + 12, "{name}");
    assert!(name.starts_with("demo-web-run-"), "{name}");
    assert_eq!(p.args(name), serde_json::json!(["serve"]));

    // `stop` is about the services; `down` leaves one-off containers that
    // ended, as Docker does.
    assert_eq!(p.ok(&["stop"]), "db\n");
    p.ok(&["down"]);
    assert_eq!(p.containers(), ["once"]);
    p.ok(&["down", "--remove-orphans"]);
    assert_eq!(p.containers(), Vec::<String>::new());
}

#[test]
fn run_removes_the_container_with_rm_and_can_leave_it_in_the_background() {
    let p = Project::new(&[("web", ", profiles: [tools], ports: ['127.0.0.1::80']")]);
    // Input reaches the command.
    let mut child = p
        .command(&["run", "--rm", "--name", "echoer", "web"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"hello\n").unwrap();
    }
    let (code, stdout, stderr) = finish(child);
    assert_eq!(
        (code, stdout.as_str()),
        (0, "previous\nreceived hello\n"),
        "{stderr}"
    );
    assert_eq!(p.containers(), Vec::<String>::new());

    p.set("back.hold", "");
    assert_eq!(
        p.ok(&["run", "-d", "--rm", "--name", "back", "web"]),
        "back\n"
    );
    assert!(p.is("back", "running"));
    assert!(!p.f.home().join("containers/back/publish.json").exists());
    p.f.ok(&["stop", "back"]);
    eventually("the removal", || p.containers().is_empty());

    // The stand-in runtime can't publish ports, so this one fails to start.
    p.run(&[
        "run",
        "-P",
        "--entrypoint",
        "sh -c",
        "--name",
        "ports",
        "web",
        "true",
    ]);
    assert!(p.f.home().join("containers/ports/publish.json").exists());
    assert_eq!(p.args("ports"), serde_json::json!(["sh", "-c", "true"]));
    let stderr = p.error(&["run", "-P", "-p", "80", "web"]);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    let stderr = p.error(&["run", "gone"]);
    assert!(stderr.contains("no such service: gone"), "{stderr}");
    p.ok(&["down"]);
}

#[test]
fn down_ends_a_foreground_run() {
    let p = Project::new(&[("web", "")]);
    p.set("once.hold", "");
    let run = p.spawn(&["run", "--name", "once", "web"]);
    p.started("once");
    p.ok(&["down"]);
    finish(run);
    assert_eq!(p.containers(), Vec::<String>::new());
}

#[test]
fn up_shows_the_output_of_its_services_until_they_have_ended() {
    let p = Project::new(&[("db", ""), ("worker", ", depends_on: [db]")]);
    p.set("db.output", "ready\nno newline");
    p.set("db.run-exit", "3");
    p.set("worker.output", "one\n\ntwo\n");
    p.set("worker.run-exit", "0");
    for _ in 0..2 {
        // The second time, the output of the first run is not shown again.
        let (code, stdout, stderr) = p.run(&["up"]);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(
            sorted(&stdout),
            [
                "db      | no newline",
                "db      | ready",
                "db exited with code 3",
                "worker  | ",
                "worker  | one",
                "worker  | two",
                "worker exited with code 0",
            ]
        );
        assert!(stdout.find("ready") < stdout.find("db exited"));
        assert!(stderr.contains("Attaching to db, worker"), "{stderr}");
    }
    assert_eq!(p.containers(), ["db", "worker"]);

    // Only the named service is followed, and no prefix is shown on request.
    let (code, stdout, _) = p.run(&["up", "--no-log-prefix", "worker"]);
    assert_eq!(
        (code, stdout.as_str()),
        (0, "one\n\ntwo\nworker exited with code 0\n")
    );
    let (_, stdout, _) = p.run(&["up", "--no-attach", "worker"]);
    assert!(!stdout.contains("worker"), "{stdout}");
    let (_, stdout, _) = p.run(&["up", "--attach-dependencies", "worker"]);
    assert!(stdout.contains("db      | ready"), "{stdout}");
    let (_, stdout, _) = p.run(&["up", "--attach", "db"]);
    assert!(
        stdout.contains("ready") && !stdout.contains("worker"),
        "{stdout}"
    );
    let stderr = p.error(&["up", "--attach", "gone"]);
    assert!(stderr.contains("no such service: gone"), "{stderr}");
}

#[test]
fn up_keeps_the_two_output_streams_apart_and_shortens_the_names() {
    let p = Project::new(&[]);
    p.file("services:\n  web: { image: fixture, network_mode: none }\n  named: { image: fixture, network_mode: none, container_name: splitter }\n");
    p.set("demo-web-1.output", "hello\n");
    p.set("demo-web-1.run-exit", "0");
    let (code, stdout, stderr) = p.run(&["up"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("web-1     | hello\n"), "{stdout}");
    assert!(stdout.contains("splitter  | out-before\n"), "{stdout}");
    assert!(stderr.contains("splitter  | err-before\n"), "{stderr}");
    assert!(!stdout.contains("err-before"), "{stdout}");
}

#[test]
fn an_interrupted_up_stops_its_services_in_reverse_order() {
    let p = Project::new(&[("db", ""), ("web", ", depends_on: [db]")]);
    p.set("db.hold", "");
    p.set("web.hold", "");
    for number in [libc::SIGINT, libc::SIGTERM] {
        let up = p.spawn(&["up"]);
        p.started("web");
        thread::sleep(Duration::from_millis(300));
        // Other commands on the project aren't held up.
        p.ok(&["ps"]);
        signal(&up, number);
        let (code, stdout, stderr) = finish(up);
        assert_eq!(code, 130, "{stderr}");
        assert!(stdout.contains("web exited with code 0"), "{stdout}");
        assert!(stderr.contains("Gracefully stopping"), "{stderr}");
        let trace = p.trace();
        assert!(trace.ends_with("kill web TERM\nkill db TERM\n"), "{trace}");
        assert_eq!(p.containers(), ["db", "web"]);
    }
}

#[test]
fn a_second_interrupt_kills_the_services() {
    let p = Project::new(&[("db", ""), ("web", ", depends_on: [db]")]);
    for name in ["db", "web"] {
        p.set(&format!("{name}.hold"), "");
        p.set(&format!("{name}.stubborn"), "");
    }
    let up = p.spawn(&["up"]);
    p.started("web");
    thread::sleep(Duration::from_millis(300));
    signal(&up, libc::SIGINT);
    eventually("the first signal", || p.f.trace().contains("kill web TERM"));
    let began = Instant::now();
    signal(&up, libc::SIGINT);
    let (code, _, stderr) = finish(up);
    assert_eq!(code, 130, "{stderr}");
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(p.is("db", "stopped") && p.is("web", "stopped"));

    // The timeout says how long the first one waits.
    let up = p.spawn(&["up", "-t", "0"]);
    p.started("web");
    thread::sleep(Duration::from_millis(300));
    signal(&up, libc::SIGINT);
    let (code, _, stderr) = finish(up);
    assert_eq!(code, 130, "{stderr}");
}

#[test]
fn up_and_run_take_several_files_and_volumes_of_the_project() {
    let p = Project::new(&[]);
    p.file("services:\n  web: { image: fixture, network_mode: none, container_name: web, command: [one], volumes: ['data:/data'] }\nvolumes: { data: {}, more: {} }\n");
    let second = p.f.root.path().join("second.yaml");
    fs::write(&second, "services: { web: { command: [two] } }\n").unwrap();
    p.ok(&["up", "-d"]);
    p.ok(&["run", "--name", "once", "-v", "more:/more", "web"]);
    let names: Vec<_> = p.stored("once", "container.json")["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mount| mount["Name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["demo_data", "demo_more"]);
    p.ok(&["down"]);

    let first = p.f.root.path().join("compose.yaml");
    let files = [
        "-f",
        first.to_str().unwrap(),
        "-f",
        second.to_str().unwrap(),
    ];
    let mut up = vec!["compose", "-p", "demo"];
    up.extend(files);
    up.extend(["up", "-d"]);
    p.f.ok(&up);
    assert_eq!(p.args("web"), serde_json::json!(["two"]));
}

#[test]
fn up_can_be_interrupted_while_it_waits_for_a_dependency() {
    let p = Project::new(&[
        (
            "db",
            ", healthcheck: { test: probe, interval: 100ms, retries: 1000 }",
        ),
        (
            "web",
            ", depends_on: { db: { condition: service_healthy } }",
        ),
    ]);
    p.set("db.hold", "");
    p.set("db.output", "starting\n");
    p.set("db.probe-exit", "1");
    let up = p.spawn(&["up"]);
    eventually("a probe", || {
        fs::read_to_string(p.f.home().join("trace")).is_ok_and(|t| t.contains("exec db\n"))
    });
    signal(&up, libc::SIGINT);
    let (code, stdout, stderr) = finish(up);
    assert_eq!(code, 130, "{stderr}");
    // Its output was shown while the start was still going on.
    assert!(stdout.contains("db   | starting\n"), "{stdout}");
    assert!(p.is("db", "stopped"));
    assert_eq!(runs(&p.f, "web"), 0);
}

#[test]
fn up_removes_new_containers_when_a_service_cannot_start() {
    let p = Project::new(&[("db", ""), ("refused", ", depends_on: [db]")]);
    p.set("db.hold", "");
    let stderr = p.error(&["up"]);
    assert!(stderr.contains("container startup failed"), "{stderr}");
    assert_eq!(p.containers(), Vec::<String>::new());
}

#[test]
fn up_can_end_with_its_first_container() {
    let p = Project::new(&[("db", ""), ("test", ", depends_on: [db]")]);
    p.set("db.hold", "");
    p.set("test.run-exit", "5");
    for args in [
        &["up", "--abort-on-container-exit"][..],
        &["up", "--abort-on-container-failure"],
        &["up", "--exit-code-from", "test"],
        &["up", "--exit-code-from", "test", "test"],
    ] {
        let (code, stdout, stderr) = p.run(args);
        assert_eq!(code, 5, "{args:?}: {stderr}");
        assert!(stdout.contains("test exited with code 5"), "{stdout}");
        if args.len() < 4 {
            assert!(p.is("db", "stopped"), "{args:?}");
        }
        p.f.ok(&["stop", "db"]);
    }
    // The status of the chosen service counts, not that of the first to end.
    let (code, _, stderr) = p.run(&["up", "--exit-code-from", "db"]);
    assert_eq!(code, 0, "{stderr}");

    let up = p.spawn(&["up"]);
    eventually("the end of test", || {
        p.is("test", "stopped") && p.is("db", "running")
    });
    thread::sleep(Duration::from_millis(300));
    p.ok(&["stop"]);
    let (code, _, stderr) = finish(up);
    assert_eq!(code, 0, "{stderr}");

    for flag in ["--abort-on-container-exit", "--attach-dependencies"] {
        let stderr = p.error(&["up", "-d", flag]);
        assert!(stderr.contains("cannot be used with"), "{stderr}");
    }
    let stderr = p.error(&["up", "--exit-code-from", "gone"]);
    assert!(stderr.contains("no such service: gone"), "{stderr}");
}

#[test]
fn up_follows_a_service_through_restarts() {
    let p = Project::new(&[("web", ", restart: on-failure")]);
    p.set("web.output", "again\n");
    p.set("web.run-exit", "4");
    let up = p.spawn(&["up"]);
    eventually("a restart", || {
        p.f.home().join("trace").exists() && runs(&p.f, "web") >= 2
    });
    p.set("web.run-exit", "0");
    let (code, stdout, stderr) = finish(up);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.starts_with("web  | again\nweb exited with code 4 (restarting)\nweb  | again\n"),
        "{stdout}"
    );
    assert!(stdout.ends_with("web exited with code 0\n"), "{stdout}");

    // `restart` from elsewhere doesn't end it either.
    p.set("web.hold", "");
    fs::remove_file(p.f.home().join("web.run-exit")).unwrap();
    p.trace();
    let up = p.spawn(&["up"]);
    p.started("web");
    thread::sleep(Duration::from_millis(300));
    p.ok(&["restart", "web"]);
    p.started("web");
    thread::sleep(Duration::from_millis(1500));
    p.ok(&["stop"]);
    let (code, stdout, stderr) = finish(up);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout.matches("web  | again\n").count(), 2, "{stdout}");
    assert_eq!(stdout.matches("web exited").count(), 2, "{stdout}");
}

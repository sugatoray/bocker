//! The commands of Compose that report: `ps`, `logs`, `images`, `ls`, `port`,
//! `top`, `stats`, `events`, `version`, `volumes` and `wait`. What they print
//! was compared with Docker Compose v5.8.1.

mod stand_in;

use std::{
    fs,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use stand_in::Engine;

const PROJECT: &str = r#"name: shop
services:
  web:
    image: fixture
    network_mode: none
    command: ["/bin/sh", "-c", "echo serving; echo oops >&2; sleep 0.1; echo two; while test -e GATE; do sleep 0.05; done"]
  db: {image: fixture, network_mode: none, volumes: ["data:/data"]}
  job: {image: fixture, network_mode: none, command: [/bin/sh, -c, "echo done; printf end; exit 3"]}
  named: {image: fixture, network_mode: none, container_name: special}
  tools: {image: fixture, network_mode: none, profiles: [extra]}
volumes: {data: , unused: }
"#;

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(10), "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The project `shop`, started, with `job` at its end.
fn shop() -> Engine {
    let engine = Engine::new();
    let file = engine.path("compose.yaml");
    // `web` runs until its file is gone, also if the test fails.
    let project = PROJECT.replace("GATE", file.to_str().unwrap());
    fs::write(&file, project).unwrap();
    engine.ok(&["compose", "up", "-d"]);
    engine.ok(&["wait", "shop-job-1"]);
    eventually("the output of web", || {
        engine.ok(&["logs", "shop-web-1"]).ends_with("two\n")
    });
    engine
}

/// Runs a command of Compose.
fn compose(engine: &Engine, args: &[&str]) -> String {
    engine.ok(&[&["compose"], args].concat())
}

fn fails(engine: &Engine, args: &[&str], message: &str) {
    let (status, error) = engine.error(&[&["compose"], args].concat());
    assert!(error.contains(message), "{args:?}: {error}");
    assert_eq!(status, 1, "{args:?}: {error}");
}

fn id(engine: &Engine, name: &str) -> String {
    let id = engine.ok(&["container", "inspect", "-f", "{{.Id}}", name]);
    id.trim().to_owned()
}

/// The cells of a table. Two spaces or more are between them.
fn cells(table: &str) -> Vec<Vec<String>> {
    let row = |line: &str| {
        line.split("  ")
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .map(str::to_owned)
            .collect()
    };
    table.lines().map(row).collect()
}

/// Publishes ports as the relay does, which needs a real container.
fn publish(engine: &Engine, name: &str) {
    let ports = json!([
        {"address": "127.0.0.1:18081", "target": 81, "protocol": "udp"},
        {"address": "127.0.0.1:18080", "target": 80, "protocol": "tcp"},
    ]);
    let path = format!("store/containers/{name}/ports.json");
    fs::write(engine.path(&path), ports.to_string()).unwrap();
}

/// Gives a container of the stand-in a process to look at: this one.
fn with_process(engine: &Engine, name: &str) {
    let state = engine.path(&format!("store/runtime/{name}/state"));
    let pid = std::process::id();
    fs::write(state, format!("{{\"status\":\"running\",\"pid\":{pid}}}\n")).unwrap();
}

#[test]
fn ps_shows_the_running_containers_of_the_services() {
    let engine = shop();
    publish(&engine, "shop-web-1");
    let table = cells(&compose(&engine, &["ps"]));
    assert_eq!(
        table[0],
        [
            "NAME", "IMAGE", "COMMAND", "SERVICE", "CREATED", "STATUS", "PORTS"
        ]
    );
    let names: Vec<&str> = table[1..].iter().map(|row| row[0].as_str()).collect();
    assert_eq!(names, ["shop-db-1", "shop-web-1", "special"]);
    let web = &table[2];
    assert_eq!(web[1..4], ["fixture", "\"/bin/sh -c 'echo se…\"", "web"]);
    assert!(web[4].ends_with(" ago") && web[5].starts_with("Up "));
    assert_eq!(web[6], "127.0.0.1:18080->80/tcp, 127.0.0.1:18081->81/udp");

    let all = compose(
        &engine,
        &["ps", "-a", "--format", "{{.Name}} {{.State}} {{.ExitCode}}"],
    );
    assert_eq!(
        all,
        "shop-db-1 running 0\nshop-job-1 exited 3\nshop-web-1 running 0\nspecial running 0\n"
    );
    // A service that has ended is not shown, but it is one.
    assert_eq!(cells(&compose(&engine, &["ps", "job"])).len(), 1);
    fails(&engine, &["ps", "web", "nope"], "no such service: nope");

    assert_eq!(
        compose(&engine, &["ps", "-q", "db", "web"]),
        format!(
            "{}\n{}\n",
            id(&engine, "shop-db-1"),
            id(&engine, "shop-web-1")
        )
    );
    assert_eq!(compose(&engine, &["ps", "--services"]), "db\nweb\nnamed\n");
    assert_eq!(
        compose(&engine, &["ps", "--services", "-a"]),
        "db\njob\nweb\nnamed\n"
    );
}

#[test]
fn ps_selects_by_status() {
    let engine = shop();
    engine.ok(&["pause", "special"]);
    let names = |options: &[&str]| {
        let args = [&["ps", "--format", "{{.Name}}"], options].concat();
        compose(&engine, &args)
    };
    assert_eq!(names(&["--status", "exited"]), "shop-job-1\n");
    assert_eq!(names(&["--filter", "status=exited"]), "shop-job-1\n");
    assert_eq!(
        names(&["--status", "paused", "--filter", "status=exited"]),
        "shop-job-1\nspecial\n"
    );
    assert_eq!(names(&["--status", "bogus"]), "");
    fails(
        &engine,
        &["ps", "--filter", "name=x"],
        "unknown filter name",
    );
    fails(
        &engine,
        &["ps", "--filter", "foo"],
        "arguments to --filter should be in form KEY=VAL",
    );
}

#[test]
fn ps_formats_have_the_fields_of_docker() {
    let engine = shop();
    publish(&engine, "shop-web-1");
    let json = compose(&engine, &["ps", "--format", "json", "web"]);
    let web: Value = serde_json::from_str(&json).unwrap();
    let fields: Vec<&str> = web
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "Command",
            "CreatedAt",
            "Engine",
            "ExitCode",
            "Health",
            "ID",
            "Image",
            "Labels",
            "LocalVolumes",
            "Mounts",
            "Name",
            "Names",
            "Networks",
            "Ports",
            "Project",
            "Publishers",
            "RunningFor",
            "Service",
            "Size",
            "State",
            "Status"
        ]
    );
    assert_eq!(web["ExitCode"], 0);
    assert_eq!(web["Project"], "shop");
    assert_eq!(web["ID"], id(&engine, "shop-web-1")[..12]);
    assert_eq!(
        web["Publishers"][0],
        json!({"URL": "127.0.0.1", "TargetPort": 80, "PublishedPort": 18080, "Protocol": "tcp"})
    );
    let print = |format| compose(&engine, &["ps", "--format", format, "web"]);
    assert_eq!(
        print("{{.Publishers}}"),
        "[80/tcp -> 127.0.0.1:18080 81/udp -> 127.0.0.1:18081]\n"
    );
    assert_eq!(
        print("{{range .Publishers}}{{.PublishedPort}},{{end}}"),
        "18080,18081,\n"
    );
    let printed: Value = serde_json::from_str(&print("{{json .Publishers}}")).unwrap();
    assert_eq!(printed, web["Publishers"]);
    assert_eq!(print(r#"{{.Label "com.docker.compose.service"}}"#), "web\n");
    assert_eq!(print("table {{.Service}}"), "SERVICE\nweb\n");
    fails(&engine, &["ps", "--format", "{{.Bogus}}"], "Bogus");
}

#[test]
fn containers_say_where_they_come_from() {
    let engine = shop();
    let label = |container: &str, name: &str| {
        let format = format!("{{{{index .Config.Labels \"com.docker.compose.{name}\"}}}}");
        let printed = engine.ok(&["container", "inspect", "-f", &format, container]);
        printed.trim().to_owned()
    };
    let folder = engine.path("").canonicalize().unwrap();
    assert_eq!(label("special", "project"), "shop");
    assert_eq!(label("special", "service"), "named");
    assert_eq!(label("special", "oneoff"), "False");
    assert_eq!(label("special", "container-number"), "1");
    assert_eq!(
        label("special", "project.config_files"),
        folder.join("compose.yaml").to_str().unwrap()
    );
    assert_eq!(
        label("special", "project.working_dir"),
        folder.to_str().unwrap().trim_end_matches('/')
    );
}

#[test]
fn a_container_of_compose_run_is_shown_only_when_asked_for() {
    let engine = shop();
    let args = ["compose", "run", "-d", "--name", "extra", "tools"];
    engine.ok(&args);
    let names = |options: &[&str]| {
        let args = [&["ps", "--format", "{{.Name}}"], options].concat();
        compose(&engine, &args)
    };
    assert!(!names(&[]).contains("extra"));
    assert_eq!(names(&["-a", "tools"]), "extra\n");
    assert!(names(&["--status", "running"]).contains("extra"));
    let images = compose(&engine, &["images"]);
    assert!(images.contains("extra"), "{images}");
    assert!(compose(&engine, &["ls"]).contains("running(4)"));
}

#[test]
fn ps_can_leave_out_the_services_that_are_gone_from_the_file() {
    let engine = shop();
    fs::write(
        engine.path("compose.yaml"),
        "name: shop\nservices:\n  db: {image: fixture, network_mode: none}\n",
    )
    .unwrap();
    let print = |options: &[&str]| compose(&engine, &[&["ps", "--services"], options].concat());
    assert_eq!(print(&[]), "db\nweb\nnamed\n");
    assert_eq!(print(&["--orphans=false"]), "db\n");
    fails(&engine, &["ps", "web"], "no such service: web");
}

#[test]
fn logs_have_the_container_before_each_line() {
    let engine = shop();
    let all = compose(&engine, &["logs"]);
    let mut lines: Vec<&str> = all.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "job-1    | done",
            "job-1    | end",
            "web-1    | oops",
            "web-1    | serving",
            "web-1    | two",
        ]
    );
    let result = engine.run(&["compose", "logs", "--tail", "1", "web"]);
    assert_eq!(result.stdout, b"web-1  | two\n");
    assert!(result.stderr.is_empty());
    assert_eq!(
        compose(&engine, &["logs", "--no-log-prefix", "-n", "1", "web"]),
        "two\n"
    );
    assert_eq!(compose(&engine, &["logs", "--tail", "0"]), "");
    let timed = compose(&engine, &["logs", "-t", "--no-color", "-n1", "web"]);
    let time = timed
        .strip_prefix("web-1  | ")
        .and_then(|rest| rest.strip_suffix("Z two\n"));
    assert_eq!(time.expect(&timed).len(), 29, "{timed}");
    assert_eq!(compose(&engine, &["logs", "--until", "1h", "web"]), "");
    assert!(compose(&engine, &["logs", "--since", "1h", "web"]).contains("two"));

    // A service without a container, or whose container wrote nothing.
    assert_eq!(compose(&engine, &["logs", "tools", "named"]), "");
    fails(&engine, &["logs", "nope"], "no such service: nope");
    fails(&engine, &["logs", "--since", "bogus"], "bogus");

    assert!(compose(&engine, &["logs", "--index", "1", "web"]).contains("two"));
    fails(
        &engine,
        &["logs", "--index", "2", "web"],
        "service \"web\" is not running container #2",
    );
    fails(
        &engine,
        &["logs", "--index", "1"],
        "--index requires one service to be selected",
    );
}

#[test]
fn logs_follow_the_containers_through_their_runs() {
    let engine = Engine::new();
    let gate = engine.path("gate");
    let script = format!(
        "echo began; while ! test -e {}; do sleep 0.05; done; echo over; exit 4",
        gate.display()
    );
    let file = json!({"name": "shop", "services": {
        "web": {"image": "fixture", "network_mode": "none", "command": ["/bin/sh", "-c", script]},
        "other": {"image": "fixture", "network_mode": "none", "command": ["/bin/sh", "-c", "echo here"]},
    }});
    fs::write(engine.path("compose.yaml"), file.to_string()).unwrap();
    engine.ok(&["compose", "up", "-d"]);
    let output = engine.path("output");
    let follow = |args: &[&str]| {
        engine
            .command(&[&["compose", "logs", "-f"], args].concat())
            .stdout(Stdio::from(fs::File::create(&output).unwrap()))
            .spawn()
            .unwrap()
    };
    let seen = || fs::read_to_string(&output).unwrap();

    let mut logs = follow(&["web"]);
    eventually("the first line", || seen() == "web-1  | began\n");
    fs::write(&gate, "").unwrap();
    assert!(logs.wait().unwrap().success());
    assert_eq!(
        seen(),
        "web-1  | began\nweb-1  | over\nweb-1 exited with code 4\n"
    );

    // Nothing runs, so it waits for the next run, and does not repeat.
    let mut logs = follow(&["--tail", "1"]);
    eventually("the last lines", || {
        let seen = seen();
        seen.contains("web-1    | over\n") && seen.contains("other-1  | here\n")
    });
    fs::write(&output, "").unwrap();
    fs::remove_file(&gate).unwrap();
    engine.ok(&["start", "shop-web-1"]);
    eventually("the next run", || seen().contains("began"));
    fs::write(&gate, "").unwrap();
    assert!(logs.wait().unwrap().success());
    let seen = seen();
    let lines: Vec<&str> = seen.trim_start_matches('\0').lines().collect();
    assert_eq!(
        lines,
        [
            "web-1    | began",
            "web-1    | over",
            "web-1 exited with code 4"
        ]
    );
}

#[test]
fn images_of_the_containers_are_listed() {
    let engine = shop();
    let table = cells(&compose(&engine, &["images", "web", "job"]));
    assert_eq!(
        table[0],
        [
            "CONTAINER",
            "REPOSITORY",
            "TAG",
            "PLATFORM",
            "IMAGE ID",
            "SIZE",
            "CREATED"
        ]
    );
    assert_eq!(table[1][..3], ["shop-job-1", "fixture", "latest"]);
    assert_eq!(table[2][0], "shop-web-1");
    assert!(table[1][3].starts_with("linux/"));
    assert_eq!(table[1][4].len(), 12);
    let ids = compose(&engine, &["images", "-q"]);
    assert_eq!(ids.trim().len(), 64, "{ids}");

    let json: Value =
        serde_json::from_str(&compose(&engine, &["images", "--format", "json"])).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 4);
    assert_eq!(json[0]["ContainerName"], "shop-db-1");
    assert_eq!(json[0]["ID"], format!("sha256:{}", ids.trim()));
    assert!(json[0]["Size"].is_u64());
    // As in Docker, an unknown service is no error here.
    assert_eq!(cells(&compose(&engine, &["images", "nope"])).len(), 1);

    // The name of an image can go to another one.
    fs::write(engine.context().join("payload"), b"changed").unwrap();
    let context = engine.context();
    engine.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
    let table = cells(&compose(&engine, &["images", "web"]));
    assert_eq!(table[1][1..3], ["<none>", "<none>"]);
}

#[test]
fn ls_shows_the_projects() {
    let engine = shop();
    let other = engine.path("other");
    fs::create_dir(&other).unwrap();
    fs::write(
        other.join("compose.yaml"),
        "services:\n  a: {image: fixture, network_mode: none, command: [/bin/sh, -c, exit 1]}\n",
    )
    .unwrap();
    let status = engine
        .command(&["compose", "up", "-d"])
        .current_dir(&other)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    engine.ok(&["wait", "other-a-1"]);
    engine.start("stranger");
    let file = engine.path("compose.yaml").canonicalize().unwrap();
    let file = file.to_str().unwrap();

    // It needs no project of its own.
    let ls = |args: &[&str]| {
        let output = engine
            .command(&[&["compose", "ls"], args].concat())
            .current_dir("/")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(
        ls(&[]),
        format!(
            "{:20}{:20}CONFIG FILES\n{:20}{:20}{file}\n",
            "NAME", "STATUS", "shop", "running(3)"
        )
    );
    let all = cells(&ls(&["-a"]));
    assert_eq!(all[1][..2], ["other", "exited(1)"]);
    assert_eq!(all[2][..2], ["shop", "exited(1), running(3)"]);
    assert_eq!(ls(&["-a", "-q"]), "other\nshop\n");
    assert_eq!(ls(&["-aq", "--filter", "name=^o"]), "other\n");
    let json: Value = serde_json::from_str(&ls(&["--format", "json"])).unwrap();
    assert_eq!(
        json,
        json!([{"Name": "shop", "Status": "running(3)", "ConfigFiles": file}])
    );
    fails(
        &engine,
        &["ls", "--filter", "foo=x"],
        "invalid filter 'foo'",
    );
}

#[test]
fn port_prints_where_a_port_is_published() {
    let engine = shop();
    publish(&engine, "shop-web-1");
    assert_eq!(
        compose(&engine, &["port", "web", "80"]),
        "127.0.0.1:18080\n"
    );
    assert_eq!(
        compose(&engine, &["port", "web"]),
        "80/tcp -> 127.0.0.1:18080\n81/udp -> 127.0.0.1:18081\n"
    );
    assert_eq!(
        compose(&engine, &["port", "--protocol", "udp", "web", "81"]),
        "127.0.0.1:18081\n"
    );
    assert_eq!(compose(&engine, &["port", "db"]), "");
    fails(
        &engine,
        &["port", "web", "81"],
        "no port 81/tcp for container shop-web-1: 80/tcp, 81/udp",
    );
    for service in ["job", "nope"] {
        let message = format!("service {service:?} is not running");
        fails(&engine, &["port", service, "80"], &message);
    }
    fails(
        &engine,
        &["port", "--index", "2", "web", "80"],
        "service \"web\" is not running container #2",
    );
}

#[test]
fn volumes_are_those_of_the_project() {
    let engine = shop();
    engine.ok(&["volume", "create", "stranger"]);
    assert_eq!(
        cells(&compose(&engine, &["volumes"])),
        [["DRIVER", "VOLUME NAME"], ["local", "shop_data"]]
    );
    assert_eq!(compose(&engine, &["volumes", "-q", "db"]), "shop_data\n");
    assert_eq!(compose(&engine, &["volumes", "-q", "web"]), "");
    let json: Value =
        serde_json::from_str(&compose(&engine, &["volumes", "--format", "json"])).unwrap();
    assert_eq!(json["Name"], "shop_data");
    fails(&engine, &["volumes", "nope"], "no such service: nope");
}

#[test]
fn top_and_stats_look_at_the_processes() {
    let engine = shop();
    with_process(&engine, "shop-web-1");
    let table = cells(&compose(&engine, &["top", "web", "job", "nope"]));
    assert_eq!(table[0][..4], ["SERVICE", "#", "UID", "PID"]);
    assert_eq!(table[1][..2], ["web", "1"]);
    assert_eq!(table[1][3], std::process::id().to_string());
    assert_eq!(compose(&engine, &["top", "job"]), "");

    let stats = |args: &[&str]| compose(&engine, &[&["stats", "--no-stream"], args].concat());
    let table = cells(&stats(&["web"]));
    assert_eq!(table[0][..3], ["CONTAINER ID", "NAME", "CPU %"]);
    assert_eq!(table[1][1], "shop-web-1");
    // Nothing to show is no table.
    assert_eq!(stats(&["job"]), "");
    assert_eq!(stats(&["nope"]), "");
    assert_eq!(
        stats(&["-a", "--format", "{{.Name}}", "job"]),
        "shop-job-1\n"
    );

    for name in ["shop-db-1", "special"] {
        engine.ok(&["stop", name]);
    }
    let sum: Value = serde_json::from_str(&stats(&["--aggregate", "--format", "json"])).unwrap();
    assert_eq!(
        (&sum["Project"], &sum["Containers"]),
        (&json!("shop"), &json!(1))
    );
    assert!(sum["PIDs"].as_u64().unwrap() >= 1, "{sum}");
    let table = cells(&stats(&["--aggregate"]));
    assert_eq!(table[0][..2], ["PROJECT", "CONTAINERS"]);
    let table = cells(&stats(&["--all-projects"]));
    assert_eq!(table[0][..3], ["PROJECT", "NAME", "CPU %"]);
    assert_eq!(table[1][..2], ["shop", "shop-web-1"]);
    fails(
        &engine,
        &["stats", "--aggregate", "web"],
        "--aggregate report on whole projects and cannot be used with a SERVICE",
    );
}

#[test]
fn events_are_those_of_the_services() {
    let engine = shop();
    let script = ["/bin/sh", "-c", "exit 0"];
    engine.ok(&[&["compose", "run", "--name", "extra", "job"][..], &script].concat());
    engine.start("stranger");
    let events = |args: &[&str]| {
        let args = [&["events", "--since", "1h", "--until", "0s"], args].concat();
        compose(&engine, &args)
    };
    let job = events(&["--json", "job"]);
    let job: Vec<Value> = job
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let actions: Vec<&str> = job.iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["create", "start", "die"]);
    let die = &job[2];
    assert_eq!(die["service"], "job");
    assert_eq!(die["type"], "container");
    assert_eq!(die["id"], id(&engine, "shop-job-1"));
    assert_eq!(
        die["attributes"],
        json!({"exitCode": "3", "image": "fixture", "name": "shop-job-1"})
    );
    assert!(die["time"].as_str().unwrap().ends_with('Z'));

    let all = events(&[]);
    assert!(!all.contains("stranger") && !all.contains("extra"), "{all}");
    let line = all.lines().find(|line| line.contains(" die ")).unwrap();
    let (_, line) = line.split_at("2027-01-01 13:39:31.251125".len());
    assert_eq!(
        line,
        format!(
            " container die {} (exitCode=3, image=fixture, name=shop-job-1)",
            id(&engine, "shop-job-1")
        )
    );
    fails(&engine, &["events", "nope"], "no such service: nope");
}

#[test]
fn version_needs_no_project() {
    let engine = Engine::new();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        compose(&engine, &["version"]),
        format!("Bocker Compose version v{version}\n")
    );
    assert_eq!(
        compose(&engine, &["version", "--short"]),
        format!("{version}\n")
    );
    assert_eq!(
        compose(&engine, &["version", "-f", "json"]),
        format!("{{\"version\":\"v{version}\"}}\n")
    );
}

#[test]
fn wait_returns_the_status_of_the_last_that_ends() {
    let engine = shop();
    let line = |name: &str, code: i32| {
        format!(
            "container \"{}\" exited with status code {code}\n",
            id(&engine, name)
        )
    };
    let db = line("shop-db-1", 0);
    let result = engine.run(&["compose", "wait", "job"]);
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        line("shop-job-1", 3)
    );

    let mut wait = engine
        .command(&["compose", "wait", "db", "job"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(300));
    assert!(wait.try_wait().unwrap().is_none());
    engine.ok(&["stop", "shop-db-1"]);
    let result = wait.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(0));
    let printed = String::from_utf8(result.stdout).unwrap();
    assert_eq!(printed, format!("{}{db}", line("shop-job-1", 3)));

    fails(&engine, &["wait", "nope"], "no such service: nope");
    fails(
        &engine,
        &["wait", "tools"],
        "no containers for project \"shop\"",
    );
    fails(&engine, &["wait"], "");

    let result = engine.run(&["compose", "wait", "--down-project", "web", "job"]);
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(engine.ok(&["ps", "-aq"]), "");
}

#[test]
fn a_project_is_found_by_its_name_without_a_file() {
    let engine = shop();
    publish(&engine, "shop-web-1");
    let run = |project: &str, args: &[&str]| {
        let result = engine
            .command(&[&["compose", "-p", project], args].concat())
            .current_dir("/")
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    assert_eq!(run("shop", &["ps", "--services"]), "db\nweb\nnamed\n");
    assert_eq!(run("shop", &["logs", "-n", "1", "web"]), "web-1  | two\n");
    assert_eq!(run("shop", &["port", "web", "80"]), "127.0.0.1:18080\n");
    assert_eq!(run("shop", &["volumes", "-q"]), "shop_data\n");
    assert_eq!(cells(&run("shop", &["images", "web"])).len(), 2);
    // There is no list of services to check a name against.
    assert_eq!(run("shop", &["ps", "-q", "nope"]), "");
    assert_eq!(run("unknown", &["ps", "-q"]), "");
    assert_eq!(run("unknown", &["logs"]), "");
    let result = engine
        .command(&["compose", "ps"])
        .current_dir("/")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
}

#[test]
fn logs_choose_the_services_whose_profiles_are_on() {
    let engine = Engine::new();
    let service = |name: &str| {
        json!({
            "image": "fixture",
            "network_mode": "none",
            "command": ["/bin/sh", "-c", format!("echo {name}")],
        })
    };
    let mut services = json!({"web": service("web"), "gone": service("gone")});
    services["extra"] = service("extra");
    services["extra"]["profiles"] = json!(["x"]);
    let write = |services: &Value| {
        let file = json!({"name": "shop", "services": services});
        fs::write(engine.path("compose.yaml"), file.to_string()).unwrap();
    };
    write(&services);
    compose(&engine, &["--profile", "x", "up", "-d"]);
    for name in ["web", "gone", "extra"] {
        engine.ok(&["wait", &format!("shop-{name}-1")]);
    }
    services.as_object_mut().unwrap().remove("gone");
    write(&services);

    assert_eq!(compose(&engine, &["logs"]), "web-1  | web\n");
    assert_eq!(
        compose(&engine, &["--profile", "x", "logs"]),
        "extra-1  | extra\nweb-1    | web\n"
    );
    assert_eq!(compose(&engine, &["logs", "extra"]), "extra-1  | extra\n");
    // With `-p` and no `-f`, the file in this folder does not matter.
    let all = "extra-1  | extra\ngone-1   | gone\nweb-1    | web\n";
    assert_eq!(compose(&engine, &["-p", "shop", "logs"]), all);
    let args = ["-p", "shop", "-f", "compose.yaml", "logs"];
    assert_eq!(compose(&engine, &args), "web-1  | web\n");
    let names = |options: &[&str]| {
        let args = [&["ps", "-a", "--format", "{{.Name}}"], options].concat();
        compose(&engine, &args)
    };
    assert_eq!(names(&["--orphans=false"]), "shop-web-1\n");
    assert_eq!(names(&[]), "shop-extra-1\nshop-gone-1\nshop-web-1\n");
}

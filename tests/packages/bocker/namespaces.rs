//! Options of `run` and `create` for the runtime: what a container shares
//! with the host or another container, `--sysctl`, `--umask` and
//! `--oom-score-adj`. `runtime.sh` tries them with the real runtime.

mod stand_in;

use std::fs;

use serde_json::{Value, json};
use stand_in::Engine;

fn spec(engine: &Engine, name: &str) -> Value {
    let path = engine.path("store/containers").join(name);
    serde_json::from_slice(&fs::read(path.join("config.json")).unwrap()).unwrap()
}

/// The spec and `HostConfig` of a new container with these options.
fn create(engine: &Engine, name: &str, options: &[&str]) -> (Value, Value) {
    engine.ok(&[&["create", "--name", name], options, &["fixture"]].concat());
    let text = engine.ok(&["inspect", "-f", "{{json .HostConfig}}", name]);
    (spec(engine, name), serde_json::from_str(&text).unwrap())
}

fn kinds(spec: &Value) -> Vec<&str> {
    let all = spec["linux"]["namespaces"].as_array().unwrap();
    all.iter().map(|n| n["type"].as_str().unwrap()).collect()
}

fn mount<'a>(spec: &'a Value, target: &str) -> Option<&'a Value> {
    let all = spec["mounts"].as_array().unwrap();
    all.iter().find(|mount| mount["destination"] == target)
}

#[test]
fn a_container_has_namespaces_of_its_own() {
    let engine = Engine::new();
    let (spec, host) = create(&engine, "plain", &[]);
    for kind in ["pid", "ipc", "uts", "mount", "user", "network", "cgroup"] {
        assert!(kinds(&spec).contains(&kind), "{kind}");
    }
    for (field, value) in [
        ("IpcMode", json!("private")),
        ("PidMode", json!("")),
        ("UTSMode", json!("")),
        ("CgroupnsMode", json!("private")),
        ("UsernsMode", json!("")),
        ("CgroupParent", json!("")),
        ("OomScoreAdj", json!(0)),
        ("Sysctls", Value::Null),
        ("Umask", Value::Null),
    ] {
        assert_eq!(host[field], value, "{field}");
    }
}

#[test]
fn a_container_can_use_the_namespaces_of_the_host() {
    let engine = Engine::new();
    let options = [
        "--ipc",
        "host",
        "--pid",
        "host",
        "--uts=host",
        "--cgroupns=host",
    ];
    let (spec, host) = create(
        &engine,
        "open",
        &[&options[..], &["--userns", "host"]].concat(),
    );
    for kind in ["pid", "ipc", "uts", "cgroup"] {
        assert!(!kinds(&spec).contains(&kind), "{kind}");
    }
    // Root in the container is still the user.
    assert!(kinds(&spec).contains(&"user"));
    for field in [
        "IpcMode",
        "PidMode",
        "UTSMode",
        "CgroupnsMode",
        "UsernsMode",
    ] {
        assert_eq!(host[field], "host", "{field}");
    }
    let shm = mount(&spec, "/dev/shm").unwrap();
    assert_eq!(
        (&shm["type"], &shm["source"]),
        (&json!("bind"), &json!("/dev/shm"))
    );
    assert_eq!(mount(&spec, "/proc").unwrap()["options"][0], "rbind");
    // The runtime refuses a name for the host, and Docker shows the container's.
    assert!(spec.get("hostname").is_none());
    assert_eq!(
        engine.ok(&["inspect", "-f", "{{.Config.Hostname}}", "open"]),
        "open\n"
    );
    engine.ok(&["start", "open"]);

    let (spec, host) = create(&engine, "none", &["--ipc", "none"]);
    assert!(mount(&spec, "/dev/shm").is_none());
    assert_eq!(host["IpcMode"], "none");
}

#[test]
fn modes_that_docker_does_not_know_are_refused() {
    let engine = Engine::new();
    for (option, value) in [
        ("--ipc", "bogus"),
        ("--ipc", "container:"),
        ("--pid", "private"),
        ("--uts", "container:a"),
        ("--cgroupns", "bogus"),
        ("--userns", "private"),
        ("--umask", "9"),
        ("--umask", ""),
        ("--sysctl", "kernel.pid_max=1"),
        ("--sysctl", "kernel.hostname=x"),
        ("--sysctl", "net.core.somaxconn"),
        ("--oom-score-adj", "1001"),
        ("--oom-score-adj", "x"),
    ] {
        let (status, error) = engine.error(&["run", option, value, "fixture"]);
        assert_eq!(status, 125, "{option} {value}: {error}");
    }
    for (options, reason) in [
        (["--uts=host", "-h", "x"], "UTS mode"),
        (["--uts=host", "--domainname", "x"], "UTS mode"),
        (
            ["--network=host", "--sysctl", "net.core.somaxconn=9"],
            "network namespace",
        ),
        (
            ["--ipc=host", "--sysctl", "kernel.shmmax=9"],
            "IPC namespace",
        ),
    ] {
        let (status, error) = engine.error(&[&["run"], &options[..], &["fixture"]].concat());
        assert_eq!(status, 125);
        assert!(error.contains(reason), "{error}");
    }
    assert_eq!(engine.ok(&["ps", "-aq"]), "");
}

#[test]
fn another_container_has_to_run_and_to_share() {
    let engine = Engine::new();
    for option in ["--ipc", "--pid"] {
        let (status, error) = engine.error(&["create", option, "container:nobody", "fixture"]);
        assert_eq!(status, 1);
        assert!(error.contains("nobody"), "{error}");
    }
    engine.ok(&["create", "--name", "first", "--ipc", "shareable", "fixture"]);
    let id = engine.ok(&["inspect", "-f", "{{.Id}}", "first"]);
    let named = format!("container:{}", id.trim());
    let (_, host) = create(
        &engine,
        "second",
        &["--pid=container:first", "--ipc=container:first"],
    );
    assert_eq!(host["PidMode"], named);
    assert_eq!(host["IpcMode"], named);
    // The ID still finds it under another name.
    engine.ok(&["rename", "first", "renamed"]);
    let (_, error) = engine.error(&["start", "second"]);
    assert!(
        error.contains("container renamed is not running"),
        "{error}"
    );
}

#[test]
fn kernel_settings_reach_the_runtime() {
    let engine = Engine::new();
    let options = [
        "--sysctl",
        "net.ipv4.ip_forward=1",
        "--sysctl",
        "kernel.sem=1 2 3 4",
        "--sysctl",
        "fs.mqueue.msg_max=5",
        "--sysctl",
        "fs.mqueue.msg_max=6",
        "--umask",
        "027",
        "--oom-score-adj",
        "500",
    ];
    let (spec, host) = create(&engine, "tuned", &options);
    let given =
        json!({"net.ipv4.ip_forward": "1", "kernel.sem": "1 2 3 4", "fs.mqueue.msg_max": "6"});
    for (key, value) in given.as_object().unwrap() {
        assert_eq!(&spec["linux"]["sysctl"][key], value);
    }
    // Without Bocker's own setting for ports below 1024.
    assert_eq!(host["Sysctls"], given);
    assert_eq!(spec["process"]["user"]["umask"], 0o27);
    assert_eq!(host["Umask"], 0o27);
    assert_eq!(spec["process"]["oomScoreAdj"], 500);
    assert_eq!(host["OomScoreAdj"], 500);
    engine.ok(&["start", "tuned"]);

    create(&engine, "precious", &["--oom-score-adj", "-1000"]);
    let (_, error) = engine.error(&["start", "precious"]);
    assert!(error.contains("only root"), "{error}");
}

#[test]
fn a_cgroup_parent_holds_the_container_and_its_processes_end_with_it() {
    let engine = Engine::new();
    let root = engine.path("cgroups");
    fs::create_dir(&root).unwrap();
    let run = |args: &[&str]| {
        let mut command = engine.command(args);
        command
            .env("BOCKER_CGROUP_ROOT_PATH", &root)
            .output()
            .unwrap()
    };
    let folder = root.join("up/there/box");
    let script = format!(": > {}/cgroup.procs", folder.display());
    let result = run(&[
        "run",
        "--name",
        "box",
        "--pid=host",
        "--cgroup-parent",
        "/up/x/../there",
        "fixture",
        "/bin/sh",
        "-c",
        &script,
    ]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        spec(&engine, "box")["linux"]["cgroupsPath"],
        "/up/there/box"
    );
    assert_eq!(fs::read_to_string(folder.join("cgroup.kill")).unwrap(), "1");

    // A PID namespace of its own ends them without help.
    let result = run(&[
        "run",
        "--name",
        "own",
        "--cgroup-parent",
        "/up",
        "fixture",
        "/bin/sh",
        "-c",
        ":",
    ]);
    assert!(result.status.success(), "{result:?}");
    assert!(root.join("up/own").is_dir() && !root.join("up/own/cgroup.kill").exists());

    fs::write(root.join("file"), "").unwrap();
    let result = run(&["run", "--cgroup-parent", "/file", "fixture"]);
    assert_eq!(result.status.code(), Some(125));
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("--cgroup-parent /file"), "{error}");
}

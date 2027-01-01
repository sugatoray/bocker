//! `POST /containers/create` with the settings of the newer `run` options.
//! The bodies are those that the client of Docker 29.10.2 sends.

use serde_json::{Value, json};

mod stand_in;
use stand_in::Engine;
#[path = "stand_in/api.rs"]
mod api;
use api::Api;

const IMAGE: &str = "fixture";

fn create(api: &Api, name: &str, body: &Value) -> (u16, Value) {
    let path = format!("/v1.47/containers/create?name={name}");
    let mut answer = api.send("POST", &path, &body.to_string());
    (answer.status, answer.next().unwrap())
}

/// Creates a container, and returns what `inspect` shows.
fn created(api: &Api, name: &str, body: &Value) -> Value {
    let (status, answer) = create(api, name, body);
    assert_eq!(status, 201, "{answer}");
    api.get(&format!("/containers/{name}/json"))
}

#[test]
fn the_newer_settings_reach_the_container() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "data", "-v", "/shared", IMAGE]);
    let api = Api::new(&engine);
    let host = json!({
        "LogConfig": {"Type": "local", "Config": {"max-size": "1m", "max-file": "2"}},
        "VolumeDriver": "local",
        "VolumesFrom": ["data:ro"],
        "Annotations": {"a.b": "c=d"},
        "CgroupnsMode": "private",
        "IpcMode": "shareable",
        "PidMode": "host",
        "UsernsMode": "host",
        "CgroupParent": "/jobs",
        "OomScoreAdj": 1000,
        "Sysctls": {"net.core.somaxconn": "99", "kernel.sem": "1 2 3 4"},
        "Devices": [
            {"PathOnHost": "/dev/null", "PathInContainer": "/dev/more", "CgroupPermissions": "rw"},
        ],
    });
    let body = json!({
        "Image": IMAGE,
        "Hostname": "box",
        "Domainname": "example.org",
        "AttachStdout": true,
        "Healthcheck": {"Test": ["CMD-SHELL", "probe"], "StartInterval": 3_000_000_000_i64},
        "HostConfig": host,
    });
    let shown = created(&api, "full", &body);
    for (field, expected) in host.as_object().unwrap() {
        assert_eq!(&shown["HostConfig"][field], expected, "{field}");
    }
    let config = &shown["Config"];
    assert_eq!(config["Hostname"], "box");
    assert_eq!(config["Domainname"], "example.org");
    let attached = ["AttachStdin", "AttachStdout", "AttachStderr"].map(|key| &config[key]);
    assert_eq!(attached, [&json!(false), &json!(true), &json!(false)]);
    assert_eq!(config["Healthcheck"]["StartInterval"], 3_000_000_000_i64);
    let mounted = &shown["Mounts"][0];
    assert_eq!(mounted["Destination"], "/shared");
    assert_eq!(mounted["RW"], false);

    // The same as with the options of `bocker create`.
    let spec = |name: &str| -> Value {
        let path = format!("store/containers/{name}/config.json");
        serde_json::from_slice(&std::fs::read(engine.path(&path)).unwrap()).unwrap()
    };
    engine.ok(&[
        "create",
        "--name=same",
        "--hostname=box",
        "--domainname=example.org",
        "--annotation=a.b=c=d",
        "--ipc=shareable",
        "--pid=host",
        "--sysctl=net.core.somaxconn=99",
        "--sysctl=kernel.sem=1 2 3 4",
        "--oom-score-adj=1000",
        "--device=/dev/null:/dev/more:rw",
        IMAGE,
    ]);
    let (api, cli) = (spec("full"), spec("same"));
    for field in [
        "hostname",
        "domainname",
        "annotations",
        "/linux/sysctl",
        "/linux/namespaces",
    ] {
        let pointer = format!("/{}", field.trim_start_matches('/'));
        assert!(api.pointer(&pointer).is_some(), "{field}");
        assert_eq!(api.pointer(&pointer), cli.pointer(&pointer), "{field}");
    }
    assert_eq!(api["process"]["oomScoreAdj"], 1000);
}

#[test]
fn a_plain_request_of_the_docker_client_changes_nothing() {
    let engine = Engine::new();
    let api = Api::new(&engine);
    let body = json!({
        "Hostname": "", "Domainname": "", "User": "", "AttachStdin": false,
        "AttachStdout": true, "AttachStderr": true, "Tty": false, "OpenStdin": false,
        "StdinOnce": false, "Env": null, "Cmd": null, "Image": IMAGE, "Volumes": {},
        "WorkingDir": "", "Entrypoint": null, "Labels": {},
        "HostConfig": {
            "Binds": null, "ContainerIDFile": "", "LogConfig": {"Type": "", "Config": {}},
            "NetworkMode": "default", "RestartPolicy": {"Name": "no", "MaximumRetryCount": 0},
            "VolumeDriver": "", "VolumesFrom": null, "ConsoleSize": [0, 0], "CgroupnsMode": "",
            "IpcMode": "", "Cgroup": "", "OomScoreAdj": 0, "PidMode": "", "UTSMode": "",
            "UsernsMode": "", "CgroupParent": "", "Devices": [], "MemorySwappiness": -1,
        },
        "NetworkingConfig": {"EndpointsConfig": {"default": {"MacAddress": "", "GwPriority": 0}}},
    });
    let shown = created(&api, "plain", &body);
    engine.ok(&["create", "--name", "cli", IMAGE]);
    let same = api.get("/containers/cli/json");
    assert_eq!(shown["HostConfig"], same["HostConfig"]);
    assert_eq!(shown["Mounts"], same["Mounts"]);
    assert_eq!(shown["Config"]["Hostname"], "plain");
}

#[test]
fn modes_can_name_other_containers_and_the_host() {
    let engine = Engine::new();
    engine.start("first");
    let api = Api::new(&engine);
    let host = json!({"UTSMode": "host", "IpcMode": "host", "CgroupnsMode": "host"});
    let shown = created(&api, "open", &json!({"Image": IMAGE, "HostConfig": host}));
    for (field, expected) in host.as_object().unwrap() {
        assert_eq!(&shown["HostConfig"][field], expected, "{field}");
    }
    let body = json!({"Image": IMAGE, "HostConfig": {"PidMode": "container:nope"}});
    assert_eq!(create(&api, "lost", &body).0, 400);
}

#[test]
fn the_endpoint_has_the_mac_address_and_the_gateway_priority() {
    let engine = Engine::new();
    engine.ok(&["network", "create", "front"]);
    let api = Api::new(&engine);
    let on_front = |endpoint: Value| {
        json!({
            "Image": IMAGE,
            "HostConfig": {"NetworkMode": "front"},
            "NetworkingConfig": {"EndpointsConfig": {"front": endpoint}},
        })
    };
    let endpoint = json!({"MacAddress": "02:42:AC:11:00:02", "GwPriority": -5});
    let shown = created(&api, "new", &on_front(endpoint));
    let shown = &shown["NetworkSettings"]["Networks"]["front"];
    assert_eq!(shown["MacAddress"], "02:42:ac:11:00:02");
    assert_eq!(shown["GwPriority"], -5);

    // Clients before API 1.44 give it for the container.
    let mut body = on_front(json!({}));
    body["MacAddress"] = json!("02:42:ac:11:00:03");
    let shown = created(&api, "old", &body);
    let shown = &shown["NetworkSettings"]["Networks"]["front"];
    assert_eq!(shown["MacAddress"], "02:42:ac:11:00:03");

    // Two different ones, with Docker's words.
    body["NetworkingConfig"]["EndpointsConfig"]["front"]["MacAddress"] = json!("02:42:ac:11:00:04");
    let (status, answer) = create(&api, "both", &body);
    assert_eq!(status, 400, "{answer}");
}

#[test]
fn volumes_without_a_source_are_made() {
    let engine = Engine::new();
    let api = Api::new(&engine);
    let body = json!({
        "Image": IMAGE,
        "Volumes": {"/data": {}, "/bound": {}, "/mounted": {}, "/scratch/": {}},
        "HostConfig": {
            "Binds": ["named:/bound"],
            "Mounts": [{"Type": "volume", "Source": "other", "Target": "/mounted"}],
            "Tmpfs": {"/scratch": ""},
        },
    });
    let shown = created(&api, "full", &body);
    let mounts = shown["Mounts"].as_array().unwrap();
    let at = |target: &str| mounts.iter().find(|mount| mount["Destination"] == target);
    assert_eq!(at("/data").unwrap()["Type"], "volume");
    assert_eq!(at("/bound").unwrap()["Name"], "named");
    assert_eq!(at("/mounted").unwrap()["Name"], "other");
    assert_eq!(shown["Config"]["Volumes"], json!({"/data": {}}));
}

#[test]
fn what_bocker_cannot_do_is_an_error() {
    let engine = Engine::new();
    let api = Api::new(&engine);
    let host = |host: Value| json!({"Image": IMAGE, "HostConfig": host});
    for (body, expected) in [
        (
            host(json!({"LogConfig": {"Type": "syslog"}})),
            "unsupported log driver \"syslog\"",
        ),
        (
            host(json!({"LogConfig": {"Type": "json-file", "Config": {"x": "y"}}})),
            "unknown log opt 'x' for json-file log driver",
        ),
        (host(json!({"IpcMode": "bad"})), "invalid IPC mode"),
        (host(json!({"VolumesFrom": ["nope"]})), "nope"),
        (host(json!({"VolumeDriver": "nfs"})), "nfs"),
        (
            host(json!({"Sysctls": {"kernel.panic": "1"}})),
            "kernel.panic",
        ),
        (
            host(json!({"Devices": [{"PathOnHost": "/dev/null", "CgroupPermissions": "r"}]})),
            "cannot limit /dev/null",
        ),
        (
            json!({"Image": IMAGE, "Hostname": "a", "HostConfig": {"UTSMode": "host"}}),
            "UTS",
        ),
        (json!({"Image": IMAGE, "MacAddress": "bad"}), "MAC address"),
    ] {
        let (status, answer) = create(&api, "refused", &body);
        assert_eq!(status, 400, "{body}: {answer}");
        let message = answer["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        // The message names no option of a command that the caller never typed.
        assert!(!message.contains("--help"), "{message}");
        assert_eq!(api.open("/containers/refused/json").status, 404, "{body}");
    }
}

#[test]
fn the_docker_client_creates_with_the_newer_options() {
    let engine = Engine::new();
    let api = Api::new(&engine);
    let Some(mut docker) = api.docker(&[
        "create",
        "--name=web",
        "--hostname=box",
        "--domainname=example.org",
        "--annotation=a=b",
        "--ipc=shareable",
        "--pid=host",
        "--cgroupns=private",
        "--sysctl=net.core.somaxconn=99",
        "--oom-score-adj=1000",
        "--device=/dev/null:/dev/more",
        "--log-driver=local",
        "--log-opt=max-size=1m",
        "--health-cmd=probe",
        "--health-start-interval=3s",
        "--volume=/data",
        "--attach=stdout",
        IMAGE,
    ]) else {
        eprintln!("skipped: no docker CLI");
        return;
    };
    let output = docker.output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let shown = api.get("/containers/web/json");
    let (config, host) = (&shown["Config"], &shown["HostConfig"]);
    assert_eq!(config["Hostname"], "box");
    assert_eq!(config["AttachStderr"], false);
    assert_eq!(config["Volumes"], json!({"/data": {}}));
    assert_eq!(config["Healthcheck"]["StartInterval"], 3_000_000_000_i64);
    assert_eq!(host["Annotations"], json!({"a": "b"}));
    assert_eq!(host["PidMode"], "host");
    assert_eq!(host["Sysctls"], json!({"net.core.somaxconn": "99"}));
    assert_eq!(host["Devices"][0]["PathInContainer"], "/dev/more");
    assert_eq!(
        host["LogConfig"],
        json!({"Type": "local", "Config": {"max-size": "1m"}})
    );
}

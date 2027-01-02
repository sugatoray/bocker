//! What `compose config` prints. The expected values are those of Docker
//! 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use serde_json::{Value, json};
use stand_in::Engine;

const PROJECT: &str = r#"name: app
services:
  web:
    image: nginx:${TAG:-1}
    build: ./img
    command: echo "a b" $$HOME
    environment: {B: 1, A: true, N: , P: 'x$$y'}
    env_file: [s.env, {path: none.env, required: false}]
    ports: ["8080:80", "127.0.0.1:53:53/udp", 90, "3000-3001:4000-4001",
            "8000-8001:80", "[::1]:5:5", {target: 5, published: 6, host_ip: 1.2.3.4}]
    expose: [99]
    volumes: ["./sub:/s:ro", "data:/d/:nocopy", "/anon", "~/y:/y:z",
              {type: tmpfs, target: /t, tmpfs: {size: 1m}},
              {type: bind, source: ./sub, target: /b, bind: {create_host_path: true}}]
    secrets: [key, {source: key, target: other, mode: 0440}]
    configs: [conf]
    depends_on: [db]
    healthcheck: {test: curl x, interval: 90s, retries: 3}
    labels: [a=1, b]
    mem_limit: 512m
    cpus: "0.5"
    stop_grace_period: 1h
    networks: [front]
    dns: 1.1.1.1
    extra_hosts: ["h:1.2.3.4"]
    devices: ["/dev/null:/dev/x:rw", /dev/zero]
    privileged: false
    init: false
    x-more: {q: 1}
  db:
    image: pg
    networks: {front: {aliases: [d]}, default: }
    profiles: []
    deploy: {restart_policy: {condition: on-failure, delay: 90s, max_attempts: 3}}
  alone: {build: {context: img, args: [X=1, Y], dockerfile: D}, command: []}
  off: {image: off, profiles: [p, o]}
volumes: {data: , unused: {}}
networks: {front: {internal: true, attachable: false, labels: [a=1]}, unused: }
secrets: {key: {file: ./key}}
configs: {conf: {content: "hi $$x"}}
"#;

struct Project {
    engine: Engine,
}

impl Project {
    fn new(text: &str) -> Self {
        let engine = Engine::new();
        fs::write(engine.path("compose.yaml"), text).unwrap();
        fs::write(engine.path("s.env"), "S=secret\n").unwrap();
        fs::write(engine.path("key"), "k").unwrap();
        Self { engine }
    }

    fn path(&self, name: &str) -> String {
        let root = self.engine.path("").canonicalize().unwrap();
        root.join(name).display().to_string()
    }

    fn print(&self, options: &[&str]) -> String {
        self.engine.ok(&[&["compose", "config"], options].concat())
    }

    fn config(&self, options: &[&str]) -> Value {
        serde_yaml_ng::from_str(&self.print(options)).unwrap()
    }
}

#[test]
fn every_setting_has_its_long_form() {
    let project = Project::new(PROJECT);
    let config = project.config(&[]);
    let home = std::env::var("HOME").unwrap();
    let port = |published: &str, target: u16| json!({"mode": "ingress", "target": target, "published": published, "protocol": "tcp"});
    assert_eq!(
        config["services"]["web"],
        json!({
            "image": "nginx:1",
            "build": {"context": project.path("img"), "dockerfile": "Dockerfile"},
            "command": ["echo", "a b", "$$HOME"],
            "environment": {"A": "true", "B": "1", "N": null, "P": "x$$y", "S": "secret"},
            "ports": [
                port("8080", 80),
                {"mode": "ingress", "host_ip": "127.0.0.1", "target": 53, "published": "53", "protocol": "udp"},
                {"mode": "ingress", "target": 90, "protocol": "tcp"},
                port("3000", 4000),
                port("3001", 4001),
                port("8000-8001", 80),
                {"mode": "ingress", "host_ip": "::1", "target": 5, "published": "5", "protocol": "tcp"},
                {"mode": "ingress", "host_ip": "1.2.3.4", "target": 5, "published": "6", "protocol": "tcp"},
            ],
            "expose": ["99"],
            "volumes": [
                {"type": "bind", "source": project.path("sub"), "target": "/s", "read_only": true, "bind": {}},
                {"type": "volume", "source": "data", "target": "/d", "volume": {"nocopy": true}},
                {"type": "volume", "target": "/anon", "volume": {}},
                {"type": "bind", "source": format!("{home}/y"), "target": "/y", "bind": {"selinux": "z"}},
                {"type": "tmpfs", "target": "/t", "tmpfs": {"size": "1048576"}},
                {"type": "bind", "source": project.path("sub"), "target": "/b", "bind": {}},
            ],
            "secrets": [
                {"source": "key", "target": "/run/secrets/key"},
                {"source": "key", "target": "other", "mode": "0440"},
            ],
            "configs": [{"source": "conf"}],
            "depends_on": {"db": {"condition": "service_started", "required": true}},
            "healthcheck": {"test": ["CMD-SHELL", "curl x"], "interval": "1m30s", "retries": 3},
            "labels": {"a": "1", "b": ""},
            "mem_limit": "536870912",
            "cpus": 0.5,
            "stop_grace_period": "1h0m0s",
            "networks": {"front": null},
            "dns": ["1.1.1.1"],
            "extra_hosts": ["h=1.2.3.4"],
            "devices": [
                {"source": "/dev/null", "target": "/dev/x", "permissions": "rw"},
                {"source": "/dev/zero", "target": "/dev/zero", "permissions": "rwm"},
            ],
            "init": false,
        })
    );
    assert_eq!(
        config["services"]["db"],
        json!({
            "image": "pg",
            "networks": {"default": null, "front": {"aliases": ["d"]}},
            "restart": "on-failure:3",
            "deploy": {"restart_policy": {"condition": "on-failure", "delay": "1m30s", "max_attempts": 3}},
        })
    );
    assert_eq!(
        config["services"]["alone"],
        json!({
            "build": {"context": project.path("img"), "dockerfile": "D", "args": {"X": "1"}},
            "command": [],
            "networks": {"default": null},
        })
    );
    // Only what these services use.
    assert!(config["services"].get("off").is_none());
    assert_eq!(
        config["networks"],
        json!({
            "default": {"name": "app_default"},
            "front": {"name": "app_front", "internal": true, "labels": {"a": "1"}},
        })
    );
    assert_eq!(config["volumes"], json!({"data": {"name": "app_data"}}));
    assert_eq!(
        config["secrets"],
        json!({"key": {"name": "app_key", "file": project.path("key")}})
    );
    assert_eq!(
        config["configs"],
        json!({"conf": {"name": "app_conf", "content": "hi $$x"}})
    );
}

#[test]
fn the_output_is_a_compose_file_with_the_same_settings() {
    let project = Project::new(PROJECT);
    let printed = project.print(&[]);
    fs::write(project.engine.path("compose.yaml"), &printed).unwrap();
    assert_eq!(project.print(&[]), printed);
    let json: Value = serde_json::from_str(&project.print(&["--format", "json"])).unwrap();
    assert_eq!(json["services"]["web"]["entrypoint"], Value::Null);
    assert_eq!(json["services"]["web"]["command"][2], "$$HOME");
    assert_eq!(json["services"]["web"]["cpus"], 0.5);
}

#[test]
fn services_choose_what_is_printed() {
    let project = Project::new(PROJECT);
    let config = project.config(&["web"]);
    let services = config["services"].as_object().unwrap();
    assert_eq!(services.keys().collect::<Vec<_>>(), ["db", "web"]);
    let config = project.config(&["alone"]);
    assert_eq!(
        config["networks"],
        json!({"default": {"name": "app_default"}})
    );
    assert!(config.get("volumes").is_none());
    // One whose profile is off can be named.
    assert!(project.config(&["off"])["services"].get("off").is_some());
    let error = project.engine.error(&["compose", "config", "nope"]).1;
    assert!(error.contains("no such service: nope"), "{error}");
}

#[test]
fn lists_have_one_name_in_a_line() {
    let project = Project::new(PROJECT);
    for (options, expected) in [
        (&["--services"][..], "alone\ndb\nweb\n"),
        (&["--services", "alone"], "alone\ndb\nweb\n"),
        (&["--no-interpolate", "--services"], "alone\ndb\noff\nweb\n"),
        (&["--images"], "app-alone\npg\nnginx:1\n"),
        (&["--images", "web"], "pg\nnginx:1\n"),
        (&["--networks"], "default\nfront\n"),
        (&["--volumes"], "data\n"),
        (&["--profiles"], "o\np\n"),
        (&["--models"], ""),
        (&["--quiet"], ""),
    ] {
        assert_eq!(project.print(options), expected, "{options:?}");
    }
    let environment = project.print(&["--environment"]);
    assert!(environment.contains("\nCOMPOSE_PROJECT_NAME=app\n"));
}

#[test]
fn variables_are_listed_with_their_defaults() {
    let project = Project::new(
        "services: {a: {image: '${A:?err}${B-d}${C:+alt}$D${E:-${F:-g}}${A:-other}$$G'}}",
    );
    let text = "\
NAME                REQUIRED            DEFAULT VALUE       ALTERNATE VALUE
A                   true                other
B                   false               d
C                   false                                   alt
D                   false
E                   false               ${F:-g}
F                   false               g
";
    let printed = project.print(&["--variables"]);
    let printed: Vec<&str> = printed.lines().map(str::trim_end).collect();
    assert_eq!(printed, text.lines().collect::<Vec<_>>());
    let json: Value =
        serde_json::from_str(&project.print(&["--variables", "--format", "json"])).unwrap();
    assert_eq!(
        json["C"],
        json!({"Name": "C", "DefaultValue": "", "PresenceValue": "alt", "Required": false})
    );
}

#[test]
fn parts_of_the_work_can_be_left_out() {
    let project = Project::new(PROJECT);
    let web = |option: &str| project.config(&[option])["services"]["web"].clone();

    let raw = web("--no-interpolate");
    assert_eq!(raw["image"], "nginx:${TAG:-1}");
    assert_eq!(raw["command"], "echo \"a b\" $$HOME");
    assert_eq!(raw["build"]["context"], project.path("img"));
    assert_eq!(
        raw["env_file"],
        json!([
            {"path": project.path("s.env")},
            {"path": project.path("none.env"), "required": false},
        ])
    );

    let config = project.config(&["--no-normalize"]);
    assert_eq!(
        config["services"]["web"]["build"],
        json!({"context": project.path("img")})
    );
    assert!(config["services"]["alone"].get("networks").is_none());
    assert_eq!(
        config["services"]["alone"]["build"]["args"],
        json!({"X": "1", "Y": null})
    );
    assert_eq!(config["volumes"], json!({"data": {}}));

    let same = web("--no-path-resolution");
    assert_eq!(same["build"]["context"], "./img");
    assert_eq!(same["volumes"][0]["source"], "./sub");
    assert_eq!(same["volumes"][3]["source"], "~/y");

    let files = web("--no-env-resolution");
    assert_eq!(files["env_file"][0]["path"], project.path("s.env"));
    assert!(files["environment"].get("S").is_none());

    let project = Project::new("services: {a: {image: x, networks: [nope], depends_on: [nope]}}");
    let error = project.engine.error(&["compose", "config"]).1;
    assert!(error.contains("undefined network"), "{error}");
    let config = project.config(&["--no-consistency"]);
    assert_eq!(config["services"]["a"]["networks"], json!({"nope": null}));
}

#[test]
fn the_output_can_go_to_a_file() {
    let project = Project::new(PROJECT);
    let printed = project.print(&[]);
    assert_eq!(project.print(&["-o", "out.yaml"]), "");
    assert_eq!(
        fs::read_to_string(project.engine.path("out.yaml")).unwrap(),
        printed
    );
}

#[test]
fn the_project_can_have_another_folder() {
    let project = Project::new("services: {a: {image: '$FOLDER', build: ./b}}");
    fs::create_dir_all(project.engine.path("other/in")).unwrap();
    fs::write(project.engine.path("other/.env"), "FOLDER=other\n").unwrap();
    let config = |options: &[&str]| -> Value {
        let args = [&["compose"], options, &["config"]].concat();
        serde_yaml_ng::from_str(&project.engine.ok(&args)).unwrap()
    };
    let other = config(&["-f", "compose.yaml", "--project-directory", "other"]);
    assert_eq!(other["name"], "other");
    assert_eq!(other["services"]["a"]["image"], "other");
    assert_eq!(
        other["services"]["a"]["build"]["context"],
        project.path("other/b")
    );
    // Without -f, the file is looked for there.
    fs::write(
        project.engine.path("other/compose.yaml"),
        "services: {found: {image: x}}",
    )
    .unwrap();
    let found = config(&["--project-directory", "other/in"]);
    assert_eq!(found["name"], "in");
    assert_eq!(found["services"]["found"]["image"], "x");
}

#[test]
fn images_with_a_digest_need_no_registry() {
    let pinned = format!("other@sha256:{}", "1".repeat(64));
    let project = Project::new(&format!(
        "services: {{a: {{image: 127.0.0.1:1/a}}, b: {{image: '{pinned}'}}, c: {{build: .}}}}"
    ));
    let config = project.config(&["--resolve-image-digests", "b", "c"]);
    assert_eq!(config["services"]["b"]["image"], pinned);
    assert!(config["services"]["c"].get("build").is_some());
    assert_eq!(
        project.config(&["--lock-image-digests", "b", "c"]),
        json!({"services": {"b": {"image": pinned}}})
    );
    let error = project
        .engine
        .error(&["compose", "config", "--lock-image-digests"])
        .1;
    assert!(
        error.contains("failed to resolve the digest of 127.0.0.1:1/a"),
        "{error}"
    );
}

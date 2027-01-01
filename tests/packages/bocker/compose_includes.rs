//! `extends` and `include` in Compose files. The expected values are those of
//! Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use serde_json::{Value, json};
use stand_in::Engine;

/// Files in a folder, of which `compose.yaml` is the project.
struct Project {
    engine: Engine,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let project = Self {
            engine: Engine::new(),
        };
        project.write(files);
        project
    }

    fn write(&self, files: &[(&str, &str)]) {
        for (file, text) in files {
            let path = self.engine.path(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    fn path(&self, name: &str) -> String {
        let root = self.engine.path("").canonicalize().unwrap();
        root.join(name).display().to_string()
    }

    fn config_of(&self, options: &[&str]) -> Value {
        let text = self
            .engine
            .ok(&[&["compose"], options, &["config"]].concat());
        serde_yaml_ng::from_str(&text).unwrap()
    }

    /// The settings of a service, without the network that it has anyway.
    fn service(&self, options: &[&str], name: &str) -> Value {
        let mut service = self.config_of(options)["services"][name].clone();
        if service["networks"] == json!({"default": null}) {
            service.as_object_mut().unwrap().remove("networks");
        }
        service
    }

    fn refused(&self, text: &str) -> String {
        self.write(&[("compose.yaml", text)]);
        self.engine.error(&["compose", "config"]).1
    }
}

#[test]
fn a_service_extends_one_of_its_file() {
    let project = Project::new(&[
        (
            "compose.yaml",
            "services:
  a: {extends: b, environment: {X: 1}, cap_add: [KILL], ports: ['5:5'], command: }
  b: {extends: {service: '${S:-c}'}, image: b, environment: [X=2, Y=3], ports: ['1:1']}
  c: {image: c, user: '5', cap_add: [CHOWN], command: x, profiles: [p]}
  reset: {extends: b, environment: !reset null, ports: !override ['6:6'], profiles: !reset null}
",
        ),
        ("more.yaml", "services: {a: {user: '9'}, b: {image: other}}"),
    ]);
    let service = |name| project.service(&["--profile", "p"], name);
    assert_eq!(
        service("a"),
        json!({"image": "b", "environment": {"X": "1", "Y": "3"}, "user": "5",
            "cap_add": ["CHOWN", "KILL"], "ports": [{"mode": "ingress", "target": 1, "published": "1", "protocol": "tcp"}, {"mode": "ingress", "target": 5, "published": "5", "protocol": "tcp"}], "profiles": ["p"]})
    );
    assert_eq!(service("b")["command"], json!(["x"]));
    assert_eq!(
        service("reset"),
        json!({"image": "b", "user": "5", "cap_add": ["CHOWN"], "command": ["x"], "ports": [{"mode": "ingress", "target": 6, "published": "6", "protocol": "tcp"}]})
    );
    // A later file changes the result, and not what was extended.
    let files = ["-f", "compose.yaml", "-f", "more.yaml", "--profile", "p"];
    let service = project.service(&files, "a");
    assert_eq!(service["image"], "b");
    assert_eq!(service["user"], "9");
}

#[test]
fn a_service_extends_one_of_another_file() {
    let project = Project::new(&[
        (
            "compose.yaml",
            "services:
  web:
    extends: {file: sub/base.yaml, service: base}
    environment: [B=3]
    volumes: ['./mine:/r']
volumes: {named: }
",
        ),
        (
            "sub/base.yaml",
            "x-common: &common {FROM_ANCHOR: 1}
services:
  base:
    extends: {file: deep/root.yaml, service: root}
    image: \"${IMAGE:-base}\"
    build: {ssh: ['a=./s', default]}
    environment: {<<: *common, A: 1, B: 2}
    env_file: [base.env, {path: none.env, required: false}]
    label_file: l.env
    volumes: ['./rel:/r', 'named:/n', '~/h:/h', '..:/up', '/abs:/abs',
              {type: bind, source: ../long, target: /u}, {type: volume, source: named, target: /v}]
  unused: {image: unused}
",
        ),
        ("sub/base.env", "E=file\n"),
        ("sub/l.env", "L=1\n"),
        (
            "sub/deep/root.yaml",
            "services: {root: {build: ./ctx, env_file: root.env, hostname: rooty}}",
        ),
        ("sub/deep/root.env", "ROOT=1\nE=root\n"),
    ]);
    let config = project.config_of(&[]);
    assert_eq!(config["services"].as_object().unwrap().len(), 1);
    let home = format!("{}/h", std::env::var("HOME").unwrap());
    assert_eq!(
        project.service(&[], "web"),
        json!({
            "image": "base",
            "hostname": "rooty",
            "build": {"context": project.path("sub/deep/ctx"), "dockerfile": "Dockerfile",
                "ssh": [format!("a={}", project.path("sub/s")), "default"]},
            "environment": {"A": "1", "B": "3", "FROM_ANCHOR": "1", "E": "file", "ROOT": "1"},
            "label_file": [project.path("sub/l.env")],
            "labels": {"L": "1"},
            "volumes": [
                {"type": "bind", "source": project.path("mine"), "target": "/r", "bind": {}},
                {"type": "volume", "source": "named", "target": "/n", "volume": {}},
                {"type": "bind", "source": home, "target": "/h", "bind": {}},
                {"type": "bind", "source": project.path("").trim_end_matches('/'), "target": "/up", "bind": {}},
                {"type": "bind", "source": "/abs", "target": "/abs", "bind": {}},
                {"type": "bind", "source": project.path("long"), "target": "/u"},
                {"type": "volume", "source": "named", "target": "/v"},
            ],
        })
    );
}

#[test]
fn included_files_are_part_of_the_project() {
    let project = Project::new(&[
        (
            "compose.yaml",
            "name: top
include:
  - \"${FOLDER:-inc}/a.yaml\"
  - path: [inc/b.yaml, inc/b2.yaml]
services:
  main: {image: \"m$TAG\", network_mode: none, depends_on: [ia]}
  ib: {user: '7'}
  net: {image: n, networks: [shared]}
  from-included: {extends: ib}
  with-values: {extends: ia, environment: [NOWHERE_SET, X=1]}
networks: {shared: {internal: true}}
",
        ),
        (
            "inc/a.yaml",
            "name: other
include: [nested.yaml]
services:
  ia:
    image: \"${TAG}\"
    environment: [TAG, NOWHERE_SET]
    env_file: [x.env]
    build: {args: [TAG]}
    volumes: ['./v:/v', 'data:/data']
    secrets: [s]
volumes: {data: }
networks: {shared: {attachable: true}}
secrets: {s: {file: ./sec}}
x-a: 1
",
        ),
        (
            "inc/nested.yaml",
            "services: {deep: {image: \"deep-$TAG\", profiles: [p]}}",
        ),
        ("inc/.env", "TAG=from-inc\n"),
        ("inc/x.env", "X=${TAG}\n"),
        ("inc/b.yaml", "services: {ib: {image: b, hostname: b}}"),
        ("inc/b2.yaml", "services: {ib: {image: b2}}"),
    ]);
    let config = project.config_of(&["--profile", "p"]);
    assert_eq!(config["name"], "top");
    assert_eq!(config["services"]["main"]["image"], "m");
    assert_eq!(config["services"]["deep"]["image"], "deep-from-inc");
    assert_eq!(
        config["secrets"],
        json!({"s": {"name": "top_s", "file": project.path("inc/sec")}})
    );
    assert_eq!(
        config["networks"]["shared"],
        json!({"name": "top_shared", "internal": true, "attachable": true})
    );
    assert_eq!(
        project.service(&[], "ia"),
        json!({
            "image": "from-inc",
            "environment": {"TAG": "from-inc", "NOWHERE_SET": null, "X": "from-inc"},
            "build": {"context": project.path("inc"), "dockerfile": "Dockerfile"},
            "volumes": [
                {"type": "bind", "source": project.path("inc/v"), "target": "/v", "bind": {}},
                {"type": "volume", "source": "data", "target": "/data", "volume": {}},
            ],
            "secrets": [{"source": "s", "target": "/run/secrets/s"}],
        })
    );
    let expected = json!({"image": "b2", "hostname": "b", "user": "7"});
    assert_eq!(project.service(&[], "ib"), expected);
    assert_eq!(project.service(&[], "from-included"), expected);
    assert_eq!(
        project.service(&[], "with-values")["environment"],
        json!({"TAG": "from-inc", "NOWHERE_SET": null, "X": "1"})
    );

    // The variables of the project win over those of an included file.
    project.write(&[(".env", "TAG=main\n")]);
    assert_eq!(project.service(&[], "ia")["image"], "main");
    assert_eq!(project.service(&[], "main")["image"], "mmain");
}

#[test]
fn an_include_can_have_its_own_folder_and_variables() {
    let project = Project::new(&[
        (
            "compose.yaml",
            "include: [{path: inc/a.yaml, env_file: [one.env, two.env], project_directory: other}]",
        ),
        (
            "inc/a.yaml",
            "services: {a: {image: \"$ONE-$TWO-$THREE\", network_mode: none, volumes: [./v:/v]}}",
        ),
        ("one.env", "ONE=1\nTWO=1\n"),
        ("two.env", "TWO=2\n"),
        ("other/.env", "THREE=3\n"),
    ]);
    let service = project.service(&[], "a");
    assert_eq!(service["image"], "1-2-");
    assert_eq!(
        service["volumes"],
        json!([{"type": "bind", "source": project.path("other/v"), "target": "/v", "bind": {}}])
    );
}

#[test]
fn a_project_of_included_files_starts() {
    let project = Project::new(&[
        (
            "compose.yaml",
            "name: app\ninclude: [inc/a.yaml]\nservices: {web: {image: fixture, network_mode: none, depends_on: [db]}}",
        ),
        (
            "inc/a.yaml",
            "services: {db: {image: fixture, network_mode: none, secrets: [key], volumes: [./data:/data]}}
secrets: {key: {environment: ONLY_INCLUDED}}",
        ),
        ("inc/.env", "ONLY_INCLUDED=hidden\n"),
    ]);
    project.engine.ok(&["compose", "up", "-d"]);
    let root = project.engine.path("store/containers/app-db-1/rootfs");
    let secret = fs::read_to_string(root.join("run/secrets/key")).unwrap();
    assert_eq!(secret, "hidden");
    assert!(project.engine.path("inc/data").is_dir());
    assert!(!project.engine.path("data").exists());
    let listed = project.engine.ok(&["compose", "ps"]);
    assert!(listed.contains("app-web-1") && listed.contains("app-db-1"));
    project.engine.ok(&["compose", "down"]);
}

#[test]
fn a_later_file_changes_what_an_earlier_one_includes() {
    let project = Project::new(&[
        ("app/compose.yaml", "include: [../inc/a.yaml]"),
        ("app/compose.override.yaml", "services: {a: {user: '7'}}"),
        ("inc/a.yaml", "services: {a: {image: a, hostname: h}}"),
        (
            "app/more.yaml",
            "include: [../inc/b.yaml]\nservices: {a: !override {image: z}}",
        ),
        ("inc/b.yaml", "services: {b: {image: b}}"),
    ]);
    let found = project
        .engine
        .command(&["compose", "config"])
        .current_dir(project.engine.path("app"))
        .output()
        .unwrap();
    let config: Value = serde_yaml_ng::from_slice(&found.stdout).unwrap();
    assert_eq!(config["services"]["a"]["user"], "7");
    assert_eq!(config["services"]["a"]["hostname"], "h");
    let files = ["-f", "app/compose.yaml", "-f", "app/more.yaml"];
    assert_eq!(project.service(&files, "a"), json!({"image": "z"}));
    assert_eq!(project.service(&files, "b"), json!({"image": "b"}));
}

#[test]
fn what_cannot_be_read_says_where() {
    let project = Project::new(&[
        ("inc/cycle.yaml", "include: [../compose.yaml]"),
        ("inc/wrong.yaml", "services: {a: {image: a, no: 1}}"),
        ("inc/text.yaml", "services: {a: {image: \"${A:?need it}\"}}"),
        (
            "base.yaml",
            "services: {b: {extends: {file: compose.yaml, service: a}}}",
        ),
    ]);
    for (text, expected) in [
        ("services: {a: {extends: a, image: x}}", "a extends a"),
        (
            "services: {a: {extends: b}, b: {extends: a}}",
            "extends itself",
        ),
        (
            "services: {a: {extends: {file: base.yaml, service: b}}}",
            "extends itself",
        ),
        ("services: {a: {extends: z}}", r#"service a in "#),
        (
            "services: {a: {extends: z}}",
            r#"extends "z", which is not a service in"#,
        ),
        (
            "services: {a: {extends: {file: inc/wrong.yaml, service: z}}}",
            "inc/wrong.yaml",
        ),
        (
            "services: {a: {extends: {file: none.yaml, service: z}}}",
            "none.yaml",
        ),
        (
            "services: {a: {extends: {file: base.yaml}}}",
            "missing field `service`",
        ),
        ("include: inc/a.yaml", "include must be a list"),
        ("include: [inc/cycle.yaml]", "include cycle"),
        ("include: [inc/none.yaml]", "inc/none.yaml"),
        (
            "include: [inc/wrong.yaml]",
            "inc/wrong.yaml: services.a: unknown field `no`",
        ),
        ("include: [inc/text.yaml]", "need it"),
        ("include: [{env_file: a}]", "missing field `path`"),
        (
            "include: [{path: base.yaml, env_file: none.env}]",
            "none.env",
        ),
        ("include: [{path: base.yaml, no: 1}]", "unknown field `no`"),
        (
            r#"include: ["https://github.com/a/b.git"]"#,
            "is not a file",
        ),
    ] {
        let error = project.refused(text);
        assert!(error.contains(expected), "{text}: {error}");
    }
}

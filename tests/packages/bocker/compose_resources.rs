//! The volumes, networks, secrets and configs of a Compose project. The
//! expected values are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use stand_in::Engine;

/// A project with the one service `web`.
struct Project {
    engine: Engine,
}

impl Project {
    fn new(service: &str, resources: &str) -> Self {
        let project = Self {
            engine: Engine::new(),
        };
        project.write("compose.yaml", service, resources);
        project
    }

    fn write(&self, file: &str, service: &str, resources: &str) {
        let text = format!(
            "name: app\nservices:\n  web: {{image: fixture, {service}}}\n{}",
            resources.replace("\n            ", "\n")
        );
        fs::write(self.engine.path(file), text).unwrap();
    }

    fn up(&self) -> String {
        let result = self.engine.run(&["compose", "up", "-d"]);
        let errors = String::from_utf8(result.stderr).unwrap();
        assert!(result.status.success(), "{errors}");
        errors
    }

    fn json(&self, args: &[&str]) -> Value {
        let document: Value = serde_json::from_str(&self.engine.ok(args)).unwrap();
        document[0].clone()
    }

    /// The type, source and target of each mount, and whether it can be
    /// written to.
    fn mounts(&self) -> Vec<Value> {
        let found = self.json(&["inspect", "app-web-1"]);
        let mut mounts: Vec<Value> = found["Mounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|mount| {
                let source = mount.get("Name").unwrap_or(&mount["Source"]);
                json!([mount["Type"], source, mount["Destination"], mount["RW"]])
            })
            .collect();
        mounts.sort_by_key(|mount| mount[2].to_string());
        mounts
    }

    /// A file of the service's container.
    fn file(&self, path: &str) -> PathBuf {
        self.engine
            .path("store/containers/app-web-1/rootfs")
            .join(path)
    }

    fn config(&self, options: &[&str]) -> Value {
        let text = self
            .engine
            .ok(&[&["compose"], options, &["config"]].concat());
        serde_yaml_ng::from_str(&text).unwrap()
    }

    fn refused(&self, service: &str, resources: &str) -> String {
        self.write("compose.yaml", service, resources);
        self.engine.error(&["compose", "config"]).1
    }

    fn up_fails(&self, service: &str, resources: &str) -> String {
        self.write("compose.yaml", service, resources);
        self.engine.error(&["compose", "up", "-d"]).1
    }

    fn volumes(&self) -> Vec<String> {
        let names = self.engine.ok(&["volume", "ls", "-q"]);
        names.lines().map(str::to_owned).collect()
    }
}

fn permissions(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn volumes_have_a_long_form() {
    let project = Project::new(
        r#"network_mode: none, volumes: [
             {type: volume, source: data, target: /data, read_only: true, volume: {nocopy: true}},
             {type: volume, target: /unnamed},
             {type: bind, source: ./made, target: /made, bind: {selinux: z}, x-a: 1},
             {type: bind, source: ./made, target: /flat, read_only: true,
              bind: {recursive: disabled, propagation: rprivate}, consistency: cached},
             {type: tmpfs, target: /tmpfs, tmpfs: {size: 1m, mode: 0700, x-a: 1}},
             {type: tmpfs, target: /decimal, tmpfs: {mode: 448, size: 4096}},
             "data:/short:ro", "~/own:/home-folder", /alone]"#,
        "volumes: {data: , unused: }",
    );
    project.engine.ok(&["network", "ls"]);
    let result = project
        .engine
        .command(&["compose", "up", "-d"])
        .env("HOME", "/the/home/of/the/vm")
        .env("BOCKER_CLIENT_HOME", project.engine.path("home"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = |name: &str| {
        let path = project.engine.path(name).canonicalize().unwrap();
        path.display().to_string()
    };
    let mounts = project.mounts();
    let unnamed = |target: &str| {
        let found = mounts.iter().find(|mount| mount[2] == target).unwrap();
        found[1].clone()
    };
    assert_eq!(
        mounts,
        [
            json!(["volume", unnamed("/alone"), "/alone", true]),
            json!(["volume", "app_data", "/data", false]),
            json!(["tmpfs", "", "/decimal", true]),
            json!(["bind", path("made"), "/flat", false]),
            json!(["bind", path("home/own"), "/home-folder", true]),
            json!(["bind", path("made"), "/made", true]),
            json!(["volume", "app_data", "/short", false]),
            json!(["tmpfs", "", "/tmpfs", true]),
            json!(["volume", unnamed("/unnamed"), "/unnamed", true]),
        ]
    );
    let bundle = project
        .engine
        .path("store/containers/app-web-1/config.json");
    let spec: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    let options = |target: &str| {
        let mounts = spec["mounts"].as_array().unwrap();
        let mount = mounts.iter().find(|mount| mount["destination"] == target);
        mount.unwrap()["options"].as_array().unwrap().clone()
    };
    assert!(options("/tmpfs").contains(&json!("size=1048576")));
    assert!(options("/tmpfs").contains(&json!("mode=700")));
    assert!(options("/decimal").contains(&json!("mode=700")));
    assert!(options("/flat").contains(&json!("bind")));
    assert!(!project.volumes().contains(&"app_unused".to_owned()));
}

#[test]
fn a_missing_folder_is_not_always_made() {
    let project = Project::new("network_mode: none", "");
    let error = project.up_fails(
        r#"network_mode: none, volumes: [
             {type: bind, source: ./no, target: /a, bind: {create_host_path: "${NO:-false}"}}]"#,
        "",
    );
    assert!(error.contains("bind source path does not exist"), "{error}");
    assert!(!project.engine.path("no").exists());
}

#[test]
fn volumes_and_networks_have_names_and_labels() {
    let project = Project::new(
        r#"volumes: ["named:/a", "plain:/b"], networks: [front, back]"#,
        "volumes:
              named: {name: 'chosen-${A:-name}', labels: {kind: test, number: 1}}
              plain: {labels: [a=b, c]}
            networks:
              front:
                name: front-net
                enable_ipv4: true
                enable_ipv6: false
                labels: [a=b, c]
                ipam:
                  driver: default
                  options: {o: p}
                  config:
                    - {subnet: 10.123.0.0/24, ip_range: 10.123.0.128/25, gateway: 10.123.0.9,
                       aux_addresses: {printer: 10.123.0.130}}
              back: {internal: true}
            ",
    );
    // The stand-in runtime can't start a container with a network.
    project.engine.run(&["compose", "up", "-d"]);
    let volume = project.json(&["volume", "inspect", "chosen-name"]);
    assert_eq!(
        volume["Labels"],
        json!({"kind": "test", "number": "1",
            "com.docker.compose.project": "app", "com.docker.compose.volume": "named"})
    );
    let volume = project.json(&["volume", "inspect", "app_plain"]);
    assert_eq!(volume["Labels"]["a"], "b");
    assert_eq!(volume["Labels"]["c"], "");
    let network = project.json(&["network", "inspect", "front-net"]);
    assert_eq!(
        network["Labels"],
        json!({"a": "b", "c": "",
            "com.docker.compose.project": "app", "com.docker.compose.network": "front"})
    );
    assert_eq!(network["IPAM"]["Options"], json!({"o": "p"}));
    let config = &network["IPAM"]["Config"][0];
    assert_eq!(config["Subnet"], "10.123.0.0/24");
    assert_eq!(config["IPRange"], "10.123.0.128/25");
    assert_eq!(config["Gateway"], "10.123.0.9");
    assert_eq!(
        config["AuxiliaryAddresses"],
        json!({"printer": "10.123.0.130"})
    );
    let network = project.json(&["network", "inspect", "app_back"]);
    assert_eq!(network["Internal"], true);

    project.engine.ok(&["compose", "down", "--volumes"]);
    assert_eq!(project.volumes(), [""; 0]);
    let networks = project.engine.ok(&["network", "ls"]);
    assert!(!networks.contains("front-net") && !networks.contains("app_"));
}

#[test]
fn what_is_external_must_exist_and_stays() {
    let external = "volumes: {data: {external: true, name: theirs}}";
    let service = r#"network_mode: none, volumes: ["data:/a"]"#;
    let project = Project::new(service, external);
    let error = project.engine.error(&["compose", "up", "-d"]).1;
    assert!(
        error.contains(r#"external volume "theirs" not found"#),
        "{error}"
    );
    assert!(project.volumes().is_empty());
    project.engine.ok(&["volume", "create", "theirs"]);
    assert_eq!(project.up(), "");
    assert_eq!(project.mounts(), [json!(["volume", "theirs", "/a", true])]);
    project.engine.ok(&["compose", "down", "--volumes"]);
    assert_eq!(project.volumes(), ["theirs"]);

    // The old form, and a name from the key.
    project.write(
        "compose.yaml",
        service,
        "volumes: {data: {external: {name: theirs}}}",
    );
    let config = project.config(&[]);
    assert_eq!(
        config["volumes"]["data"],
        json!({"name": "theirs", "external": true})
    );
    project.up();
    project.engine.ok(&["compose", "down", "--volumes"]);
    let error = project.up_fails(service, r#"volumes: {data: {external: "${YES:-true}"}}"#);
    assert!(
        error.contains(r#"external volume "data" not found"#),
        "{error}"
    );

    // Without `external`, it is used with a warning.
    project.write("compose.yaml", service, "volumes: {data: {name: theirs}}");
    let warning = project.up();
    assert!(
        warning.contains("volume theirs exists, but this project didn't create it"),
        "{warning}"
    );
    project.engine.ok(&["compose", "down", "--volumes"]);
    assert_eq!(project.volumes(), ["theirs"]);

    let error = project.up_fails("networks: [out]", "networks: {out: {external: true}}");
    assert!(
        error.contains(r#"external network "out" not found"#),
        "{error}"
    );
    project.engine.ok(&["network", "create", "out"]);
    let error = project.up_fails("networks: [out]", "networks: {out: {external: true}}");
    assert!(!error.contains("not found"), "{error}");
    project.engine.ok(&["compose", "down"]);
    project.engine.ok(&["network", "inspect", "out"]);
}

#[test]
fn secrets_and_configs_become_files() {
    let project = Project::new(
        r#"network_mode: none, read_only: true,
           secrets: [from-file, from-variable, {source: from-variable, target: other, mode: 0400},
                     {source: from-variable, target: /etc/deep/secret, mode: 288, x-a: 1}],
           configs: [inline, {source: inline, target: below/name}, {source: from-file, target: /f.conf}]"#,
        "secrets:
              from-file: {file: ./secret.txt, x-a: 1}
              from-variable: {environment: TOKEN}
            configs:
              inline: {content: \"user=${USER_NAME:-me}\\ncost=$$5\\n\"}
              from-file: {file: ./secret.txt}
            ",
    );
    fs::write(project.engine.path("secret.txt"), "hidden").unwrap();
    fs::write(project.engine.path(".env"), "TOKEN=from .env\n").unwrap();
    assert_eq!(project.up(), "");
    let source = project.engine.path("secret.txt").canonicalize().unwrap();
    assert_eq!(
        project.mounts(),
        [
            json!(["bind", source, "/f.conf", false]),
            json!(["bind", source, "/run/secrets/from-file", false]),
        ]
    );
    for (path, content, mode) in [
        ("run/secrets/from-variable", "from .env", 0o444),
        ("run/secrets/other", "from .env", 0o400),
        ("etc/deep/secret", "from .env", 0o440),
        ("inline", "user=me\ncost=$5\n", 0o444),
        ("below/name", "user=me\ncost=$5\n", 0o444),
    ] {
        let file = project.file(path);
        assert_eq!(fs::read_to_string(&file).unwrap(), content, "{path}");
        assert_eq!(permissions(&file), mode, "{path}");
    }
}

#[test]
fn a_file_can_go_into_a_volume() {
    let project = Project::new(
        r#"network_mode: none, volumes: ["data:/data", "./host:/host:ro"],
           configs: [{source: text, target: /data/conf/app.conf}]"#,
        "volumes: {data: }\nconfigs: {text: {content: inside}}",
    );
    project.up();
    let file = project
        .engine
        .path("store/volumes/app_data/_data/conf/app.conf");
    assert_eq!(fs::read_to_string(file).unwrap(), "inside");
    project.engine.ok(&["compose", "down"]);
    let error = project.up_fails(
        r#"network_mode: none, volumes: ["./host:/host:ro"],
           configs: [{source: text, target: /host/app.conf}]"#,
        "configs: {text: {content: inside}}",
    );
    assert!(error.contains("read-only mount"), "{error}");
    assert!(!project.engine.path("host/app.conf").exists());
    assert_eq!(project.engine.ok(&["ps", "-aq"]), "");
}

#[test]
fn a_secret_without_a_value_stops_the_start() {
    let project = Project::new("network_mode: none", "");
    let service = "network_mode: none, secrets: [key]";
    for (secret, expected) in [
        (
            "{environment: NOT_SET_ANYWHERE}",
            r#"the variable "NOT_SET_ANYWHERE" of secret key is not set"#,
        ),
        ("{file: ./none}", "the file of secret key does not exist"),
        ("{external: true}", "only Swarm keeps secrets"),
    ] {
        let error = project.up_fails(service, &format!("secrets: {{key: {secret}}}"));
        assert!(error.contains(expected), "{secret}: {error}");
        assert!(!project.engine.path("none").exists());
        assert_eq!(project.engine.ok(&["ps", "-aq"]), "");
    }
    // An owner that Bocker can't give.
    project.write(
        "compose.yaml",
        "network_mode: none, secrets: [{source: key, uid: '5', gid: 5}]",
        "secrets: {key: {environment: PATH}}",
    );
    assert!(project.up().contains("belongs to the container's root"));
}

#[test]
fn later_files_change_volumes_networks_and_secrets() {
    let project = Project::new(
        r#"volumes: ["data:/a:ro", "data:/b"], secrets: [s, {source: s, target: q, uid: "4"}],
           configs: [c]"#,
        "volumes: {data: {labels: [a=b], driver_opts: {type: none, o: bind}}}
            networks: {default: {labels: {a: b}, ipam: {config: [{subnet: 10.1.0.0/24}]}}}
            secrets: {s: {file: a, labels: [a=b]}, t: {file: b}}
            configs: {c: {file: a}}
            ",
    );
    project.write(
        "more.yaml",
        r#"volumes: [{type: volume, source: data, target: /a/, volume: {nocopy: true}}],
           secrets: [t, {source: s, target: q, mode: 0400}], configs: [{source: c, target: /c}]"#,
        "volumes: {data: {labels: {c: d}, driver_opts: {device: /}}}
            networks: {default: {labels: [c=d], ipam: {config: [{subnet: 10.1.0.0/24, gateway: 10.1.0.1}]}}}
            secrets: {s: {file: c, labels: {c: d}}}
            ",
    );
    let config = project.config(&["-f", "compose.yaml", "-f", "more.yaml"]);
    let service = &config["services"]["web"];
    assert_eq!(
        service["volumes"],
        json!([
            {"type": "volume", "source": "data", "target": "/a", "volume": {"nocopy": true}},
            {"type": "volume", "source": "data", "target": "/b", "volume": {}},
        ])
    );
    assert_eq!(
        service["secrets"],
        json!([
            {"source": "s", "target": "/run/secrets/s"},
            {"source": "s", "target": "q", "mode": "0400"},
            {"source": "t", "target": "/run/secrets/t"},
        ])
    );
    assert_eq!(service["configs"], json!([{"source": "c", "target": "/c"}]));
    let labels = json!({"a": "b", "c": "d"});
    assert_eq!(
        config["volumes"]["data"],
        json!({"name": "app_data", "labels": labels, "driver_opts": {"type": "none", "o": "bind", "device": "/"}})
    );
    assert_eq!(
        config["networks"]["default"],
        json!({"name": "app_default", "labels": labels,
            "ipam": {"config": [{"subnet": "10.1.0.0/24", "gateway": "10.1.0.1"}]}})
    );
    assert_eq!(
        config["secrets"]["s"],
        json!({"name": "app_s", "file": project.engine.path("c"), "labels": labels})
    );
}

#[test]
fn wrong_resources_are_refused_before_anything_starts() {
    let project = Project::new("network_mode: none", "");
    for (service, resources, expected) in [
        (
            "volumes: [{type: bind, target: /a}]",
            "",
            "the source of a bind is missing",
        ),
        (
            "volumes: [{type: volume, source: aa}]",
            "volumes: {aa: }",
            "missing field `target`",
        ),
        (
            "volumes: [{source: aa, target: /a}]",
            "volumes: {aa: }",
            "missing field `type`",
        ),
        (
            "volumes: [{type: volume, source: zz, target: /a}]",
            "",
            r#"undefined volume "zz""#,
        ),
        (
            "volumes: [{type: image, source: a, target: /a}]",
            "",
            r#"unsupported type "image""#,
        ),
        (
            "volumes: [{type: tmpfs, target: /a, tmpfs: {mode: x}}]",
            "",
            r#"invalid tmpfs mode "x""#,
        ),
        (
            "volumes: [{type: bind, source: ., target: /a, bind: {propagation: rslave}}]",
            "",
            r#"bind propagation "rslave" is not supported"#,
        ),
        (
            "volumes: [{type: volume, target: /a, volume: {subpath: b}}]",
            "",
            "volume.subpath is not supported",
        ),
        (
            "volumes: [{type: bind, source: ., target: /a, no: 1}]",
            "",
            "unknown field `no`",
        ),
        (
            "init: false",
            "volumes: {a: {external: true, labels: {b: c}}}",
            r#"an external volume can't have "labels""#,
        ),
        (
            "init: false",
            "volumes: {a: {external: true, driver: local}}",
            r#"an external volume can't have "driver""#,
        ),
        ("init: false", "volumes: {a: {name: x y}}", "x y"),
        (
            "init: false",
            "volumes: {a: {name: xx, external: {name: yy}}}",
            "name and external.name are different",
        ),
        (
            "init: false",
            "networks: {a: {name: x y}}",
            r#"invalid network name "x y""#,
        ),
        (
            "init: false",
            "networks: {a: {driver_opts: {b: c}}}",
            "network driver options are not supported",
        ),
        (
            "init: false",
            "networks: {a: {enable_ipv6: true}}",
            "IPv6 networks are not supported",
        ),
        (
            "init: false",
            "networks: {a: {ipam: {driver: dhcp}}}",
            r#"unsupported IPAM driver "dhcp""#,
        ),
        (
            "init: false",
            "networks: {a: {ipam: {config: [{subnet: 10.1.0.0/24}, {subnet: 10.2.0.0/24}]}}}",
            "only one subnet",
        ),
        (
            "init: false",
            "networks: {a: {ipam: {config: [{subnet: 10.1.0.0/24, gateway: 10.2.0.1}]}}}",
            "no matching subnet for gateway 10.2.0.1",
        ),
        (
            "secrets: [b]",
            "secrets: {a: {file: a}}",
            r#"undefined secret "b""#,
        ),
        (
            "configs: [b]",
            "secrets: {b: {file: a}}",
            r#"undefined config "b""#,
        ),
        (
            "init: false",
            "secrets: {a: {}}",
            "secret a: set one of file and environment",
        ),
        (
            "init: false",
            "secrets: {a: {file: a, environment: b}}",
            "exclude each other",
        ),
        (
            "init: false",
            "secrets: {a: {content: a}}",
            "a secret can't have \"content\"",
        ),
        (
            "init: false",
            "configs: {a: {content: a, file: b}}",
            "exclude each other",
        ),
        (
            "secrets: [{source: a, mode: '288'}]",
            "secrets: {a: {file: a}}",
            r#"invalid file mode "288""#,
        ),
    ] {
        let error = project.refused(service, resources);
        assert!(error.contains(expected), "{service} {resources}: {error}");
    }
}

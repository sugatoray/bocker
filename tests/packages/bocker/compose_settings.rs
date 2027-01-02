//! The settings of a Compose service that are also options of `run`. The
//! expected values are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use serde_json::{Value, json};
use stand_in::Engine;

/// A project whose services use the image `fixture` and no network.
struct Project {
    engine: Engine,
}

impl Project {
    fn new(services: &[(&str, &str)]) -> Self {
        let project = Self {
            engine: Engine::new(),
        };
        project.write("compose.yaml", services);
        project
    }

    fn write(&self, file: &str, services: &[(&str, &str)]) {
        let mut text = "name: app\nservices:\n".to_owned();
        for (name, settings) in services {
            text += &format!("  {name}: {{image: fixture, network_mode: none, {settings}}}\n");
        }
        fs::write(self.engine.path(file), text).unwrap();
    }

    fn up(&self) {
        self.engine.ok(&["compose", "up", "-d"]);
    }

    fn inspect(&self, service: &str) -> Value {
        let name = format!("app-{service}-1");
        let document: Value = serde_json::from_str(&self.engine.ok(&["inspect", &name])).unwrap();
        document[0].clone()
    }

    fn config(&self, options: &[&str]) -> Value {
        let text = self
            .engine
            .ok(&[&["compose"], options, &["config"]].concat());
        serde_yaml_ng::from_str(&text).unwrap()
    }

    /// The error of `compose config`.
    fn refused(&self, settings: &str) -> String {
        self.write("compose.yaml", &[("web", settings)]);
        self.engine.error(&["compose", "config"]).1
    }
}

#[test]
fn a_service_has_the_settings_of_run() {
    let project = Project::new(&[(
        "web",
        r#"hostname: h1, domainname: example.org, tty: true, stdin_open: true,
           stop_signal: SIGUSR1, stop_grace_period: 1m30s, init: false, expose: ["80", 90],
           annotations: [a.b=c, e], tmpfs: "/run:size=1m", shm_size: 10m,
           cpu_shares: 512, cpu_quota: 50000, cpu_period: 100000, cpuset: 0,
           mem_limit: 64M, mem_reservation: 32m, memswap_limit: 128m,
           ulimits: {nproc: 50, nofile: {soft: 20, hard: 40}},
           sysctls: {kernel.msgmax: 1024}, umask: 027, oom_score_adj: 900,
           ipc: shareable, pid: host, cgroup: host, userns_mode: host,
           logging: {driver: local, options: {max-size: 1m, max-file: 3}},
           devices: ["/dev/null:/dev/more:rw", {source: /dev/zero, target: /dev/z2}],
           healthcheck: {test: [CMD, "/true"], start_period: 10s, start_interval: 1s}"#,
    )]);
    project.up();
    let found = project.inspect("web");
    let config = &found["Config"];
    assert_eq!(config["Hostname"], "h1");
    assert_eq!(config["Domainname"], "example.org");
    assert_eq!(config["Tty"], true);
    assert_eq!(config["OpenStdin"], true);
    assert_eq!(config["StopSignal"], "SIGUSR1");
    assert_eq!(config["StopTimeout"], 90);
    assert_eq!(config["ExposedPorts"], json!({"80/tcp": {}, "90/tcp": {}}));
    assert_eq!(
        config["Healthcheck"]["StartInterval"],
        json!(1_000_000_000_u64)
    );
    let host = &found["HostConfig"];
    for (key, value) in [
        ("Annotations", json!({"a.b": "c", "e": ""})),
        ("Tmpfs", json!({"/run": "size=1m"})),
        ("ShmSize", json!(10 << 20)),
        ("CpuShares", json!(512)),
        ("CpuQuota", json!(50000)),
        ("CpuPeriod", json!(100_000)),
        ("CpusetCpus", json!("0")),
        ("Memory", json!(64 << 20)),
        ("MemoryReservation", json!(32 << 20)),
        ("MemorySwap", json!(128 << 20)),
        ("Sysctls", json!({"kernel.msgmax": "1024"})),
        ("OomScoreAdj", json!(900)),
        ("IpcMode", json!("shareable")),
        ("PidMode", json!("host")),
        ("CgroupnsMode", json!("host")),
        ("UsernsMode", json!("host")),
        (
            "LogConfig",
            json!({"Type": "local", "Config": {"max-size": "1m", "max-file": "3"}}),
        ),
    ] {
        assert_eq!(host[key], value, "{key}");
    }
    let limits = host["Ulimits"].as_array().unwrap();
    assert!(limits.contains(&json!({"Name": "nproc", "Soft": 50, "Hard": 50})));
    assert!(limits.contains(&json!({"Name": "nofile", "Soft": 20, "Hard": 40})));
    let devices: Vec<&Value> = host["Devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| &device["PathInContainer"])
        .collect();
    assert_eq!(devices, ["/dev/more", "/dev/z2"]);
    let spec = fs::read(
        project
            .engine
            .path("store/containers/app-web-1/config.json"),
    )
    .unwrap();
    let spec: Value = serde_json::from_slice(&spec).unwrap();
    assert_eq!(spec["process"]["user"]["umask"], 0o27);
}

#[test]
fn an_umask_is_read_as_docker_reads_it() {
    for (written, expected) in [
        ("027", 0o27),
        ("\"0027\"", 0o27),
        ("0o27", 0o27),
        ("23", 23),
        ("\"23\"", 23),
    ] {
        let project = Project::new(&[("web", &format!("umask: {written}"))]);
        project.up();
        let path = project
            .engine
            .path("store/containers/app-web-1/config.json");
        let spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(spec["process"]["user"]["umask"], expected, "{written}");
    }
}

#[test]
fn init_runs_the_command_under_an_init() {
    let project = Project::new(&[("web", "init: true"), ("plain", "init: false")]);
    // The stand-in looks for the program in the image.
    let context = project.engine.context();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY payload /payload\nCOPY payload /sbin/docker-init\nCMD [\"/payload\"]\n",
    )
    .unwrap();
    let context = context.to_str().unwrap();
    project.engine.ok(&["build", "-t", "fixture", context]);
    project.up();
    assert_eq!(project.inspect("web")["HostConfig"]["Init"], true);
    assert_ne!(project.inspect("plain")["HostConfig"]["Init"], true);
}

#[test]
fn labels_come_from_files_and_from_the_service() {
    let project = Project::new(&[(
        "web",
        "label_file: [a.labels, b.labels], labels: {OWN: mine, NUMBER: 5, YES: true, EMPTY: }",
    )]);
    let write = |name: &str, text: &str| fs::write(project.engine.path(name), text).unwrap();
    write("a.labels", "FILE=a\nOWN=file\n# no\nQUOTED=\"x y\"\n");
    write("b.labels", "FILE=b\n");
    project.up();
    let mut labels = project.inspect("web")["Config"]["Labels"].take();
    let own = labels.as_object_mut().unwrap();
    own.retain(|key, _| !key.starts_with("com.docker.compose."));
    assert_eq!(
        labels,
        json!({"FILE": "b", "OWN": "mine", "QUOTED": "x y", "NUMBER": "5", "YES": "true", "EMPTY": ""})
    );
    let printed = &project.config(&[])["services"]["web"];
    assert_eq!(printed["labels"]["FILE"], "b");
    fs::remove_file(project.engine.path("b.labels")).unwrap();
    let (_, error) = project.engine.error(&["compose", "config"]);
    assert!(error.contains("b.labels"), "{error}");
}

#[test]
fn deploy_sets_limits_and_restarts() {
    let project = Project::new(&[(
        "web",
        r#"deploy: {replicas: 1, mode: replicated, placement: {constraints: [a==b]},
             restart_policy: {condition: on-failure, delay: 5s, max_attempts: 3, window: 2m},
             resources: {limits: {cpus: "0.5", memory: 50M, pids: 9}, reservations: {cpus: 0.25, memory: 20M}}}"#,
    )]);
    project.up();
    let host = &project.inspect("web")["HostConfig"];
    assert_eq!(host["NanoCpus"], 500_000_000);
    assert_eq!(host["Memory"], 50 << 20);
    assert_eq!(host["MemoryReservation"], 20 << 20);
    assert_eq!(host["PidsLimit"], 9);
    assert_eq!(
        host["RestartPolicy"],
        json!({"Name": "on-failure", "MaximumRetryCount": 3})
    );
    let warned = project.engine.run(&["compose", "config"]).stderr;
    let warned = String::from_utf8(warned).unwrap();
    for key in ["deploy.mode", "deploy.placement"] {
        assert!(warned.contains(key), "{warned}");
    }

    for (settings, policy) in [
        ("deploy: {restart_policy: {condition: any}}", "always"),
        ("deploy: {restart_policy: {condition: none}}", "no"),
        (
            "restart: always, deploy: {restart_policy: {condition: on-failure}}",
            "on-failure",
        ),
        (
            "restart: always, deploy: {restart_policy: {delay: 1s}}",
            "always",
        ),
    ] {
        project.write("compose.yaml", &[("web", settings)]);
        assert_eq!(
            project.config(&[])["services"]["web"]["restart"],
            policy,
            "{settings}"
        );
    }
}

#[test]
fn a_service_can_share_with_another_service() {
    let project = Project::new(&[
        ("aaa", "volumes_from: ['web:ro', 'container:other']"),
        ("web", "volumes: ['data:/data']"),
    ]);
    let text = fs::read_to_string(project.engine.path("compose.yaml")).unwrap();
    fs::write(
        project.engine.path("compose.yaml"),
        text + "volumes: {data: }\n",
    )
    .unwrap();
    project
        .engine
        .ok(&["create", "--name", "other", "-v", "/more", "fixture"]);
    // `web` starts first, because `aaa` needs it.
    assert_eq!(
        project.engine.ok(&["compose", "up", "-d"]),
        "app-web-1\napp-aaa-1\n"
    );
    let found = project.inspect("aaa");
    let mounts: Vec<(&str, bool)> = found["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mount| {
            (
                mount["Destination"].as_str().unwrap(),
                mount["RW"].as_bool().unwrap(),
            )
        })
        .collect();
    assert!(mounts.contains(&("/data", false)), "{mounts:?}");
    assert!(mounts.contains(&("/more", true)), "{mounts:?}");

    // The stand-in has no namespaces. `workflows.sh` joins real ones.
    project.write(
        "compose.yaml",
        &[
            ("aaa", "pid: 'service:web', ipc: 'service:web'"),
            ("web", ""),
        ],
    );
    let aaa = &project.config(&[])["services"]["aaa"];
    assert_eq!(
        aaa["depends_on"],
        json!({"web": {"condition": "service_started", "required": true}})
    );
    assert_eq!(aaa["pid"], "service:web");

    let error = project.refused("pid: 'service:nope'");
    assert!(
        error.contains("service \"web\" depends on undefined service \"nope\""),
        "{error}"
    );
}

#[test]
fn a_pull_policy_says_when_images_are_made() {
    let project = Project::new(&[]);
    let path = project.engine.path("compose.yaml");
    fs::write(
        &path,
        "services: {web: {image: 'localhost:1/missing', network_mode: none, pull_policy: never}}\n",
    )
    .unwrap();
    let (_, error) = project.engine.error(&["compose", "up", "-d"]);
    assert!(!error.contains("localhost:1/v2"), "{error}");
    // It has nothing to pull.
    assert_eq!(project.engine.ok(&["compose", "pull"]), "");

    let build =
        "name: app\nservices: {web: {build: context, network_mode: none, pull_policy: build}}\n";
    fs::write(&path, build).unwrap();
    for _ in 0..2 {
        let printed = project
            .engine
            .ok(&["compose", "up", "-d", "--force-recreate"]);
        assert!(printed.contains("Built app-web"), "{printed}");
    }
    let error = project.refused("pull_policy: daily");
    assert!(
        error.contains("pull_policy \"daily\" is not supported"),
        "{error}"
    );
}

#[test]
fn a_grace_period_also_counts_for_down() {
    let project = Project::new(&[("web", "stop_grace_period: 300ms")]);
    project.up();
    assert_eq!(project.inspect("web")["Config"]["StopTimeout"], 0);
    project.engine.ok(&["compose", "down"]);
    assert_eq!(project.engine.ok(&["ps", "-aq"]), "");
}

#[test]
fn later_files_change_the_settings() {
    let project = Project::new(&[(
        "web",
        r#"labels: [A=1, B=2], sysctls: [net.a=1], annotations: {a: 1}, tmpfs: /run,
           ulimits: {nofile: 5, nproc: {soft: 1, hard: 2}}, expose: [80],
           logging: {driver: local, options: {max-size: 1m}},
           devices: [/dev/null, "/dev/zero:/dev/x"], volumes_from: [db],
           deploy: {resources: {limits: {cpus: 1, memory: 8m}}}"#,
    )]);
    let services = |over: &str| {
        let path = project.engine.path("over.yaml");
        fs::write(path, format!("services: {{web: {{{over}}}}}\n")).unwrap();
        let text = fs::read_to_string(project.engine.path("compose.yaml")).unwrap();
        if !text.contains("  db:") {
            let db = "  db: {image: fixture, network_mode: none}\n";
            fs::write(project.engine.path("compose.yaml"), text + db).unwrap();
        }
        let files = ["-f", "compose.yaml", "-f", "over.yaml"];
        project.config(&files)["services"]["web"].clone()
    };
    let web = services(
        r#"labels: {A: 3}, sysctls: {net.a: 2, net.b: 3}, annotations: [a=2], tmpfs: [/x],
           ulimits: {nofile: {soft: 1, hard: 2}, nproc: 7}, expose: ["80", 81],
           logging: {options: {max-file: 2}}, devices: ["/dev/full:/dev/null"],
           volumes_from: [db, "db:ro"], deploy: {resources: {limits: {cpus: 2}}}"#,
    );
    assert_eq!(web["labels"], json!({"A": "3", "B": "2"}));
    assert_eq!(web["sysctls"], json!({"net.a": "2", "net.b": "3"}));
    assert_eq!(web["annotations"], json!({"a": "2"}));
    assert_eq!(web["tmpfs"], json!(["/run", "/x"]));
    assert_eq!(
        web["ulimits"],
        json!({"nofile": {"soft": 1, "hard": 2}, "nproc": 7})
    );
    assert_eq!(web["expose"], json!(["80", "81"]));
    assert_eq!(
        web["logging"],
        json!({"driver": "local", "options": {"max-size": "1m", "max-file": "2"}})
    );
    assert_eq!(
        web["devices"],
        json!([
            {"source": "/dev/full", "target": "/dev/null", "permissions": "rwm"},
            {"source": "/dev/zero", "target": "/dev/x", "permissions": "rwm"},
        ])
    );
    assert_eq!(web["volumes_from"], json!(["db", "db:ro"]));
    assert_eq!(
        web["deploy"]["resources"]["limits"],
        json!({"cpus": 2, "memory": "8388608"})
    );
    // Another driver has other options.
    let web = services("logging: {driver: json-file, options: {max-file: 2}}");
    assert_eq!(
        web["logging"],
        json!({"driver": "json-file", "options": {"max-file": "2"}})
    );
}

#[test]
fn variables_become_numbers_and_switches() {
    let project = Project::new(&[(
        "web",
        r#"init: "${ON:-yes}", tty: "${ON:-true}", cpu_shares: "${N:-7}", oom_score_adj: "${N:-7}",
           ulimits: {nproc: "${N:-7}", nofile: {soft: "${N:-7}", hard: "8"}},
           deploy: {replicas: "${ONE:-1}", resources: {limits: {pids: "${N:-7}"}}}"#,
    )]);
    let web = &project.config(&[])["services"]["web"];
    assert_eq!(web["init"], true);
    assert_eq!(web["tty"], true);
    assert_eq!(web["cpu_shares"], 7);
    assert_eq!(web["oom_score_adj"], 7);
    assert_eq!(
        web["ulimits"],
        json!({"nproc": 7, "nofile": {"soft": 7, "hard": 8}})
    );
    assert_eq!(web["deploy"]["resources"]["limits"]["pids"], 7);
    let error = project.refused("init: '${X:-maybe}'");
    assert!(error.contains("invalid boolean: maybe"), "{error}");
}

#[test]
fn wrong_settings_are_refused_before_anything_starts() {
    let project = Project::new(&[]);
    for (settings, reason) in [
        (
            "mem_limit: 10m, deploy: {resources: {limits: {memory: 20m}}}",
            "can't set distinct values on 'mem_limit' and 'deploy.resources.limits.memory'",
        ),
        (
            "cpus: 1, deploy: {resources: {limits: {cpus: 2}}}",
            "can't set distinct values on 'cpus'",
        ),
        (
            "pids_limit: 1, deploy: {resources: {limits: {pids: 2}}}",
            "can't set distinct values on 'pids_limit'",
        ),
        (
            "mem_reservation: 6m, deploy: {resources: {reservations: {memory: 7m}}}",
            "can't set distinct values on 'mem_reservation'",
        ),
        (
            "deploy: {replicas: 2}",
            "deploy.replicas: a service has one container",
        ),
        (
            "deploy: {restart_policy: {condition: any, max_attempts: 3}}",
            "restart",
        ),
        ("deploy: {restart_policy: {condition: bad}}", "restart"),
        ("stop_grace_period: '5'", "stop_grace_period"),
        ("ulimits: {nofile: {soft: 1}}", "ulimits"),
        ("umask: 'x'", "umask"),
        ("sysctls: [nope=1]", "sysctl"),
        ("ipc: bad", "invalid IPC mode"),
        ("pid: bad", "invalid PID mode"),
        ("cgroup: bad", "invalid cgroup namespace mode"),
        ("uts: bad", "invalid UTS mode"),
        ("uts: host, hostname: x", ""),
        ("logging: {driver: syslog}", "unsupported log driver"),
        ("logging: {options: {x: y}}", "unknown log opt"),
        ("devices: [null]", "devices"),
        ("devices: [dev/null]", "use the path of a device"),
        ("mac_address: bad", "is not a MAC address"),
        ("volumes_from: ['web:bad']", "web"),
        ("stop_signal: NOPE", "NOPE"),
        ("shm_size: big", "big"),
        ("labels: {a: [b]}", "a name needs a single value"),
    ] {
        let error = project.refused(settings);
        assert!(
            error.contains("web") || error.contains("compose.yaml"),
            "{settings}: {error}"
        );
        assert!(error.contains(reason), "{settings}: {error}");
    }
}

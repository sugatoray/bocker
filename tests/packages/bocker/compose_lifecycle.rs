//! The Compose commands that create, start, pause, kill and remove the
//! containers of services, and the options of `up`, `down`, `pull` and `run`.
//! The expected results are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    process::{Output, Stdio},
};

use serde_json::Value;
use stand_in::Engine;

/// A project `shop` whose services run until they are stopped.
struct Shop {
    engine: Engine,
}

const SERVICES: &[(&str, &str)] = &[
    ("web", "depends_on: [db]"),
    ("db", "volumes: [\"data:/data\"]"),
    ("tools", "profiles: [extra]"),
];

impl Shop {
    fn new() -> Self {
        let shop = Self {
            engine: Engine::new(),
        };
        shop.write(SERVICES);
        shop
    }

    fn write(&self, services: &[(&str, &str)]) {
        let mut text = "name: shop\nservices:\n".to_owned();
        for (name, settings) in services {
            let image = if settings.contains("image:") {
                ""
            } else {
                "image: fixture, "
            };
            text += &format!("  {name}: {{{image}network_mode: none, {settings}}}\n");
        }
        text += "volumes: {data: , more: }\n";
        fs::write(self.engine.path("compose.yaml"), text).unwrap();
    }

    fn output(&self, args: &[&str]) -> Output {
        self.engine.run(&[&["compose"], args].concat())
    }

    /// Runs a command that must work, and returns its output and messages.
    fn all(&self, args: &[&str]) -> (String, String) {
        let output = self.output(args);
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{args:?}: {error}");
        (String::from_utf8(output.stdout).unwrap(), error)
    }

    /// The messages of a command that must work.
    fn ok(&self, args: &[&str]) -> String {
        self.all(args).1
    }

    /// The error of a command that must fail, always with status 1.
    fn error(&self, args: &[&str]) -> String {
        let output = self.output(args);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}: {error}");
        error
    }

    /// The project's containers and their states.
    fn states(&self) -> String {
        let text = self
            .engine
            .ok(&["ps", "-a", "--format", "{{.Names}} {{.State}}"]);
        let mut lines: Vec<_> = text
            .lines()
            .map(|line| line.strip_prefix("shop-").unwrap_or(line))
            .collect();
        lines.sort_unstable();
        lines.join(", ")
    }

    fn inspect(&self, container: &str) -> Value {
        let text = self.engine.ok(&["inspect", container]);
        serde_json::from_str::<Value>(&text).unwrap()[0].clone()
    }

    fn id(&self, service: &str) -> String {
        let container = self.inspect(&format!("shop-{service}-1"));
        container["Id"].as_str().unwrap().to_owned()
    }

    fn ids(&self) -> BTreeMap<&'static str, String> {
        [("web", self.id("web")), ("db", self.id("db"))].into()
    }

    fn volumes(&self) -> Vec<String> {
        let text = self.engine.ok(&["volume", "ls", "-q"]);
        text.lines().map(str::to_owned).collect()
    }

    /// Builds an image with a volume of its own.
    fn image(&self, name: &str, extra: &str) {
        let folder = self.engine.path("image");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("payload"), b"fixture").unwrap();
        fs::write(
            folder.join("Dockerfile"),
            format!("FROM scratch\nCOPY payload /payload\n{extra}CMD [\"/payload\"]\n"),
        )
        .unwrap();
        self.engine
            .ok(&["build", "-t", name, folder.to_str().unwrap()]);
    }
}

#[test]
fn create_makes_the_containers_that_start_then_starts() {
    let shop = Shop::new();
    let message = shop.error(&["start"]);
    assert!(
        message.contains("service \"db\" has no container to start"),
        "{message}"
    );
    assert_eq!(
        shop.ok(&["create"]),
        "Container shop-db-1 Created\nContainer shop-web-1 Created\n"
    );
    assert_eq!(shop.states(), "db-1 created, web-1 created");
    let ids = shop.ids();
    assert_eq!(shop.ok(&["create"]), "");

    // `start` needs no profile, and leaves out services without a container.
    assert_eq!(
        shop.ok(&["start"]),
        "Container shop-db-1 Started\nContainer shop-web-1 Started\n"
    );
    assert_eq!(shop.states(), "db-1 running, web-1 running");
    assert_eq!(shop.ids(), ids);
    assert_eq!(shop.ok(&["start"]), "");

    // A service starts with what it depends on.
    shop.ok(&["stop"]);
    shop.ok(&["start", "web"]);
    assert_eq!(shop.states(), "db-1 running, web-1 running");
    let message = shop.error(&["start", "tools"]);
    assert!(message.contains("service \"tools\" has no container to start"));
    shop.ok(&["create", "tools"]);
    assert_eq!(
        shop.ok(&["start", "tools"]),
        "Container shop-tools-1 Started\n"
    );
    for command in ["create", "start", "pause", "unpause", "kill", "rm"] {
        let message = shop.error(&[command, "nope"]);
        assert!(message.contains("no such service: nope"), "{message}");
    }
}

#[test]
fn pause_and_unpause_hold_the_services() {
    let shop = Shop::new();
    assert_eq!(shop.ok(&["pause"]), "");
    assert_eq!(shop.ok(&["unpause"]), "");
    shop.ok(&["up", "-d"]);
    assert_eq!(
        shop.ok(&["pause"]),
        "Container shop-web-1 Paused\nContainer shop-db-1 Paused\n"
    );
    assert_eq!(shop.states(), "db-1 paused, web-1 paused");
    let message = shop.error(&["pause", "web"]);
    assert!(message.contains("shop-web-1 is already paused"));
    for command in [&["start", "web"][..], &["up", "-d"]] {
        let message = shop.error(command);
        assert!(
            message.contains("cannot start a paused container, try unpause instead"),
            "{message}"
        );
    }
    assert_eq!(
        shop.ok(&["unpause", "web"]),
        "Container shop-web-1 Unpaused\n"
    );
    let message = shop.error(&["unpause", "web"]);
    assert!(message.contains("shop-web-1 is not paused"), "{message}");
    assert_eq!(shop.states(), "db-1 paused, web-1 running");
    // A stopped container isn't there to pause.
    shop.ok(&["stop", "web"]);
    assert_eq!(shop.ok(&["pause", "web"]), "");
}

#[test]
fn kill_sends_a_signal_to_what_runs() {
    let shop = Shop::new();
    assert_eq!(shop.ok(&["kill"]), "No container to kill\n");
    shop.ok(&["up", "-d"]);
    shop.ok(&["run", "-d", "--name", "once", "web"]);
    let message = shop.error(&["kill", "-s", "FOO"]);
    assert!(message.contains("FOO"), "{message}");
    // The one-off containers of a service count too.
    let message = shop.ok(&["kill", "web"]);
    assert!(message.contains("Container shop-web-1 Killed\n"));
    assert!(message.contains("Container once Killed\n"), "{message}");
    assert_eq!(shop.states(), "db-1 running, once exited, web-1 exited");
    assert_eq!(shop.ok(&["kill", "web"]), "No container to kill\n");
    assert_eq!(
        shop.ok(&["kill", "--signal", "SIGTERM"]),
        "Container shop-db-1 Killed\n"
    );
}

#[test]
fn rm_removes_stopped_containers_after_a_question() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.ok(&["rm", "-f"]), "No stopped containers\n");
    shop.ok(&["stop", "web"]);
    let answer = |text: &str| {
        let mut child = shop
            .engine
            .command(&["compose", "rm"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    for no in ["", "n\n"] {
        let asked = answer(no);
        assert!(asked.starts_with("Going to remove shop-web-1\n"), "{asked}");
        assert!(asked.contains("[y/N]"), "{asked}");
        assert_eq!(shop.states(), "db-1 running, web-1 exited");
    }
    answer("y\n");
    assert_eq!(shop.states(), "db-1 running");

    // `-f` after the command is not the project's file.
    shop.ok(&["create"]);
    shop.ok(&["-f", "compose.yaml", "rm", "-f", "web"]);
    shop.ok(&["create"]);
    shop.ok(&["rm", "--file", "compose.yaml", "-f", "web"]);
    assert_eq!(shop.states(), "db-1 running");

    assert_eq!(
        shop.all(&["rm", "--stop", "--force"]),
        (
            "Going to remove shop-db-1\n".to_owned(),
            "Container shop-db-1 Stopped\nContainer shop-db-1 Removed\n".to_owned()
        )
    );
    assert_eq!(shop.states(), "");
    assert_eq!(shop.volumes(), ["shop_data"]);
}

#[test]
fn rm_and_down_remove_anonymous_volumes_only_when_asked() {
    let shop = Shop::new();
    shop.image("keeper", "VOLUME /kept\n");
    shop.write(&[("db", "image: keeper")]);
    for (remove, left) in [
        (&["rm", "-sf"][..], 1),
        (&["rm", "-sfv"], 1),
        (&["down"], 2),
        (&["down", "-v"], 2),
    ] {
        shop.ok(&["up", "-d"]);
        shop.ok(remove);
        assert_eq!(shop.states(), "");
        assert_eq!(shop.volumes().len(), left, "{remove:?}");
    }
}

#[test]
fn up_replaces_a_container_whose_settings_changed() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    let first = shop.ids();
    let labels = &shop.inspect("shop-web-1")["Config"]["Labels"];
    for (label, value) in [
        ("project", "shop"),
        ("service", "web"),
        ("oneoff", "False"),
        ("container-number", "1"),
    ] {
        assert_eq!(labels[format!("com.docker.compose.{label}")], value);
    }
    // These don't change the container.
    shop.write(&[
        ("web", "depends_on: [db], pull_policy: missing"),
        ("db", "volumes: [\"data:/data\"], profiles: []"),
    ]);
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.ids(), first);

    shop.write(&[
        ("web", "depends_on: [db]"),
        (
            "db",
            "volumes: [\"data:/data\"], environment: {A: \"${A:-1}\"}",
        ),
    ]);
    shop.ok(&["up", "-d", "--no-recreate"]);
    assert_eq!(shop.ids(), first);
    shop.ok(&["stop"]);
    shop.ok(&["start"]);
    assert_eq!(shop.ids(), first);
    let message = shop.ok(&["up", "-d"]);
    assert!(
        message.contains("Container shop-db-1 Recreated\n"),
        "{message}"
    );
    let second = shop.ids();
    assert_ne!(second["db"], first["db"]);
    assert_eq!(second["web"], first["web"]);
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.ids(), second);

    // A variable of the file counts as what it makes of the service.
    let output = shop
        .engine
        .command(&["compose", "create", "web"])
        .env("A", "2")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(shop.states(), "db-1 created, web-1 running");
    assert_ne!(shop.id("db"), second["db"]);
}

#[test]
fn up_replaces_a_container_under_its_new_name_or_image() {
    let shop = Shop::new();
    shop.image("moving", "");
    shop.write(&[("web", "image: moving"), ("db", "")]);
    shop.ok(&["up", "-d"]);
    let first = shop.ids();
    shop.image("moving", "ENV NEW=yes\n");
    shop.ok(&["up", "-d"]);
    assert_ne!(shop.id("web"), first["web"]);
    assert_eq!(shop.id("db"), first["db"]);

    shop.write(&[("web", "image: moving"), ("db", "container_name: store")]);
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.states(), "store running, web-1 running");
    shop.write(&[("web", "image: moving"), ("db", "")]);
    shop.ok(&["down"]);
    assert_eq!(shop.states(), "");
}

#[test]
fn up_leaves_a_container_of_an_older_bocker_alone() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    shop.ok(&["stop"]);
    let first = shop.ids();
    for container in ["shop-web-1", "shop-db-1"] {
        let path = shop
            .engine
            .path("store/containers")
            .join(container)
            .join("container.json");
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["labels"] = serde_json::json!({});
        fs::write(path, record.to_string()).unwrap();
    }
    shop.write(&[("web", "labels: {a: b}"), ("db", "")]);
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.ids(), first);
    shop.ok(&["up", "-d", "--force-recreate"]);
    assert_ne!(shop.ids(), first);
}

#[test]
fn a_replaced_container_keeps_its_anonymous_volumes() {
    let shop = Shop::new();
    shop.image("keeper", "VOLUME /kept\n");
    shop.write(&[("db", "image: keeper")]);
    shop.ok(&["up", "-d"]);
    let volume = || {
        shop.inspect("shop-db-1")["Mounts"][0]["Name"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = volume();
    shop.ok(&["up", "-d", "--force-recreate"]);
    assert_eq!(volume(), first);
    shop.write(&[("db", "image: keeper, labels: {a: b}")]);
    shop.ok(&["up", "-d"]);
    assert_eq!(volume(), first);
    shop.ok(&["up", "-d", "--force-recreate", "--renew-anon-volumes"]);
    assert_ne!(volume(), first);
    // Docker keeps the old one, too.
    assert_eq!(shop.volumes().len(), 2);
    // It is still an anonymous one.
    shop.ok(&["up", "-d", "--force-recreate"]);
    shop.ok(&["down", "-v"]);
    assert_eq!(shop.volumes(), [first]);
}

#[test]
fn up_replaces_dependencies_only_when_asked() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    let first = shop.ids();
    shop.ok(&["up", "-d", "--force-recreate", "web"]);
    let second = shop.ids();
    assert_eq!(second["db"], first["db"]);
    assert_ne!(second["web"], first["web"]);
    shop.ok(&["up", "-d", "--always-recreate-deps", "web"]);
    assert_ne!(shop.id("db"), second["db"]);
    assert_eq!(shop.id("web"), second["web"]);

    // Who shares a namespace with a container that goes needs the new one.
    shop.write(&[
        ("web", "ipc: \"service:db\""),
        ("db", "ipc: shareable"),
        ("other", "depends_on: [db]"),
    ]);
    shop.ok(&["create"]);
    let first = (shop.ids(), shop.id("other"));
    shop.write(&[
        ("web", "ipc: \"service:db\""),
        ("db", "ipc: shareable, labels: {a: b}"),
        ("other", "depends_on: [db]"),
    ]);
    shop.ok(&["create"]);
    assert_ne!(shop.id("db"), first.0["db"]);
    assert_ne!(shop.id("web"), first.0["web"]);
    assert_eq!(shop.id("other"), first.1);
}

#[test]
fn up_can_stop_before_the_start() {
    let shop = Shop::new();
    assert_eq!(
        shop.ok(&["up", "--no-start"]),
        "Container shop-db-1 Created\nContainer shop-web-1 Created\n"
    );
    assert_eq!(shop.states(), "db-1 created, web-1 created");
    shop.ok(&["up", "-d", "--no-start", "-t", "3", "-y", "--quiet-pull"]);
    assert_eq!(shop.states(), "db-1 created, web-1 created");
    for (options, other) in [
        (["--build", "--no-build"], "--no-build"),
        (["--force-recreate", "--no-recreate"], "--no-recreate"),
    ] {
        for command in ["up", "create"] {
            let message = shop.error(&[&[command], &options[..]].concat());
            assert!(message.contains(other), "{message}");
        }
    }
    let message = shop.error(&["up", "--always-recreate-deps", "--no-recreate"]);
    assert!(message.contains("cannot be used with"), "{message}");
}

#[test]
fn up_and_create_choose_where_an_image_comes_from() {
    let shop = Shop::new();
    fs::create_dir(shop.engine.path("app")).unwrap();
    let dockerfile = |value: &str| {
        fs::write(
            shop.engine.path("app/Dockerfile"),
            format!("FROM scratch\nENV VALUE={value}\nCMD [\"/payload\"]\n"),
        )
        .unwrap();
    };
    dockerfile("one");
    let services = "  app: {build: app, network_mode: none}\n";
    fs::write(
        shop.engine.path("compose.yaml"),
        format!("name: shop\nservices:\n{services}"),
    )
    .unwrap();
    for refused in [
        &["create", "--no-build", "--pull", "never"][..],
        &["up", "-d", "--no-build", "--pull", "never"],
    ] {
        let message = shop.error(refused);
        assert!(message.contains("shop-app"), "{message}");
    }
    shop.ok(&["create"]);
    let first = shop.id("app");
    dockerfile("two");
    shop.ok(&["create"]);
    assert_eq!(shop.id("app"), first);
    shop.ok(&["create", "--pull", "build"]);
    let second = shop.id("app");
    assert_ne!(second, first);
    // A build without a change leaves the container.
    shop.ok(&["create", "--build"]);
    assert_eq!(shop.id("app"), second);
    shop.ok(&["create", "--no-build"]);
    let message = shop.output(&["up", "--pull", "build"]);
    assert!(!message.status.success());
}

#[test]
fn orphans_stay_until_they_are_asked_to_go() {
    let shop = Shop::new();
    shop.ok(&["--profile", "extra", "up", "-d"]);
    // A service whose profile is off is still one of the project.
    assert!(!shop.ok(&["up", "-d"]).contains("orphan"));
    shop.write(&SERVICES[..2]);
    let warning = "Found orphan containers (shop-tools-1) for this project";
    for command in [&["up", "-d"][..], &["create"]] {
        let message = shop.ok(command);
        assert!(message.contains(warning), "{message}");
        assert!(message.contains("--remove-orphans"), "{message}");
    }
    let output = shop
        .engine
        .command(&["compose", "up", "-d"])
        .env("COMPOSE_IGNORE_ORPHANS", "1")
        .output()
        .unwrap();
    assert!(output.stderr.is_empty(), "{output:?}");

    shop.ok(&["down"]);
    assert_eq!(shop.states(), "tools-1 running");
    let message = shop.ok(&["up", "-d", "--remove-orphans"]);
    assert!(
        message.contains("Container shop-tools-1 Removed\n"),
        "{message}"
    );
    assert_eq!(shop.states(), "db-1 running, web-1 running");

    // A one-off container is an orphan after its end.
    shop.ok(&["run", "-d", "--name", "once", "web"]);
    assert!(!shop.ok(&["up", "-d"]).contains("orphan"));
    shop.ok(&["kill", "web"]);
    shop.ok(&["down"]);
    assert_eq!(shop.states(), "once exited");
    shop.ok(&["down", "--remove-orphans"]);
    assert_eq!(shop.states(), "");

    shop.write(SERVICES);
    shop.ok(&["--profile", "extra", "up", "-d"]);
    shop.write(&SERVICES[..2]);
    assert!(
        shop.ok(&["run", "--rm", "web", "/bin/sh", "-c", "true"])
            .contains(warning)
    );
    shop.ok(&[
        "run",
        "--rm",
        "--remove-orphans",
        "web",
        "/bin/sh",
        "-c",
        "true",
    ]);
    assert_eq!(shop.states(), "db-1 running, web-1 running");

    shop.write(SERVICES);
    shop.ok(&["--profile", "extra", "up", "-d"]);
    shop.write(&SERVICES[..2]);
    shop.ok(&["kill", "--remove-orphans"]);
    assert_eq!(shop.states(), "db-1 exited, tools-1 exited, web-1 exited");
}

#[test]
fn down_takes_services_and_a_timeout() {
    let shop = Shop::new();
    shop.write(&[
        ("web", "volumes: [\"more:/more\"]"),
        ("db", "volumes: [\"data:/data\"]"),
    ]);
    shop.ok(&["up", "-d"]);
    shop.ok(&["down", "-t", "0", "web"]);
    assert_eq!(shop.states(), "db-1 running");
    shop.ok(&["up", "-d"]);
    // Only the volumes that the service alone uses.
    shop.ok(&["rm", "-sf", "db"]);
    shop.ok(&["down", "-v", "web"]);
    assert_eq!(shop.volumes(), ["shop_data"]);
    let message = shop.error(&["down", "web", "nope"]);
    assert!(message.contains("no such service: nope"), "{message}");
    let message = shop.error(&["down", "-t", "-5"]);
    assert!(message.contains("-1 or nonnegative"), "{message}");
}

#[test]
fn down_removes_the_images_of_the_services() {
    let shop = Shop::new();
    fs::create_dir(shop.engine.path("app")).unwrap();
    fs::write(
        shop.engine.path("app/Dockerfile"),
        "FROM scratch\nENV BUILT=yes\nCMD [\"/payload\"]\n",
    )
    .unwrap();
    shop.image("other", "ENV OTHER=yes\n");
    fs::write(
        shop.engine.path("compose.yaml"),
        "name: shop\nservices:\n  \
         app: {build: app, network_mode: none}\n  \
         web: {image: other, network_mode: none}\n  \
         db: {image: fixture, network_mode: none}\n",
    )
    .unwrap();
    let images = || {
        let text = shop
            .engine
            .ok(&["images", "--format", "{{.Repository}}:{{.Tag}}"]);
        let mut names: Vec<_> = text.lines().map(str::to_owned).collect();
        names.sort();
        names.join(" ")
    };
    shop.ok(&["create"]);
    shop.engine.ok(&[
        "create",
        "--name",
        "stranger",
        "--network",
        "none",
        "fixture",
    ]);
    let message = shop.ok(&["down", "--rmi", "local"]);
    assert!(message.contains("Image shop-app:latest Removed\n"));
    assert_eq!(images(), "fixture:latest other:latest");
    // An image that another container uses stays, and one may be gone.
    let message = shop.ok(&["down", "--rmi", "all"]);
    assert!(message.contains("Image other Removed\n"), "{message}");
    assert!(
        message.contains("Image fixture Resource is still in use\n"),
        "{message}"
    );
    assert_eq!(images(), "fixture:latest");
    let output = shop.output(&["down", "--rmi", "some"]);
    assert!(!output.status.success());
}

#[test]
fn pull_chooses_the_services_and_forgives_failures() {
    let shop = Shop::new();
    // Nothing listens on this port.
    let gone = "127.0.0.1:1/gone";
    fs::write(
        shop.engine.path("compose.yaml"),
        format!(
            "name: shop\nservices:\n  \
             web: {{image: {gone}, depends_on: [db]}}\n  \
             db: {{image: {gone}/db}}\n  \
             app: {{build: context, image: {gone}/app}}\n  \
             here: {{image: fixture}}\n  \
             kept: {{image: {gone}/kept, pull_policy: never}}\n  \
             tools: {{image: {gone}/tools, profiles: [extra]}}\n"
        ),
    )
    .unwrap();
    let message = shop.error(&["pull", "web"]);
    assert!(
        message.contains(gone) && !message.contains("/db"),
        "{message}"
    );
    let message = shop.error(&["pull", "--include-deps", "web"]);
    assert!(message.contains("gone/db"), "{message}");

    let message = shop.ok(&["pull", "--ignore-pull-failures", "web", "app", "kept"]);
    assert!(message.contains(gone), "{message}");
    assert!(message.contains("compose build app"), "{message}");
    assert!(!message.contains("kept"), "{message}");
    let message = shop.ok(&["pull", "--ignore-pull-failures", "--ignore-buildable"]);
    assert!(message.contains("gone/db"), "{message}");
    assert!(
        !message.contains("/app") && !message.contains("tools"),
        "{message}"
    );
    let message = shop.ok(&["pull", "--ignore-pull-failures", "tools"]);
    assert!(message.contains("gone/tools"), "{message}");

    // An image that is here needs no registry.
    assert_eq!(shop.all(&["pull", "--policy", "missing", "here"]).0, "");
    assert_eq!(
        shop.all(&["pull", "-q", "--policy", "missing", "here"]).0,
        ""
    );
    let message = shop.error(&["pull", "nope"]);
    assert!(message.contains("no such service: nope"), "{message}");
}

#[test]
fn run_can_keep_its_dependencies_and_be_quiet() {
    let shop = Shop::new();
    shop.ok(&["up", "-d", "db"]);
    let first = shop.id("db");
    shop.write(&[
        ("web", "depends_on: [db]"),
        ("db", "volumes: [\"data:/data\"], labels: {a: b}"),
    ]);
    let echo = ["web", "/bin/sh", "-c", "echo hi"];
    let run = |options: &[&str]| shop.all(&[&["run", "--rm"], options, &echo].concat());
    assert_eq!(run(&["--no-recreate"]).0, "hi\n");
    assert_eq!(shop.id("db"), first);
    let (output, message) = run(&["--quiet-pull"]);
    assert_eq!(output, "hi\n");
    assert!(
        message.contains("Container shop-db-1 Recreated\n"),
        "{message}"
    );
    assert_ne!(shop.id("db"), first);
    shop.ok(&["down"]);
    assert_eq!(run(&["--quiet"]), ("hi\n".to_owned(), String::new()));
    assert_eq!(shop.states(), "db-1 running");
}

#[test]
fn a_replaced_container_keeps_the_nameless_volumes_of_the_file() {
    let shop = Shop::new();
    let write = |value: &str| {
        let settings = format!(
            "volumes: [/short, {{type: volume, target: /long}}], environment: {{A: \"{value}\"}}"
        );
        shop.write(&[("db", &settings)]);
    };
    let volumes = || {
        let container = shop.inspect("shop-db-1");
        let mounts = container["Mounts"].as_array().unwrap().iter();
        mounts
            .map(|mount| (mount["Destination"].to_string(), mount["Name"].to_string()))
            .collect::<BTreeMap<_, _>>()
    };
    write("1");
    shop.ok(&["up", "-d"]);
    let first = volumes();
    assert_eq!(first.len(), 2);
    write("2");
    assert!(shop.ok(&["up", "-d"]).contains("Recreated"));
    assert_eq!(volumes(), first);
}

#[test]
fn down_leaves_a_volume_that_is_external_now() {
    let shop = Shop::new();
    shop.ok(&["up", "-d", "db"]);
    let path = shop.engine.path("compose.yaml");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("data: ,", "data: {external: true, name: shop_data},");
    fs::write(&path, text).unwrap();
    shop.ok(&["down", "-v"]);
    assert_eq!(shop.states(), "");
    assert_eq!(shop.volumes(), ["shop_data"]);
}

#[test]
fn down_for_a_service_finds_its_volume_by_its_own_name() {
    let shop = Shop::new();
    let path = shop.engine.path("compose.yaml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("data: ,", "data: {name: kept},")).unwrap();
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.volumes(), ["kept"]);
    shop.ok(&["down", "-v", "web"]);
    assert_eq!(shop.volumes(), ["kept"]);
    shop.ok(&["down", "-v", "db"]);
    assert_eq!(shop.volumes(), Vec::<String>::new());
}

#[test]
fn a_build_can_be_quiet() {
    let shop = Shop::new();
    let folder = shop.engine.path("quiet");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("Dockerfile"), "FROM fixture\nLABEL a=b\n").unwrap();
    shop.write(&[("web", "image: quiet, build: ./quiet")]);
    let printed = |args: &[&str]| {
        let (output, error) = shop.all(args);
        output + &error
    };
    assert!(printed(&["create", "--build"]).contains("Built"));
    for args in [
        &["create", "--build", "--quiet-build"][..],
        &["up", "-d", "--build", "--quiet-build"],
        &["run", "-d", "--build", "--quiet-build", "web"],
        &["run", "-d", "--build", "-q", "web"],
    ] {
        let printed = printed(args);
        assert!(!printed.contains("Built"), "{args:?}: {printed}");
    }
}

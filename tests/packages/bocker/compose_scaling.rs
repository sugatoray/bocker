//! Several containers for one service: `up --scale`, `create --scale`,
//! `scale`, the settings `scale` and `deploy.replicas`, and `--index`. The
//! expected results are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use serde_json::Value;
use stand_in::Engine;

const PROJECT: &str = "name: shop
services:
  web: {image: fixture, network_mode: none, depends_on: [db], volumes: [/anon]}
  db: {image: fixture, network_mode: none, stop_grace_period: 0s}
";

struct Shop {
    engine: Engine,
}

impl Shop {
    fn new(project: &str) -> Self {
        let shop = Self {
            engine: Engine::new(),
        };
        shop.write(project);
        shop
    }

    fn write(&self, text: &str) {
        fs::write(self.engine.path("compose.yaml"), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.engine.run(&[&["compose"], args].concat());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn ok(&self, args: &[&str]) -> (String, String) {
        let (code, out, messages) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {messages}");
        (out, messages)
    }

    fn fails(&self, args: &[&str], message: &str) {
        let (code, _, messages) = self.run(args);
        assert_eq!(code, 1, "{args:?}: {messages}");
        assert!(messages.contains(message), "{args:?}: {messages}");
    }

    /// Each container of the project with its number and state.
    fn containers(&self) -> Vec<String> {
        let format = "{{.Name}} {{.Label \"com.docker.compose.container-number\"}} {{.State}}";
        let (out, _) = self.ok(&["ps", "-a", "--format", format]);
        let mut lines: Vec<_> = out.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    }

    /// The names of the containers, without that of the project.
    fn names(&self) -> Vec<String> {
        let name = |line: String| line.split(' ').next().unwrap().replace("shop-", "");
        self.containers().into_iter().map(name).collect()
    }

    fn inspect(&self, name: &str) -> Value {
        let text = self.engine.ok(&["container", "inspect", name]);
        serde_json::from_str::<Value>(&text).unwrap()[0].clone()
    }

    fn id(&self, name: &str) -> String {
        self.inspect(name)["Id"].as_str().unwrap().to_owned()
    }

    /// The volume that a container has at `/anon`.
    fn volume(&self, name: &str) -> String {
        let mounts = self.inspect(name)["Mounts"].clone();
        let mounts = mounts.as_array().unwrap();
        let found = mounts.iter().find(|mount| mount["Destination"] == "/anon");
        found.unwrap()["Name"].as_str().unwrap().to_owned()
    }

    /// The containers that a command was run in since the last call.
    fn commanded(&self) -> Vec<String> {
        let runtime = self.engine.path("store/runtime");
        let mut found = Vec::new();
        for entry in fs::read_dir(runtime).unwrap() {
            let entry = entry.unwrap();
            if fs::remove_file(entry.path().join("exec.json")).is_ok() {
                found.push(entry.file_name().into_string().unwrap());
            }
        }
        found
    }
}

#[test]
fn up_scale_gives_a_service_numbered_containers() {
    let shop = Shop::new(PROJECT);
    shop.ok(&["up", "-d"]);
    let first = shop.id("shop-web-1");
    let (out, _) = shop.ok(&["up", "-d", "--scale", "web=3"]);
    for name in ["shop-db-1", "shop-web-1", "shop-web-2", "shop-web-3"] {
        assert!(out.contains(name), "{out}");
    }
    assert_eq!(
        shop.containers(),
        [
            "shop-db-1 1 running",
            "shop-web-1 1 running",
            "shop-web-2 2 running",
            "shop-web-3 3 running",
        ]
    );
    assert_eq!(shop.id("shop-web-1"), first);

    // The next number follows the highest one, also if others are free.
    shop.engine.ok(&["rm", "-f", "shop-web-2"]);
    shop.ok(&["up", "-d", "--scale", "web=3"]);
    assert_eq!(shop.names(), ["db-1", "web-1", "web-3", "web-4"]);

    // Without the option the file decides, and low numbers stay.
    let (_, messages) = shop.ok(&["up", "-d"]);
    assert!(messages.contains("Container shop-web-4 Removed"));
    assert_eq!(shop.names(), ["db-1", "web-1"]);
    assert_eq!(shop.id("shop-web-1"), first);

    // The last value counts. None at all is possible too.
    shop.ok(&["up", "-d", "--scale", "web=2", "--scale", "web=0"]);
    assert_eq!(shop.names(), ["db-1"]);
    shop.ok(&["down"]);
    assert!(shop.names().is_empty());
}

#[test]
fn up_and_create_check_their_scales() {
    let shop = Shop::new(PROJECT);
    for (scale, message) in [
        (
            "web",
            "invalid --scale option \"web\". Should be SERVICE=NUM",
        ),
        ("=2", "invalid --scale option \"=2\". Should be SERVICE=NUM"),
        ("web=x", "web=x"),
        ("web=-1", "web=-1"),
        ("nope=2", "no such service: nope"),
    ] {
        shop.fails(&["up", "-d", "--scale", scale], message);
        shop.fails(&["create", "--scale", scale], message);
    }
    shop.fails(&["up", "-d", "--scale", "web=2", "db"], "web");
    assert!(shop.names().is_empty());

    shop.ok(&["create", "--scale", "web=2"]);
    assert_eq!(
        shop.containers(),
        [
            "shop-db-1 1 created",
            "shop-web-1 1 created",
            "shop-web-2 2 created",
        ]
    );
    shop.ok(&["create"]);
    assert_eq!(shop.names(), ["db-1", "web-1"]);
}

#[test]
fn scale_changes_the_number_of_containers() {
    let shop = Shop::new(PROJECT);
    let (out, messages) = shop.ok(&["scale", "web=2"]);
    assert_eq!(out, "");
    assert!(
        messages.contains("Container shop-web-2 Started"),
        "{messages}"
    );
    assert_eq!(shop.names(), ["db-1", "web-1", "web-2"]);
    // What the service depends on gets the number that the file has.
    shop.ok(&["scale", "web=1", "db=3"]);
    assert_eq!(shop.names(), ["db-1", "db-2", "db-3", "web-1"]);
    shop.ok(&["scale", "--no-deps", "web=2"]);
    assert_eq!(shop.names(), ["db-1", "db-2", "db-3", "web-1", "web-2"]);
    shop.ok(&["scale", "web=3", "web=1"]);
    assert_eq!(shop.names(), ["db-1", "web-1"]);
    shop.ok(&["down"]);
    shop.ok(&["scale", "--no-deps", "web=1"]);
    assert_eq!(shop.names(), ["web-1"]);

    for (given, message) in [
        ("web", "invalid scale specifier: web"),
        (
            "web=x",
            "invalid scale specifier: can't parse replica value as int: web=x",
        ),
        ("nope=1", "no such service: nope"),
    ] {
        shop.fails(&["scale", given], message);
    }
    assert_ne!(shop.run(&["scale"]).0, 0);
}

#[test]
fn the_file_sets_the_number_of_containers() {
    let project = |web: &str, db: &str| {
        format!(
            "name: shop
services:
  web: {{image: fixture, network_mode: none, {web}}}
  db: {{image: fixture, network_mode: none, {db}}}
"
        )
    };
    let shop = Shop::new(&project("scale: 2", "deploy: {replicas: 2}"));
    let (config, _) = shop.ok(&["config"]);
    assert!(config.contains("scale: 2"), "{config}");
    assert!(config.contains("replicas: 2"), "{config}");
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.names(), ["db-1", "db-2", "web-1", "web-2"]);
    let ids = ["shop-web-1", "shop-db-1", "shop-db-2"].map(|name| shop.id(name));

    // Another number is no change of the containers that stay.
    shop.write(&project("scale: '1'", "scale: 3"));
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.names(), ["db-1", "db-2", "db-3", "web-1"]);
    let after = ["shop-web-1", "shop-db-1", "shop-db-2"].map(|name| shop.id(name));
    assert_eq!(after, ids);

    shop.write(&project("scale: 0", "deploy: {replicas: 0}"));
    shop.ok(&["up", "-d"]);
    assert!(shop.names().is_empty());
    shop.ok(&["start", "web"]);

    for (settings, message) in [
        (
            "scale: 2, deploy: {replicas: 3}",
            "can't set distinct values on 'scale' and 'deploy.replicas'",
        ),
        (
            "scale: 2, container_name: one",
            "can't set container_name and scale as container name must be unique",
        ),
        ("scale: -1", "scale: must be greater than or equal to 0"),
        (
            "deploy: {replicas: -1}",
            "deploy.replicas: must be greater than or equal to 0",
        ),
        ("scale: '${NONE:-x}'", "services.web.scale"),
    ] {
        shop.write(&project(settings, ""));
        shop.fails(&["config"], message);
    }
    shop.write(&project("scale: 2, deploy: {replicas: 2}", ""));
    shop.ok(&["config", "-q"]);

    shop.write(&project("container_name: one", ""));
    let message = "The \"web\" service is using the custom container name \"one\"";
    shop.fails(&["up", "-d", "--scale", "web=2"], message);
    shop.fails(&["scale", "web=2"], message);
    shop.ok(&["scale", "web=1"]);
    assert_eq!(shop.names(), ["one"]);
    shop.ok(&["scale", "web=0"]);
    assert!(shop.names().is_empty());
}

#[test]
fn a_changed_service_gets_new_containers_with_the_same_numbers() {
    let shop = Shop::new(PROJECT);
    shop.ok(&["up", "-d", "--scale", "web=3"]);
    shop.engine.ok(&["rm", "-f", "shop-web-1"]);
    let before = ["shop-web-2", "shop-web-3"].map(|name| (shop.id(name), shop.volume(name)));
    shop.write(&PROJECT.replace("[/anon]", "[/anon], hostname: name1"));
    shop.ok(&["up", "-d", "--scale", "web=2"]);
    assert_eq!(shop.names(), ["db-1", "web-2", "web-3"]);
    for (name, (id, volume)) in ["shop-web-2", "shop-web-3"].iter().zip(before) {
        assert_ne!(shop.id(name), id);
        assert_eq!(shop.volume(name), volume, "each keeps its own volume");
    }

    // Of two containers, the one that is still right stays.
    shop.write(&PROJECT.replace("[/anon]", "[/anon], hostname: name2"));
    shop.ok(&["up", "-d", "--no-recreate", "--scale", "web=3"]);
    assert_eq!(shop.names(), ["db-1", "web-2", "web-3", "web-4"]);
    let right = shop.id("shop-web-4");
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.names(), ["db-1", "web-4"]);
    assert_eq!(shop.id("shop-web-4"), right);
}

#[test]
fn a_project_of_an_older_bocker_keeps_its_containers() {
    let shop = Shop::new(PROJECT);
    shop.ok(&["up", "-d"]);
    let ids = ["shop-web-1", "shop-db-1"].map(|name| shop.id(name));
    // Before 0.39.0, containers had no labels of Compose.
    for name in ["shop-web-1", "shop-db-1"] {
        let path = shop
            .engine
            .path(&format!("store/containers/{name}/container.json"));
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["labels"] = Value::Object(Default::default());
        fs::write(path, record.to_string()).unwrap();
    }
    shop.ok(&["up", "-d"]);
    shop.ok(&["up", "-d", "--scale", "web=2"]);
    assert_eq!(shop.names(), ["db-1", "web-1", "web-2"]);
    assert_eq!(["shop-web-1", "shop-db-1"].map(|name| shop.id(name)), ids);
}

#[test]
fn index_chooses_one_container() {
    let shop = Shop::new(PROJECT);
    shop.ok(&["up", "-d", "--scale", "web=10"]);
    let file = shop.engine.path("note");
    fs::write(&file, "note").unwrap();
    let file = file.to_str().unwrap();
    let archive = shop.engine.path("archive.tar");
    let archive = archive.to_str().unwrap();

    shop.ok(&["exec", "web", "/bin/sh", "-c", "true"]);
    assert_eq!(shop.commanded(), ["shop-web-1"]);
    shop.ok(&["exec", "--index", "10", "web", "/bin/sh", "-c", "true"]);
    assert_eq!(shop.commanded(), ["shop-web-10"]);

    // Without a number, a file goes into all containers.
    let (_, messages) = shop.ok(&["cp", file, "web:/all"]);
    assert_eq!(messages.matches("Copied").count(), 10, "{messages}");
    let (_, messages) = shop.ok(&["cp", "--index", "2", file, "web:/one"]);
    assert_eq!(messages.matches("Copied").count(), 1, "{messages}");
    let (_, messages) = shop.ok(&["cp", "--index", "2", "web:/one", archive]);
    assert!(messages.contains("shop-web-2 Copied"), "{messages}");
    let (_, messages) = shop.ok(&["cp", "web:/all", archive]);
    assert!(messages.contains("shop-web-1 Copied"), "{messages}");

    let (_, messages) = shop.ok(&["export", "--index", "2", "-o", archive, "web"]);
    assert!(messages.contains("shop-web-2 Exporting"), "{messages}");
    let (_, messages) = shop.ok(&["commit", "--index", "2", "web", "copy:1"]);
    assert!(messages.contains("shop-web-2 Committed"), "{messages}");

    let none = "service \"web\" is not running container #11";
    for args in [
        &["exec", "--index", "11", "web", "true"][..],
        &["cp", "--index", "11", file, "web:/one"],
        &["export", "--index", "11", "-o", archive, "web"],
        &["commit", "--index", "11", "web", "copy:1"],
        &["attach", "--index", "11", "web"],
        &["port", "--index", "11", "web", "80"],
        &["logs", "--index", "11", "web"],
    ] {
        shop.fails(args, none);
    }

    // The first one that runs is taken, and a stopped one can't be.
    shop.engine.ok(&["stop", "shop-web-1"]);
    shop.ok(&["exec", "web", "/bin/sh", "-c", "true"]);
    assert_eq!(shop.commanded(), ["shop-web-2"]);
    let none = "service \"web\" is not running container #1";
    shop.fails(&["exec", "--index", "1", "web", "true"], none);
    shop.fails(&["port", "--index", "1", "web", "80"], none);
    shop.ok(&["logs", "--index", "1", "web"]);
}

#[test]
fn the_other_commands_are_about_all_containers_of_a_service() {
    let shop = Shop::new(PROJECT);
    shop.ok(&["up", "-d", "--scale", "web=2"]);
    let states = |state: &str| {
        [
            "shop-db-1 1 running".to_owned(),
            format!("shop-web-1 1 {state}"),
            format!("shop-web-2 2 {state}"),
        ]
    };
    for (command, state) in [
        ("pause", "paused"),
        ("unpause", "running"),
        ("stop", "exited"),
        ("start", "running"),
        ("restart", "running"),
        ("kill", "exited"),
    ] {
        shop.ok(&[command, "web"]);
        assert_eq!(shop.containers(), states(state), "{command}");
    }
    let (out, _) = shop.ok(&["rm", "-f", "web"]);
    assert!(
        out.contains("shop-web-1") && out.contains("shop-web-2"),
        "{out}"
    );
    assert_eq!(shop.names(), ["db-1"]);
    shop.ok(&["up", "-d", "--scale", "web=2"]);
    shop.ok(&["down", "web"]);
    assert_eq!(shop.names(), ["db-1"]);

    // A one-off command brings what it needs to the number of the file.
    shop.ok(&["scale", "db=2"]);
    shop.ok(&["run", "--rm", "web", "/bin/sh", "-c", "true"]);
    assert_eq!(shop.names(), ["db-1"]);
}

#[test]
fn a_service_waits_for_all_containers_of_another() {
    let shop = Shop::new("");
    let once = shop.engine.path("once");
    let project = |scale: u32| {
        format!(
            "name: shop
services:
  web: {{image: fixture, network_mode: none, depends_on: {{db: {{condition: service_completed_successfully}}}}}}
  db: {{image: fixture, network_mode: none, scale: {scale}, command: [/bin/sh, -c, 'mkdir {}']}}
",
            once.display()
        )
    };
    shop.write(&project(2));
    let message = "service \"db\" didn't complete successfully: exit 1";
    shop.fails(&["up", "-d"], message);
    fs::remove_dir(&once).unwrap();
    shop.ok(&["down"]);
    // There is nothing to wait for.
    shop.write(&project(0));
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.names(), ["web-1"]);
}

#[test]
fn a_service_shares_with_the_first_container_of_another() {
    let shop = Shop::new(
        "name: shop
services:
  web: {image: fixture, network_mode: none, volumes: [/anon]}
  user: {image: fixture, network_mode: none, volumes_from: [web]}
",
    );
    shop.ok(&["up", "-d", "--scale", "web=2"]);
    assert_eq!(shop.volume("shop-user-1"), shop.volume("shop-web-1"));
    shop.engine.ok(&["rm", "-f", "shop-user-1", "shop-web-1"]);
    shop.ok(&["up", "-d"]);
    assert_eq!(shop.names(), ["user-1", "web-2"]);
    assert_eq!(shop.volume("shop-user-1"), shop.volume("shop-web-2"));
}

#[test]
fn a_container_is_replaced_when_the_one_it_shares_with_is_gone() {
    let shop = Shop::new(
        "name: shop
services:
  web: {image: fixture, network_mode: none, pid: 'service:db'}
  db: {image: fixture, network_mode: none}
",
    );
    shop.ok(&["create", "--scale", "db=2"]);
    let first = shop.id("shop-web-1");
    shop.ok(&["create", "--scale", "db=2"]);
    assert_eq!(shop.id("shop-web-1"), first);
    shop.engine.ok(&["rm", "shop-db-1"]);
    shop.ok(&["create"]);
    assert_eq!(shop.names(), ["db-2", "web-1"]);
    let second = shop.id("shop-web-1");
    assert_ne!(second, first);
    shop.engine.ok(&["rm", "shop-db-2"]);
    shop.ok(&["create"]);
    assert_eq!(shop.names(), ["db-1", "web-1"]);
    assert_ne!(shop.id("shop-web-1"), second);
}

#[test]
fn an_attached_up_shows_every_container() {
    let shop = Shop::new(
        "name: shop
services:
  web: {image: fixture, network_mode: none, scale: 2, command: [/bin/sh, -c, 'echo hello; exit 3']}
  named: {image: fixture, network_mode: none, container_name: special, command: [/bin/sh, -c, 'echo hi']}
",
    );
    let (out, messages) = shop.ok(&["up"]);
    assert!(
        messages.contains("Attaching to special, web-1, web-2"),
        "{messages}"
    );
    for line in [
        "web-1    | hello",
        "web-2    | hello",
        "special  | hi",
        "web-1 exited with code 3",
        "web-2 exited with code 3",
    ] {
        assert!(out.contains(line), "{line}: {out}");
    }
}

//! What the commands of Compose print, and in which order they work.
//! `lifecycle/compose.rs` has the tests of `up`, `run` and `exec`.

mod stand_in;

use std::fs;

use stand_in::Engine;

const PROJECT: &str = r#"name: shop
services:
  web:
    image: fixture
    command: ["/bin/sh", "-c", "echo serving $$HOME"]
    environment: [MODE=fast]
    ports: ["127.0.0.1:0:80"]
    depends_on: [api]
  api:
    build: {context: context, dockerfile: Dockerfile}
    networks: {inner: {aliases: [backend]}}
    volumes: ["data:/data"]
    depends_on: [db]
  db: {image: fixture, network_mode: none, mem_limit: 64m}
  tools: {image: fixture, network_mode: none, profiles: [extra]}
networks: {inner: {internal: true}}
volumes: {data: }
"#;

fn engine() -> Engine {
    let engine = Engine::new();
    fs::write(engine.path("compose.yaml"), PROJECT).unwrap();
    engine
}

#[test]
fn config_prints_the_project_that_it_read() {
    let engine = engine();
    let folder = engine.path("").canonicalize().unwrap();
    let printed = engine.ok(&["compose", "config"]);
    assert_eq!(
        printed.replace(folder.to_str().unwrap(), "/project"),
        include_str!("compose_commands/config.yaml")
    );
}

#[test]
fn build_makes_the_images_of_the_services_with_a_build() {
    let engine = engine();
    let printed = engine.ok(&["compose", "build"]);
    let built: Vec<&str> = printed
        .lines()
        .filter(|line| line.starts_with("Built "))
        .collect();
    assert_eq!(built, ["Built shop-api:latest"]);
    engine.ok(&["image", "inspect", "shop-api"]);
}

#[test]
fn ps_logs_and_down_show_the_containers_of_the_project() {
    let engine = engine();
    engine.ok(&["network", "create", "other"]);
    engine.ok(&["run", "-d", "--name", "stranger", "fixture"]);
    // Services that share no network, because the stand-in has none.
    fs::write(
        engine.path("compose.yaml"),
        "name: shop\nservices:\n  \
         web: {image: fixture, network_mode: none, command: [/bin/sh, -c, echo serving], depends_on: [db]}\n  \
         db: {image: fixture, network_mode: none, volumes: [\"data:/data\"]}\n  \
         tools: {image: fixture, network_mode: none, profiles: [extra]}\n\
         volumes: {data: }\n",
    )
    .unwrap();
    assert_eq!(
        engine.ok(&["compose", "up", "-d"]),
        "shop-db-1\nshop-web-1\n"
    );
    engine.ok(&["wait", "shop-web-1"]);

    let format = "table {{.Name}} {{.Image}} {{.State}}";
    let printed = engine.ok(&["compose", "ps", "-a", "--format", format]);
    let rows: Vec<Vec<&str>> = printed
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(rows[0], ["NAME", "IMAGE", "STATE"]);
    assert_eq!(rows.len(), 3, "{printed}");
    assert!(rows.contains(&vec!["shop-db-1", "fixture", "running"]));
    assert!(rows.contains(&vec!["shop-web-1", "fixture", "exited"]));

    assert_eq!(engine.ok(&["compose", "logs"]), "web-1  | serving\n");
    assert_eq!(engine.ok(&["compose", "logs", "web"]), "web-1  | serving\n");
    // A service without a container shows nothing.
    assert_eq!(engine.ok(&["compose", "logs", "tools"]), "");
    let (status, error) = engine.error(&["compose", "logs", "nope"]);
    assert_eq!(status, 1);
    assert!(error.contains("no such service: nope"), "{error}");

    engine.ok(&["compose", "down"]);
    assert_eq!(
        engine.ok(&["ps", "-a", "--format", "{{.Names}}"]),
        "stranger\n"
    );
    assert_eq!(engine.ok(&["volume", "ls", "-q"]), "shop_data\n");
    engine.ok(&["compose", "down", "-v"]);
    assert_eq!(engine.ok(&["volume", "ls", "-q"]), "");
    assert!(engine.ok(&["network", "ls", "-q"]).lines().count() >= 1);
}

#[test]
fn a_service_must_be_in_the_project() {
    let engine = engine();
    for command in [
        &["up", "-d", "nope"][..],
        &["run", "nope"],
        &["stop", "nope"],
    ] {
        let (_, error) = engine.error(&[&["compose"], command].concat());
        assert!(error.contains("no such service: nope"), "{error}");
    }
    let (_, error) = engine.error(&["compose", "stop", "-t", "-5"]);
    assert!(error.contains("stop timeout must be -1 or nonnegative"));
    // `stop` sees every service, whatever its profiles.
    assert_eq!(engine.ok(&["compose", "stop", "tools"]), "");
}

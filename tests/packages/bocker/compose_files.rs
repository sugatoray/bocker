//! `compose cp`, `export`, `commit`, `attach` and `push`. The messages and
//! exit statuses are those of Docker Compose 5.8.1.

mod stand_in;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

use stand_in::Engine;

const PROJECT: &str = r#"name: shop
services:
  web: {image: fixture, network_mode: none, depends_on: [db]}
  db: {image: fixture, network_mode: none}
  tools: {image: fixture, network_mode: none, profiles: [extra]}
"#;

fn project(text: &str) -> Engine {
    let engine = Engine::new();
    fs::write(engine.path("compose.yaml"), text).unwrap();
    fs::write(engine.path("note"), "hello").unwrap();
    engine
}

/// Runs a command that must work, and returns its output and its messages.
fn said(engine: &Engine, args: &[&str]) -> (Vec<u8>, String) {
    texts(engine.run(args), args)
}

fn texts(result: Output, args: &[&str]) -> (Vec<u8>, String) {
    let messages = String::from_utf8(result.stderr).unwrap();
    assert!(result.status.success(), "{args:?}: {messages}");
    (result.stdout, messages)
}

fn refused(engine: &Engine, args: &[&str], message: &str) {
    let (status, error) = engine.error(args);
    assert_eq!(status, 1, "{args:?}: {error}");
    assert!(error.contains(message), "{args:?}: {error}");
}

fn with_input(mut command: Command, input: &[u8]) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn read(engine: &Engine, container: &str, path: &str) -> String {
    let out = engine.path("read-back");
    engine.ok(&["cp", &format!("{container}:{path}"), out.to_str().unwrap()]);
    fs::read_to_string(out).unwrap()
}

/// The name of a new one-off container of `web` that keeps running.
fn one_off(engine: &Engine) -> String {
    let printed = engine.ok(&["compose", "run", "--no-deps", "-d", "web"]);
    printed.trim().to_owned()
}

fn names(archive: &[u8]) -> Vec<String> {
    tar::Archive::new(archive)
        .entries()
        .unwrap()
        .map(|entry| entry.unwrap().path().unwrap().display().to_string())
        .collect()
}

#[test]
fn cp_copies_in_both_directions() {
    let engine = project(PROJECT);
    engine.ok(&["compose", "up", "-d"]);
    let (output, messages) = said(&engine, &["compose", "cp", "note", "web:/note"]);
    assert!(output.is_empty());
    assert_eq!(
        messages,
        "shop-web-1 Copying note to shop-web-1:/note\n\
         shop-web-1 Copied note to shop-web-1:/note\n"
    );
    assert_eq!(read(&engine, "shop-web-1", "/note"), "hello");

    // A stopped container will do, and a path starts from its root folder.
    engine.ok(&["compose", "stop", "web"]);
    let (_, messages) = said(&engine, &["compose", "cp", "web:note", "./a:b"]);
    assert_eq!(
        messages,
        "shop-web-1 Copying shop-web-1:note to ./a:b\n\
         shop-web-1 Copied shop-web-1:note to ./a:b\n"
    );
    assert_eq!(fs::read_to_string(engine.path("a:b")).unwrap(), "hello");
    refused(&engine, &["compose", "cp", "web:/nope", "out"], "/nope");
}

#[test]
fn cp_reads_and_writes_archives() {
    let engine = project(PROJECT);
    engine.ok(&["compose", "up", "-d"]);
    engine.ok(&["compose", "cp", "note", "web:/note"]);
    let (archive, messages) = said(&engine, &["compose", "cp", "web:/note", "-"]);
    assert_eq!(names(&archive), ["note"]);
    assert!(
        messages.starts_with("shop-web-1 Copying shop-web-1:/note to -\n"),
        "{messages}"
    );

    let args = ["compose", "cp", "-", "db:/"];
    texts(with_input(engine.command(&args), &archive), &args);
    assert_eq!(read(&engine, "shop-db-1", "/note"), "hello");

    // There is one input, so it can't fill several containers.
    let (own, other) = ("shop-web-1", one_off(&engine));
    let result = with_input(
        engine.command(&["compose", "cp", "--all", "-", "web:/"]),
        &archive,
    );
    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains(own) && error.contains(&other), "{error}");
}

#[test]
fn cp_takes_one_service_and_one_other_path() {
    let engine = project(PROJECT);
    let between = "copying between services is not supported";
    let direction = "unknown copy direction";
    refused(&engine, &["compose", "cp", "web:/a", "nope:/b"], between);
    refused(&engine, &["compose", "cp", "note", "web"], direction);
    refused(&engine, &["compose", "cp", "-", "-"], direction);
    refused(&engine, &["compose", "cp", "note", ":/x"], direction);
    refused(
        &engine,
        &["compose", "cp", "", "web:/x"],
        "source can not be empty",
    );
    for service in ["web", "nope"] {
        refused(
            &engine,
            &["compose", "cp", "note", &format!("{service}:/x")],
            &format!("no container found for service \"{service}\""),
        );
    }
    engine.ok(&["compose", "up", "-d"]);
    refused(
        &engine,
        &["compose", "cp", "note", "web:"],
        "path cannot be empty",
    );
}

#[test]
fn cp_leaves_one_off_containers_out_unless_asked() {
    let engine = project(PROJECT);
    let first = one_off(&engine);
    refused(
        &engine,
        &["compose", "cp", "note", "web:/note"],
        "no container found for service \"web\"",
    );
    engine.ok(&["compose", "up", "-d"]);
    let last = one_off(&engine);
    engine.ok(&["compose", "cp", "--all", "note", "web:/note"]);
    for container in ["shop-web-1", &first, &last] {
        assert_eq!(read(&engine, container, "/note"), "hello");
    }
    // It reads from the newest one.
    let (_, messages) = said(&engine, &["compose", "cp", "--all", "web:/note", "out"]);
    assert!(messages.contains(&format!("{last}:/note")), "{messages}");
}

#[test]
fn export_writes_the_files_of_a_running_container() {
    let engine = project(PROJECT);
    refused(
        &engine,
        &["compose", "export", "nope"],
        "service \"nope\" is not running",
    );
    engine.ok(&["compose", "up", "-d"]);
    let (archive, messages) = said(&engine, &["compose", "export", "web"]);
    assert!(names(&archive).contains(&"payload".to_owned()));
    assert_eq!(messages, "shop-web-1 Exporting\n");
    let (output, _) = said(&engine, &["compose", "export", "-o", "web.tar", "web"]);
    assert!(output.is_empty());
    assert_eq!(
        names(&fs::read(engine.path("web.tar")).unwrap()),
        names(&archive)
    );
    refused(
        &engine,
        &["compose", "export", "-o", "nodir/web.tar", "web"],
        "nodir",
    );

    engine.ok(&["compose", "stop", "web"]);
    refused(
        &engine,
        &["compose", "export", "web"],
        "service \"web\" is not running",
    );
    // A running one-off container takes its place.
    let other = one_off(&engine);
    let (_, messages) = said(&engine, &["compose", "export", "web"]);
    assert_eq!(messages, format!("{other} Exporting\n"));
}

#[test]
fn commit_makes_an_image_of_a_running_container() {
    let engine = project(PROJECT);
    refused(
        &engine,
        &["compose", "commit", "web", "snapshot"],
        "service \"web\" is not running",
    );
    engine.ok(&["compose", "up", "-d"]);
    one_off(&engine);
    engine.ok(&["compose", "cp", "note", "web:/note"]);
    let args = [
        "compose",
        "commit",
        "--pause=false",
        "-a",
        "Ada",
        "-m",
        "notes",
        "-c",
        "ENV NOTE=yes",
        "web",
        "snapshot:1",
    ];
    let (output, messages) = said(&engine, &args);
    assert!(output.is_empty());
    let id = engine.ok(&["image", "inspect", "-f", "{{.Id}}", "snapshot:1"]);
    assert_eq!(
        messages,
        format!(
            "shop-web-1 Committing\nshop-web-1 Committed as {}\n",
            id.trim()
        )
    );
    let format = "{{.Author}} {{.Config.Env}}";
    let printed = engine.ok(&["image", "inspect", "-f", format, "snapshot:1"]);
    assert!(
        printed.starts_with("Ada ") && printed.contains("NOTE=yes"),
        "{printed}"
    );
    engine.ok(&["create", "--name", "copy", "snapshot:1"]);
    assert_eq!(read(&engine, "copy", "/note"), "hello");

    // `-p` pauses here, and the project's name keeps its long form.
    let args = ["compose", "commit", "--project-name", "other", "web"];
    refused(&engine, &args, "service \"web\" is not running");
    // The image's name is optional, but it must be a valid one.
    engine.ok(&["compose", "commit", "--pause=false", "web"]);
    refused(
        &engine,
        &["compose", "commit", "--pause=false", "web", "BAD:1"],
        "BAD",
    );
}

#[test]
fn attach_shows_the_output_and_returns_the_exit_status() {
    let engine = project(
        "name: shop\nservices:\n  web:\n    image: fixture\n    network_mode: none\n    \
         command: [/bin/sh, -c, \"echo early; until [ -e \\\"$$GATE\\\" ]; do /bin/sleep 0.05; done; echo late; exit 5\"]\n    \
         environment: [GATE]\n",
    );
    refused(
        &engine,
        &["compose", "attach", "web"],
        "service \"web\" is not running",
    );
    let gate = engine.path("gate");
    let mut up = engine.command(&["compose", "up", "-d"]);
    texts(up.env("GATE", &gate).output().unwrap(), &["up"]);
    let started = Instant::now();
    while engine.ok(&["logs", "shop-web-1"]).is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    refused(
        &engine,
        &["compose", "attach", "--detach-keys", "bad", "web"],
        "bad",
    );
    let attach = |args: &[&str]| {
        engine
            .command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let clients = [
        attach(&["compose", "attach", "--no-stdin", "web"]),
        // The plain command returns it too.
        attach(&["attach", "--no-stdin", "shop-web-1"]),
    ];
    std::thread::sleep(Duration::from_millis(500));
    fs::write(gate, "").unwrap();
    for client in clients {
        let result = client.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(5), "{result:?}");
        assert_eq!(result.stdout, b"late\n");
    }
}

struct Registry {
    child: Child,
    host: String,
}

impl Registry {
    fn start(engine: &Engine) -> Self {
        let user = ["registry", "user", "add", "builder", "--password-stdin"];
        texts(with_input(engine.command(&user), b"secret\n"), &user);
        let mut child = engine
            .command(&["registry", "serve"])
            .env("BOCKER_REGISTRY_PORT", "0")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let url = line.split_whitespace().last().unwrap();
        let host = url.trim_start_matches("http://").trim_matches('/');
        let registry = Self {
            child,
            host: host.to_owned(),
        };
        let login = [
            "login",
            host,
            "-u",
            "builder",
            "--password-stdin",
            "--insecure-registry",
        ];
        texts(
            with_input(registry.client(engine, &login), b"secret\n"),
            &login,
        );
        registry
    }

    /// A command with its logins in its own file.
    fn client(&self, engine: &Engine, args: &[&str]) -> Command {
        let mut command = engine.command(args);
        command
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .env("DOCKER_CONFIG", engine.path("no-docker-config"));
        command
    }

    fn push(&self, engine: &Engine, args: &[&str]) -> (Option<i32>, String) {
        let args = [&["compose", "push", "--insecure-registry"], args].concat();
        let result = self.client(engine, &args).output().unwrap();
        assert!(result.stdout.is_empty(), "{result:?}");
        (
            result.status.code(),
            String::from_utf8(result.stderr).unwrap(),
        )
    }

    /// The registry's own list, because each request costs a password check.
    fn has(&self, engine: &Engine, name: &str) -> bool {
        let path = engine.path("store/registry/index.json");
        let index: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        index["repositories"][name]["tags"]["1"].is_object()
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn push_publishes_the_images_that_the_project_builds() {
    let engine = project("");
    let registry = Registry::start(&engine);
    let host = &registry.host;
    let service = |name: &str, more: &str| {
        format!(
            "  {name}: {{image: \"{host}/{name}:1\", build: context, network_mode: none{more}}}\n"
        )
    };
    let text = [
        "name: shop\nservices:\n".to_owned(),
        service("web", ", depends_on: [db]"),
        service("db", ""),
        service("tools", ", profiles: [extra]"),
        "  plain: {image: fixture, network_mode: none}\n".into(),
        "  built: {build: context, network_mode: none}\n".into(),
    ]
    .concat();
    fs::write(engine.path("compose.yaml"), text).unwrap();
    let pushed = |name: &str| format!("{host}/{name}:1 Pushing\n{host}/{name}:1 Pushed\n");

    // None of the images is there yet.
    let (status, error) = registry.push(&engine, &["web"]);
    assert_eq!(status, Some(1), "{error}");
    assert!(!error.contains("Pushed"), "{error}");
    assert_eq!(
        registry.push(&engine, &["--ignore-missing", "web"]),
        (Some(0), format!("{host}/web:1 Skipped No local image\n"))
    );
    let (status, error) = registry.push(&engine, &["--ignore-push-failures", "web"]);
    assert_eq!(status, Some(0), "{error}");
    assert!(error.contains("web:1"), "{error}");

    engine.ok(&["compose", "--profile", "extra", "build"]);
    assert_eq!(
        registry.push(&engine, &["web", "web"]),
        (Some(0), pushed("web"))
    );
    assert!(registry.has(&engine, "web"));
    assert!(!registry.has(&engine, "db"));
    assert_eq!(
        registry.push(&engine, &["-q", "--include-deps", "web"]),
        (Some(0), pushed("db") + &pushed("web"))
    );
    assert!(registry.has(&engine, "db"));

    // Services without an image name or a build have nothing to publish.
    let (status, messages) = registry.push(&engine, &[]);
    assert_eq!(status, Some(0), "{messages}");
    assert!(messages.contains("plain Skipped\n"), "{messages}");
    assert!(messages.contains("built Skipped\n"), "{messages}");
    assert!(!messages.contains("tools"), "{messages}");
    assert_eq!(
        registry.push(&engine, &["tools"]),
        (Some(0), pushed("tools"))
    );

    let (status, error) = registry.push(&engine, &["nope"]);
    assert_eq!(status, Some(1));
    assert!(error.contains("no such service: nope"), "{error}");
}

#[test]
fn the_name_of_the_project_is_enough_for_its_containers() {
    let engine = project(PROJECT);
    engine.ok(&["compose", "up", "-d"]);
    fs::remove_file(engine.path("compose.yaml")).unwrap();
    let (_, messages) = said(
        &engine,
        &["compose", "-p", "shop", "cp", "note", "web:/note"],
    );
    assert!(messages.contains("Copied note"), "{messages}");
    assert_eq!(read(&engine, "shop-web-1", "/note"), "hello");
    let (archive, _) = said(&engine, &["compose", "-p", "shop", "export", "web"]);
    assert!(!archive.is_empty());
    said(&engine, &["compose", "-p", "shop", "commit", "db", "kept"]);
    engine.ok(&["image", "inspect", "kept"]);
}

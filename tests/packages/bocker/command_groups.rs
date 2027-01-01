//! The forms of commands below `container` and `image`, and `-v`.

mod stand_in;

use stand_in::Engine;

#[test]
fn container_create_run_exec_logs_and_port_work_as_the_short_forms_do() {
    let engine = Engine::new();
    let made = engine.ok(&["container", "create", "--name", "made", "fixture"]);
    assert_eq!(engine.ok(&["inspect", "-f", "{{.Id}}", "made"]), made);
    let status = engine
        .run(&[
            "container",
            "run",
            "--rm",
            "fixture",
            "/bin/sh",
            "-c",
            "exit 7",
        ])
        .status;
    assert_eq!(status.code(), Some(7));
    let talker = engine.ok(&[
        "container",
        "run",
        "-d",
        "--name",
        "talker",
        "fixture",
        "/bin/sh",
        "-c",
        "echo said",
    ]);
    assert_eq!(engine.ok(&["inspect", "-f", "{{.Id}}", "talker"]), talker);
    engine.ok(&["wait", "talker"]);
    assert_eq!(engine.ok(&["container", "logs", "talker"]), "said\n");

    engine.start("box");
    let status = engine
        .run(&["container", "exec", "box", "/bin/sh", "-c", "exit 4"])
        .status;
    assert_eq!(status.code(), Some(4));
    assert_eq!(engine.ok(&["container", "port", "box"]), "");
    let long = engine.error(&["container", "port", "box", "80"]);
    assert_eq!(long, engine.error(&["port", "box", "80"]));
    assert!(long.1.contains("80/tcp"), "{}", long.1);
}

#[test]
fn image_build_and_load_work_as_the_short_forms_do() {
    let engine = Engine::new();
    let context = engine.context();
    engine.ok(&["image", "build", "-t", "again", context.to_str().unwrap()]);
    let archive = engine.path("again.tar");
    let archive = archive.to_str().unwrap();
    engine.ok(&["save", "-o", archive, "again"]);
    engine.ok(&["rmi", "again"]);
    let loaded = engine.ok(&["image", "load", "-i", archive]);
    assert!(
        loaded.starts_with("Loaded image: ") && loaded.contains("again"),
        "{loaded}"
    );
    assert!(engine.ok(&["images"]).contains("again"));
}

#[test]
fn short_v_prints_the_version() {
    let engine = Engine::new();
    let version = engine.ok(&["--version"]);
    assert_eq!(version, format!("bocker {}\n", env!("CARGO_PKG_VERSION")));
    assert_eq!(engine.ok(&["-v"]), version);
    // Bocker's own form from before.
    assert_eq!(engine.ok(&["-V"]), version);

    // A client prints its own version, and doesn't ask the VM.
    for option in ["--version", "-v", "-V"] {
        let result = engine
            .command(&[option])
            .env("BOCKER_HOST", "unix:///no/such/agent")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&result.stdout), version, "{option}");
    }
}

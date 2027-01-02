//! `--wait` and `--wait-timeout` of `compose up` and `start`. The expected results are those
//! of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use stand_in::Engine;

/// A project with these services, all of the image `fixture`.
fn project(services: &[(&str, &str)]) -> Engine {
    let engine = Engine::new();
    write(&engine, services);
    engine
}

fn write(engine: &Engine, services: &[(&str, &str)]) {
    let mut text = "name: shop\nservices:\n".to_owned();
    for (name, settings) in services {
        text += &format!("  {name}: {{image: fixture, network_mode: none, {settings}}}\n");
    }
    fs::write(engine.path("compose.yaml"), text).unwrap();
}

/// The exit status and messages of a command.
fn compose(engine: &Engine, args: &[&str]) -> (i32, String) {
    let output = engine.run(&[&["compose"], args].concat());
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn running(engine: &Engine) -> String {
    engine.ok(&["compose", "ps", "--format", "{{.Name}}"])
}

/// A health check that works from the second time on.
fn second_time(engine: &Engine) -> String {
    let file = engine.path("seen");
    let file = file.display();
    format!(
        "healthcheck: {{test: [CMD, /bin/sh, -c, 'test -e {file} || {{ echo > {file}; exit 1; }}'], interval: 300ms, retries: 20}}"
    )
}

const SICK: &str = "healthcheck: {test: [CMD, /bin/sh, -c, 'exit 1'], interval: 200ms, retries: 2}";
const SLOW: &str =
    "healthcheck: {test: [CMD, /bin/sh, -c, 'exit 1'], interval: 200ms, retries: 1000}";

#[test]
fn up_waits_until_all_containers_run_or_are_healthy() {
    let engine = project(&[]);
    let check = second_time(&engine);
    write(
        &engine,
        &[("web", "depends_on: [db], scale: 2"), ("db", &check)],
    );
    // It implies -d. Dependencies and every number count.
    let (code, messages) = compose(&engine, &["up", "--wait", "web"]);
    assert_eq!(code, 0, "{messages}");
    for name in ["shop-db-1", "shop-web-1", "shop-web-2"] {
        let healthy = format!("Container {name} Healthy");
        assert!(messages.contains(&healthy), "{messages}");
    }
    let health = [
        "container",
        "inspect",
        "-f",
        "{{.State.Health.Status}}",
        "shop-db-1",
    ];
    assert_eq!(engine.ok(&health), "healthy\n");
    // They already are, and 0 is no limit.
    for more in [
        &["-d"][..],
        &["--wait-timeout", "0"],
        &["--wait-timeout", "9"],
    ] {
        let (code, messages) = compose(&engine, &[&["up", "--wait"], more].concat());
        assert_eq!(code, 0, "{messages}");
    }
}

#[test]
fn up_fails_and_leaves_the_containers_if_one_is_not_healthy() {
    let engine = project(&[("web", ""), ("db", SICK)]);
    let (code, messages) = compose(&engine, &["up", "--wait"]);
    assert_eq!(code, 1, "{messages}");
    assert!(
        messages.contains("bocker: container shop-db-1 is unhealthy"),
        "{messages}"
    );
    assert_eq!(running(&engine), "shop-db-1\nshop-web-1\n");
    engine.ok(&["compose", "down"]);

    write(&engine, &[("web", ""), ("db", SLOW)]);
    let (code, messages) = compose(&engine, &["up", "--wait", "--wait-timeout", "1"]);
    assert_eq!(code, 1, "{messages}");
    assert!(
        messages.contains("application not healthy after 1s"),
        "{messages}"
    );
    assert_eq!(running(&engine), "shop-db-1\nshop-web-1\n");
}

#[test]
fn a_container_that_ends_is_a_failure_unless_a_service_waits_for_its_end() {
    let job = "command: [/bin/sh, -c, 'exit 0']";
    let engine = project(&[("web", ""), ("job", job)]);
    let (code, messages) = compose(&engine, &["up", "--wait"]);
    assert_eq!(code, 1, "{messages}");
    assert!(
        messages.contains("container shop-job-1 exited (0)"),
        "{messages}"
    );
    engine.ok(&["compose", "down"]);

    let after = "depends_on: {job: {condition: service_completed_successfully}}";
    write(&engine, &[("web", after), ("job", job)]);
    let (code, messages) = compose(&engine, &["up", "--wait"]);
    assert_eq!(code, 0, "{messages}");
    assert!(
        messages.contains("Container shop-job-1 Exited"),
        "{messages}"
    );
}

#[test]
fn wait_refuses_what_needs_an_attached_up() {
    let engine = project(&[("web", "")]);
    for other in [
        &["--abort-on-container-exit"][..],
        &["--abort-on-container-failure"],
        &["--exit-code-from", "web"],
        &["--attach", "web"],
        &["--attach-dependencies"],
    ] {
        let (code, messages) = compose(&engine, &[&["up", "--wait"], other].concat());
        assert_eq!(code, 1, "{messages}");
        assert!(messages.contains("--wait"), "{messages}");
    }
    let (code, messages) = compose(&engine, &["up", "--wait", "--wait-timeout", "-1"]);
    assert_eq!(code, 1);
    assert!(
        messages.contains("--wait-timeout must be a non-negative integer"),
        "{messages}"
    );
    assert_eq!(running(&engine), "");
    let (code, messages) = compose(&engine, &["--dry-run", "up", "--wait"]);
    assert_eq!(code, 0, "{messages}");
    assert!(
        messages.ends_with("Container shop-web-1 Started\nContainer shop-web-1 Healthy\n"),
        "{messages}"
    );
    assert_eq!(running(&engine), "");
}

#[test]
fn start_waits_too() {
    let engine = project(&[]);
    let check = second_time(&engine);
    let services = [("web", "depends_on: [db]"), ("db", &check), ("other", SICK)];
    write(&engine, &services);
    let start = |more: &[&str]| compose(&engine, &[&["start", "--wait"], more].concat());
    let (code, messages) = start(&["web"]);
    assert_eq!(code, 1);
    assert!(messages.contains("has no container to start"), "{messages}");

    engine.ok(&["compose", "create"]);
    // The services that the named ones depend on count, and no others do.
    for timeout in ["30", "0", "-1"] {
        let (code, messages) = start(&["--wait-timeout", timeout, "web"]);
        assert_eq!(code, 0, "{messages}");
        for name in ["shop-db-1", "shop-web-1"] {
            let healthy = format!("Container {name} Healthy");
            assert!(messages.contains(&healthy), "{messages}");
        }
    }
    assert_eq!(running(&engine), "shop-db-1\nshop-web-1\n");
    let (code, messages) = start(&[]);
    assert_eq!(code, 1, "{messages}");
    assert!(
        messages.contains("container shop-other-1 is unhealthy"),
        "{messages}"
    );
    engine.ok(&["compose", "down"]);

    write(&engine, &[("web", SLOW)]);
    engine.ok(&["compose", "create"]);
    let (code, messages) = compose(&engine, &["--dry-run", "start", "--wait"]);
    assert_eq!(code, 0, "{messages}");
    assert!(
        messages.ends_with("Container shop-web-1 Started\nContainer shop-web-1 Healthy\n"),
        "{messages}"
    );
    assert_eq!(running(&engine), "");
    let (code, messages) = start(&["--wait-timeout", "1"]);
    assert_eq!(code, 1, "{messages}");
    assert!(
        messages.contains("application not healthy after 1s"),
        "{messages}"
    );
    assert_eq!(running(&engine), "shop-web-1\n");
}

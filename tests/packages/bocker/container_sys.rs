//! `/sys` in a container. `runtime.sh` reads it with the real runtime.

mod stand_in;

use std::{fs, path::Path, process::Command};

use serde_json::Value;
use stand_in::Engine;

fn mounts(engine: &Engine, name: &str, options: &[&str]) -> Vec<Value> {
    engine.ok(&[&["create", "--name", name], options, &["fixture"]].concat());
    let path = engine
        .path("store/containers")
        .join(name)
        .join("config.json");
    let spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let all = spec["mounts"].as_array().unwrap();
    all.iter()
        .filter(|mount| mount["destination"].as_str().unwrap().starts_with("/sys"))
        .cloned()
        .collect()
}

fn has(mount: &Value, option: &str) -> bool {
    let options = mount["options"].as_array().unwrap();
    options.iter().any(|given| given == option)
}

/// Whether the kernel of this computer lets a user mount it.
fn allowed() -> bool {
    Command::new("unshare")
        .args(["--user", "--map-root-user", "--mount", "--net"])
        .args([
            "mount",
            "-t",
            "sysfs",
            "-o",
            "ro,nosuid,nodev,noexec",
            "sysfs",
            "/sys",
        ])
        .output()
        .is_ok_and(|result| result.status.success())
}

fn cgroups() -> bool {
    Path::new("/sys/fs/cgroup/cgroup.controllers").exists()
}

#[test]
fn a_container_has_a_read_only_sys_where_the_kernel_allows_it() {
    let engine = Engine::new();
    let all = mounts(&engine, "plain", &[]);
    if !allowed() {
        // The container still starts, without it.
        assert!(all.is_empty(), "{all:?}");
        return;
    }
    assert_eq!(
        (&all[0]["destination"], &all[0]["type"]),
        (&"/sys".into(), &"sysfs".into())
    );
    assert_eq!(all.len(), 1 + usize::from(cgroups()));
    if let Some(cgroup) = all.get(1) {
        assert_eq!(cgroup["destination"], "/sys/fs/cgroup");
        assert_eq!(cgroup["type"], "cgroup");
    }
    assert!(
        all.iter()
            .all(|mount| has(mount, "ro") && has(mount, "nosuid"))
    );

    let all = mounts(&engine, "trusted", &["--privileged"]);
    assert!(all.iter().all(|mount| has(mount, "rw")));
}

#[test]
fn with_the_network_of_the_host_it_is_that_of_the_host() {
    let engine = Engine::new();
    let all = mounts(&engine, "open", &["--network", "host"]);
    assert_eq!(
        (&all[0]["type"], &all[0]["source"]),
        (&"bind".into(), &"/sys".into())
    );
    assert!(has(&all[0], "rbind") && has(&all[0], "ro"));
    // The cgroups of the host, which could be written to, are covered.
    assert_eq!(all.len(), 1 + usize::from(cgroups()));
}

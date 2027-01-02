//! `--device`, `--volumes-from` and `--volume-driver` of `run` and `create`.
//! `runtime.sh` tries them with the real runtime.

mod stand_in;

use std::{fs, os::unix::fs::symlink};

use serde_json::{Value, json};
use stand_in::Engine;

fn create(engine: &Engine, name: &str, options: &[&str]) {
    engine.ok(&[&["create", "--name", name], options, &["fixture"]].concat());
}

fn mounts(engine: &Engine, name: &str) -> Vec<Value> {
    let path = engine
        .path("store/containers")
        .join(name)
        .join("config.json");
    let spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    spec["mounts"].as_array().unwrap().clone()
}

fn mount(engine: &Engine, name: &str, target: &str) -> Value {
    let mut all = mounts(engine, name).into_iter();
    all.find(|mount| mount["destination"] == target)
        .unwrap_or_else(|| panic!("{name} has nothing at {target}"))
}

fn inspect(engine: &Engine, name: &str, field: &str) -> Value {
    let template = format!("{{{{json .{field}}}}}");
    serde_json::from_str(&engine.ok(&["inspect", "-f", &template, name])).unwrap()
}

/// `SOURCE TARGET RW` of each mount, by target.
fn recorded(engine: &Engine, name: &str) -> Vec<(String, String, bool)> {
    let all = inspect(engine, name, "Mounts");
    let text = |mount: &Value, key: &str| mount[key].as_str().unwrap().to_owned();
    let mut all: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                text(m, "Destination"),
                text(m, "Source"),
                m["RW"].as_bool().unwrap(),
            )
        })
        .collect();
    all.sort();
    all
}

#[test]
fn a_device_of_the_host_is_bound_into_the_container() {
    let engine = Engine::new();
    create(
        &engine,
        "one",
        &[
            "--device",
            "/dev/null:/dev/more/null",
            "--device=/dev/zero:rw",
        ],
    );
    let null = mount(&engine, "one", "/dev/more/null");
    assert_eq!(
        (&null["type"], &null["source"]),
        (&json!("bind"), &json!("/dev/null"))
    );
    // With `nodev`, nobody could open it.
    assert_eq!(null["options"], json!(["bind", "nosuid", "noexec", "rw"]));
    assert_eq!(mount(&engine, "one", "/dev/zero")["source"], "/dev/zero");
    assert_eq!(
        inspect(&engine, "one", "HostConfig.Devices"),
        json!([
            {"PathOnHost": "/dev/null", "PathInContainer": "/dev/more/null", "CgroupPermissions": "rwm"},
            {"PathOnHost": "/dev/zero", "PathInContainer": "/dev/zero", "CgroupPermissions": "rw"},
        ])
    );
    create(&engine, "none", &[]);
    assert_eq!(inspect(&engine, "none", "HostConfig.Devices"), json!([]));
}

#[test]
fn a_folder_brings_all_its_devices() {
    let engine = Engine::new();
    let folder = engine.path("devices");
    fs::create_dir_all(folder.join("inner")).unwrap();
    fs::write(folder.join("file"), "").unwrap();
    symlink("/dev/null", folder.join("a")).unwrap();
    symlink("/dev/zero", folder.join("inner/b")).unwrap();
    create(
        &engine,
        "all",
        &["--device", &format!("{}:/dev/set", folder.display())],
    );
    assert!(
        mount(&engine, "all", "/dev/set/a")["source"]
            .as_str()
            .unwrap()
            .ends_with("/a")
    );
    mount(&engine, "all", "/dev/set/inner/b");
    assert!(
        mounts(&engine, "all")
            .iter()
            .all(|m| m["destination"] != "/dev/set/file")
    );
}

#[test]
fn what_is_no_device_is_refused_with_the_reason() {
    let engine = Engine::new();
    let file = engine.path("context/payload");
    for (device, reason) in [
        ("", "no path"),
        ("/dev/null:x", "not an absolute path"),
        ("/dev/null:/dev/x:q", "permissions"),
        ("/dev/null:/dev/x:rw:z", "HOST[:CONTAINER]"),
        ("/dev/null:/dev/x:r", "without root"),
        ("/dev/null:/proc/x", "outside /proc"),
        ("/dev/null:/dev/../x", "invalid device path"),
        ("/dev/bocker-has-no-such", "No such file"),
        ("vendor.com/class=name", "path of a device"),
        (file.to_str().unwrap(), "not a device"),
    ] {
        let (status, error) = engine.error(&["run", "--device", device, "fixture"]);
        assert_eq!(status, 125, "{device}");
        assert!(error.contains(reason), "{device}: {error}");
    }
    assert_eq!(engine.ok(&["ps", "-aq"]), "");
}

#[test]
fn volumes_of_another_container_are_shared() {
    let engine = Engine::new();
    let host = engine.path("context").canonicalize().unwrap();
    let bind = format!("{}:/host", host.display());
    create(
        &engine,
        "gives",
        &[
            "-v",
            "/data",
            "-v",
            "named:/named:ro",
            "-v",
            &bind,
            "--tmpfs",
            "/tmp",
        ],
    );
    let given = recorded(&engine, "gives");

    create(&engine, "takes", &["--volumes-from", "gives"]);
    let taken = recorded(&engine, "takes");
    // All but the tmpfs, and what is read-only stays so.
    let volumes: Vec<_> = given
        .iter()
        .filter(|mount| mount.0 != "/tmp")
        .cloned()
        .collect();
    assert_eq!(taken, volumes);
    assert!(!taken.iter().find(|mount| mount.0 == "/named").unwrap().2);
    assert_eq!(
        inspect(&engine, "takes", "HostConfig.VolumesFrom"),
        json!(["gives"])
    );

    create(&engine, "reads", &["--volumes-from", "gives:ro"]);
    assert!(recorded(&engine, "reads").iter().all(|mount| !mount.2));

    // An anonymous volume stays for as long as a container has it.
    let anonymous = || engine.ok(&["volume", "ls", "-q"]).lines().count() - 1;
    engine.ok(&["rm", "-v", "gives", "reads"]);
    assert_eq!(anonymous(), 1);
    engine.ok(&["rm", "-v", "takes"]);
    assert_eq!(anonymous(), 0);
}

#[test]
fn a_mount_of_its_own_and_the_last_container_win() {
    let engine = Engine::new();
    create(&engine, "first", &["-v", "one:/data", "-v", "both:/other"]);
    create(&engine, "second", &["-v", "two:/data"]);
    let source = |name: &str, target: &str| {
        let all = recorded(&engine, name);
        all.iter()
            .find(|mount| mount.0 == target)
            .unwrap()
            .1
            .clone()
    };
    create(
        &engine,
        "last",
        &["--volumes-from", "first", "--volumes-from", "second"],
    );
    assert!(source("last", "/data").ends_with("/two/_data"));
    assert!(source("last", "/other").ends_with("/both/_data"));
    create(
        &engine,
        "own",
        &[
            "--volumes-from=first",
            "-v",
            "three:/data",
            "-v",
            "four:/other/in",
        ],
    );
    assert!(source("own", "/data").ends_with("/three/_data"));
    // The folder is mounted before the one in it.
    let all = mounts(&engine, "own");
    let place = |target: &str| all.iter().position(|m| m["destination"] == target).unwrap();
    assert!(place("/other") < place("/other/in"));
}

#[test]
fn wrong_containers_and_drivers_are_refused() {
    let engine = Engine::new();
    create(&engine, "gives", &["-v", "/data"]);
    for (option, value, reason) in [
        ("--volumes-from", "nobody", "nobody"),
        ("--volumes-from", "", "needs a container"),
        ("--volumes-from", "gives:zz", "invalid mode"),
        ("--volume-driver", "nfs", "only local"),
    ] {
        let (status, error) = engine.error(&["run", option, value, "fixture"]);
        assert_eq!(status, 125, "{option} {value}");
        assert!(error.contains(reason), "{error}");
    }
    create(
        &engine,
        "driven",
        &["--volume-driver", "local", "-v", "/data"],
    );
    assert_eq!(
        inspect(&engine, "driven", "HostConfig.VolumeDriver"),
        "local"
    );
}

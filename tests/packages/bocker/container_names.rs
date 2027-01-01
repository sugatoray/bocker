//! What a new container is called: the ID that `run -d` and `create` print,
//! names of two words, and what a container finds out about itself.

mod stand_in;

use std::{collections::BTreeSet, fs};

use serde_json::{Value, json};
use stand_in::Engine;

fn inspect(engine: &Engine, name: &str) -> Value {
    let text = engine.ok(&["inspect", name]);
    serde_json::from_str::<Value>(&text).unwrap()[0].take()
}

/// The ID that a command printed, which must be all of its output.
fn id(output: &str) -> &str {
    let id = output.strip_suffix('\n').unwrap();
    assert!(
        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "{output:?}"
    );
    id
}

#[test]
fn run_and_create_print_the_id() {
    let engine = Engine::new();
    for (name, args) in [
        ("one", &["run", "-d", "--name", "one", "fixture"][..]),
        ("two", &["create", "--name", "two", "fixture"]),
        (
            "three",
            &["container", "create", "--name", "three", "fixture"],
        ),
    ] {
        let output = engine.ok(args);
        assert_eq!(inspect(&engine, name)["Id"], id(&output));
        assert_eq!(inspect(&engine, id(&output))["Name"], format!("/{name}"));
    }
    // It also goes to the commands that take a container.
    let short = engine.ok(&["run", "-d", "--rm", "fixture"]);
    assert_eq!(
        engine.ok(&["stop", "-t", "1", id(&short)]),
        short,
        "stop repeats what it was given"
    );
}

#[test]
fn a_container_without_a_name_gets_two_words() {
    let engine = Engine::new();
    for _ in 0..12 {
        engine.ok(&["create", "fixture"]);
    }
    let names = engine.ok(&["ps", "-a", "--format", "{{.Names}}"]);
    let different: BTreeSet<_> = names.lines().collect();
    assert_eq!(different.len(), 12, "{names}");
    for name in different {
        let (first, last) = name.split_once('_').unwrap_or_else(|| panic!("{name}"));
        for word in [first, last] {
            assert!(!word.is_empty(), "{name}");
            assert!(word.bytes().all(|b| b.is_ascii_lowercase()), "{name}");
        }
        assert_eq!(inspect(&engine, name)["Config"]["Hostname"], name);
    }
}

#[test]
fn inspect_and_commit_leave_out_a_home_that_nobody_set() {
    let engine = Engine::new();
    let script = ["fixture", "/bin/sh", "-c", "echo \"$HOME\""];
    let run = |options: &[&str]| engine.ok(&[&["run"], options, &script].concat());
    assert_eq!(run(&["--name", "plain"]), "/root\n");
    assert_eq!(run(&["--name", "mine", "-e", "HOME=/data"]), "/data\n");
    let env = |name| inspect(&engine, name)["Config"]["Env"].to_string();
    assert!(!env("plain").contains("HOME="), "{}", env("plain"));
    assert!(env("mine").contains("HOME=/data"), "{}", env("mine"));

    engine.ok(&["commit", "plain", "saved"]);
    let saved = engine.ok(&["image", "inspect", "saved"]);
    assert!(!saved.contains("HOME="), "{saved}");
}

#[test]
fn the_hostname_file_has_the_host_name() {
    let engine = Engine::new();
    // The stand-in runtime shows the script the files of this computer, so the
    // script prints the spec that the runtime got.
    let mounted = |name: &str, options: &[&str], folder: bool| {
        let bundle = engine.path("store/containers").join(name);
        let script = format!("cat {}", bundle.join("config.json").display());
        let args = [
            &["create", "--name", name],
            options,
            &["fixture", "/bin/sh", "-c", &script],
        ]
        .concat();
        engine.ok(&args);
        if folder {
            fs::create_dir_all(bundle.join("rootfs/etc")).unwrap();
        }
        let spec: Value = serde_json::from_str(&engine.ok(&["start", "-a", name])).unwrap();
        let mount = spec["mounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mount| mount["destination"] == "/etc/hostname")?
            .clone();
        let text = fs::read_to_string(mount["source"].as_str().unwrap()).unwrap();
        let read_only = mount["options"].as_array().unwrap().contains(&json!("ro"));
        Some((text, read_only))
    };
    assert_eq!(mounted("box", &[], true), Some(("box\n".into(), false)));
    assert_eq!(
        mounted("named", &["-h", "web", "--domainname", "ex.com"], true),
        Some(("web\n".into(), false))
    );
    assert_eq!(
        mounted("fixed", &["--read-only"], true),
        Some(("fixed\n".into(), true))
    );
    // An image without the folder stays as it is, and so does a folder of the
    // user.
    assert_eq!(mounted("bare", &[], false), None);
    let folder = engine.path("etc");
    fs::create_dir(&folder).unwrap();
    let volume = format!("{}:/etc", folder.display());
    assert_eq!(mounted("own", &["-v", &volume], true), None);
    fs::write(folder.join("name"), "mine").unwrap();
    let volume = format!("{}:/etc/hostname", folder.join("name").display());
    assert_eq!(
        mounted("file", &["-v", &volume], true),
        Some(("mine".into(), false))
    );
}

#[test]
fn diff_and_commit_leave_out_empty_files_of_the_runtime() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "box", "fixture"]);
    let etc = engine.path("store/containers/box/rootfs/etc");
    fs::create_dir_all(&etc).unwrap();
    // The runtime makes an empty file to mount on.
    for name in ["hostname", "hosts", "resolv.conf", "other"] {
        fs::write(etc.join(name), "").unwrap();
    }
    assert_eq!(engine.ok(&["diff", "box"]), "A /etc\nA /etc/other\n");
    fs::write(etc.join("hosts"), "mine").unwrap();
    assert_eq!(
        engine.ok(&["diff", "box"]),
        "A /etc\nA /etc/hosts\nA /etc/other\n"
    );
}

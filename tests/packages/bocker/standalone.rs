use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    process::Command,
};

use serde_json::{Value, json};

fn entry(archive: &mut tar::Builder<Vec<u8>>, name: &str, data: &[u8]) {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, name, Cursor::new(data))
        .unwrap();
}

fn fixture(path: &Path, config_path: &str) {
    let mut layer = tar::Builder::new(Vec::new());
    entry(&mut layer, "message.txt", b"old");
    let base = layer.into_inner().unwrap();
    let mut layer = tar::Builder::new(Vec::new());
    entry(&mut layer, ".wh.message.txt", b"");
    entry(&mut layer, "message.txt", b"new");
    let updated = layer.into_inner().unwrap();

    let manifest = json!([{
        "Config": config_path,
        "RepoTags": ["example/tiny:latest"],
        "Layers": ["base.tar", "updated.tar"]
    }]);
    let config = json!({"os": "linux", "architecture": architecture(),
        "config": {"Cmd": ["/sample"], "Env": ["NAME=value"]}});
    let mut outer = tar::Builder::new(Vec::new());
    entry(
        &mut outer,
        "manifest.json",
        &serde_json::to_vec(&manifest).unwrap(),
    );
    entry(
        &mut outer,
        "config.json",
        &serde_json::to_vec_pretty(&config).unwrap(),
    );
    entry(&mut outer, "base.tar", &base);
    entry(&mut outer, "updated.tar", &updated);
    fs::write(path, outer.into_inner().unwrap()).unwrap();
}

fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .args(args)
        .env("BOCKER_HOME", home)
        .env("PATH", "/no-external-container-engine")
        .output()
        .unwrap()
}

fn ok(home: &Path, args: &[&str]) -> String {
    let result = cli(home, args);
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn loads_lays_out_lists_inspects_and_removes_an_image_without_an_engine() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    assert!(ok(&home, &["load", "-i", archive.to_str().unwrap()]).contains("example/tiny:latest"));
    assert!(ok(&home, &["images"]).contains("example/tiny:latest"));
    let details: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/tiny"])).unwrap();
    assert_eq!(details["config"]["config"]["Cmd"][0], "/sample");
    ok(
        &home,
        &["create", "--tty", "--name", "example", "example/tiny"],
    );
    let details: Value = serde_json::from_str(&ok(&home, &["inspect", "example"])).unwrap();
    assert_eq!(details["config"]["process"]["terminal"], true);
    assert_eq!(
        fs::read(home.join("containers/example/rootfs/message.txt")).unwrap(),
        b"new"
    );
    assert!(ok(&home, &["ps", "-a"]).contains("example"));
    assert!(!ok(&home, &["ps"]).contains("example"));
    ok(&home, &["rm", "example"]);
    ok(&home, &["image", "rm", "example/tiny"]);
    assert!(!ok(&home, &["images"]).contains("example/tiny"));
}

#[test]
fn rejects_invalid_archive_references_without_registering_an_image() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("bad.tar");
    fixture(&archive, "../config.json");
    assert!(
        !cli(&home, &["load", "-i", archive.to_str().unwrap()])
            .status
            .success()
    );
    assert!(!ok(&home, &["images"]).contains("example/tiny"));
}

#[test]
fn loads_a_gzip_compressed_docker_archive() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    let gzip = temp.path().join("image.tar.gz");
    let mut encoder = flate2::write::GzEncoder::new(
        fs::File::create(&gzip).unwrap(),
        flate2::Compression::fast(),
    );
    encoder.write_all(&fs::read(archive).unwrap()).unwrap();
    encoder.finish().unwrap();
    ok(&home, &["load", "-i", gzip.to_str().unwrap()]);
    assert!(ok(&home, &["images"]).contains("example/tiny:latest"));
}

#[test]
fn uses_the_bocker_command_name_and_new_store() {
    let temp = tempfile::tempdir().unwrap();
    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
        command
            .env_remove("BOCKER_HOME")
            .env_remove("CRATEPORT_HOME")
            .env("XDG_DATA_HOME", temp.path());
        command
    };

    let version = command().arg("--version").output().unwrap();
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        concat!("bocker ", env!("CARGO_PKG_VERSION"))
    );
    assert!(command().arg("images").status().unwrap().success());
    assert!(temp.path().join("bocker/layers").is_dir());
}

#[test]
fn finds_existing_crateport_data_and_honors_bocker_home() {
    let temp = tempfile::tempdir().unwrap();
    let legacy = temp.path().join("crateport");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    ok(&legacy, &["load", "-i", archive.to_str().unwrap()]);

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
        command
            .env_remove("BOCKER_HOME")
            .env_remove("CRATEPORT_HOME")
            .env("XDG_DATA_HOME", temp.path())
            .arg("images");
        command
    };
    let result = command().output().unwrap();
    assert!(result.status.success());
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains("example/tiny:latest")
    );

    let custom = temp.path().join("custom");
    let result = command()
        .env("BOCKER_HOME", &custom)
        .env("CRATEPORT_HOME", &legacy)
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(
        !String::from_utf8(result.stdout)
            .unwrap()
            .contains("example/tiny:latest")
    );
    assert!(custom.join("layers").is_dir());
}

#[test]
fn tags_an_existing_image_by_reference_and_id_and_removes_only_the_old_tag() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    let original: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/tiny"])).unwrap();
    let id = original["id"].as_str().unwrap();
    ok(&home, &["tag", "example/tiny", "example/release"]);
    ok(&home, &["image", "tag", id, "example/release:v2"]);

    let bad_destination = format!("example/release@{id}");
    let invalid = cli(&home, &["tag", id, &bad_destination]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("tag"));
    ok(&home, &["rmi", "example/tiny"]);
    let listing = ok(&home, &["image", "ls"]);
    assert!(!listing.contains("example/tiny"));
    assert!(!listing.contains(&bad_destination));
    assert!(listing.contains("example/release:latest"));
    assert!(listing.contains("example/release:v2"));
    let tagged: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/release"])).unwrap();
    assert_eq!(tagged, original);

    ok(&home, &["create", "--name", "tagged", "example/release:v2"]);
    assert_eq!(
        fs::read(home.join("containers/tagged/rootfs/message.txt")).unwrap(),
        b"new"
    );
}

#[test]
fn saves_multiple_tags_and_reloads_the_same_image_id_and_layers() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let destination = temp.path().join("destination");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    ok(&source, &["load", "-i", archive.to_str().unwrap()]);
    ok(&source, &["tag", "example/tiny", "example/also"]);
    let original = ok(&source, &["image", "inspect", "example/tiny"]);

    let exported = temp.path().join("saved.tar");
    ok(
        &source,
        &[
            "image",
            "save",
            "-o",
            exported.to_str().unwrap(),
            "example/tiny",
            "example/also",
        ],
    );
    ok(&destination, &["load", "-i", exported.to_str().unwrap()]);
    assert_eq!(
        original,
        ok(&destination, &["image", "inspect", "example/also"])
    );
    assert_eq!(
        original,
        ok(&destination, &["image", "inspect", "example/tiny"])
    );
    ok(
        &destination,
        &["create", "--pull=never", "--name", "saved", "example/also"],
    );
    assert_eq!(
        fs::read(destination.join("containers/saved/rootfs/message.txt")).unwrap(),
        b"new"
    );

    let result = cli(&source, &["save", "example/tiny"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut tar = tar::Archive::new(Cursor::new(result.stdout));
    assert!(
        tar.entries()
            .unwrap()
            .any(|entry| entry.unwrap().path().unwrap() == Path::new("manifest.json"))
    );
}

#[test]
fn saving_a_missing_image_preserves_the_output_file() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let exported = temp.path().join("untouched.tar");
    fs::write(&exported, b"previous contents").unwrap();
    let result = cli(
        &home,
        &["save", "-o", exported.to_str().unwrap(), "missing"],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("not loaded"));
    assert_eq!(fs::read(exported).unwrap(), b"previous contents");
}

#[test]
fn saves_images_from_stores_created_before_raw_configuration_was_retained() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("old-store");
    let destination = temp.path().join("new-store");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    ok(&source, &["load", "-i", archive.to_str().unwrap()]);
    let before: Value =
        serde_json::from_str(&ok(&source, &["image", "inspect", "example/tiny"])).unwrap();
    fs::remove_dir_all(source.join("configs")).unwrap();

    let exported = temp.path().join("saved.tar");
    ok(
        &source,
        &["save", "-o", exported.to_str().unwrap(), "example/tiny"],
    );
    ok(&destination, &["load", "-i", exported.to_str().unwrap()]);
    let after: Value =
        serde_json::from_str(&ok(&destination, &["image", "inspect", "example/tiny"])).unwrap();
    assert_eq!(after["config"], before["config"]);
    assert_eq!(after["layers"], before["layers"]);
    assert_ne!(after["id"], before["id"]);
}

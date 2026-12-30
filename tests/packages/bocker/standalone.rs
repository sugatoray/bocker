use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
    fixture_with_history(path, config_path, Value::Null);
}

fn fixture_with_history(path: &Path, config_path: &str, history: Value) -> String {
    let mut layer = tar::Builder::new(Vec::new());
    entry(&mut layer, "message.txt", b"old");
    let base = layer.into_inner().unwrap();
    let mut layer = tar::Builder::new(Vec::new());
    entry(&mut layer, ".wh.message.txt", b"");
    entry(&mut layer, "message.txt", b"new");
    entry(&mut layer, "extra.txt", &[b'x'; 8294]);
    let updated = layer.into_inner().unwrap();

    let manifest = json!([{
        "Config": config_path,
        "RepoTags": ["example/tiny:latest"],
        "Layers": ["base.tar", "updated.tar"]
    }]);
    let mut config = json!({"os": "linux", "architecture": architecture(),
        "config": {"Cmd": ["/sample"], "Env": ["NAME=value"]}});
    if !history.is_null() {
        config["history"] = history;
    }
    let mut outer = tar::Builder::new(Vec::new());
    entry(
        &mut outer,
        "manifest.json",
        &serde_json::to_vec(&manifest).unwrap(),
    );
    let config_bytes = serde_json::to_vec_pretty(&config).unwrap();
    entry(&mut outer, "config.json", &config_bytes);
    entry(&mut outer, "base.tar", &base);
    entry(&mut outer, "updated.tar", &updated);
    fs::write(path, outer.into_inner().unwrap()).unwrap();
    format!("sha256:{:x}", Sha256::digest(&config_bytes))
}

fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn command(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
    command
        .args(args)
        .env("BOCKER_HOME", home)
        .env("PATH", "/no-external-container-engine");
    command
}

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    command(home, args).output().unwrap()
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

/// Checks that every row of a table starts a cell under each heading, and that
/// no tabs are left to a terminal's tab stops.
fn assert_aligned(table: &str, headings: &[&str]) {
    assert!(!table.contains('\t'), "{table}");
    let mut lines = table.lines();
    let header = lines.next().unwrap();
    for heading in headings {
        let at = header
            .find(heading)
            .unwrap_or_else(|| panic!("no {heading}: {table}"));
        for row in lines.clone().map(|row| row.chars().collect::<Vec<_>>()) {
            // An empty last cell ends the row early.
            if let Some(first) = row.get(at) {
                assert!(*first != ' ', "{heading} is empty or shifted: {table}");
                assert!(
                    at == 0 || row[at - 1] == ' ',
                    "{heading} is shifted: {table}"
                );
            }
        }
    }
}

#[test]
fn loads_lays_out_lists_inspects_and_removes_an_image_without_an_engine() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("image.tar");
    fixture(&archive, "config.json");
    assert!(ok(&home, &["load", "-i", archive.to_str().unwrap()]).contains("example/tiny:latest"));
    let images = ok(&home, &["images"]);
    assert!(images.contains("example/tiny:latest"));
    assert_aligned(&images, &["REFERENCE", "IMAGE ID"]);
    let details: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/tiny"])).unwrap();
    assert_eq!(details[0]["Config"]["Cmd"][0], "/sample");
    ok(
        &home,
        &["create", "--tty", "--name", "example", "example/tiny"],
    );
    let details: Value =
        serde_json::from_str::<serde_json::Value>(&ok(&home, &["inspect", "example"])).unwrap()[0]
            .clone();
    assert_eq!(details["Config"]["Tty"], true);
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
    let id = original[0]["Id"].as_str().unwrap();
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
    let mut tagged: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/release"])).unwrap();
    assert_eq!(
        tagged[0]["RepoTags"],
        json!(["example/release:latest", "example/release:v2"])
    );
    tagged[0]["RepoTags"] = original[0]["RepoTags"].clone();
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
    assert_eq!(after[0]["Config"], before[0]["Config"]);
    assert_eq!(after[0]["RootFS"], before[0]["RootFS"]);
    assert_eq!(after[0]["Size"], before[0]["Size"]);
    assert_ne!(after[0]["Id"], before[0]["Id"]);
}

#[test]
fn imports_a_root_filesystem_as_a_tagged_image() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let path = temp.path().join("rootfs.tar");
    let mut archive = tar::Builder::new(Vec::new());
    entry(&mut archive, "./message.txt", b"imported");
    let bytes = archive.into_inner().unwrap();
    fs::write(&path, &bytes).unwrap();

    let id = ok(
        &home,
        &[
            "import",
            "-m",
            "local snapshot",
            path.to_str().unwrap(),
            "example/rootfs",
        ],
    );
    let image: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/rootfs:latest"])).unwrap();
    assert_eq!(image[0]["Id"], id.trim());
    assert_eq!(image[0]["RootFS"]["Layers"].as_array().unwrap().len(), 1);
    assert_eq!(image[0]["Os"], "linux");
    assert_eq!(image[0]["Architecture"], architecture());
    assert_eq!(image[0]["Comment"], "local snapshot");
    ok(
        &home,
        &[
            "create",
            "--pull=never",
            "--name",
            "from-import",
            "example/rootfs",
            "/sample",
        ],
    );
    assert_eq!(
        fs::read(home.join("containers/from-import/rootfs/message.txt")).unwrap(),
        b"imported"
    );
}

#[test]
fn imports_a_gzip_root_filesystem_from_stdin_without_a_tag() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut archive = tar::Builder::new(Vec::new());
    entry(&mut archive, "message.txt", b"from stdin");
    encoder.write_all(&archive.into_inner().unwrap()).unwrap();
    let bytes = encoder.finish().unwrap();
    let mut child = command(&home, &["image", "import", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&bytes[..1]).unwrap();
    // A pipe can return a short read even when more compressed bytes will arrive.
    thread::sleep(Duration::from_millis(100));
    stdin.write_all(&bytes[1..]).unwrap();
    drop(stdin);
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let id = String::from_utf8(result.stdout).unwrap();
    assert!(id.trim().starts_with("sha256:"));
    assert!(ok(&home, &["image", "ls"]).contains(&format!("<none>      {}", id.trim())));
    assert!(ok(&home, &["image", "inspect", id.trim()]).contains(id.trim()));
}

#[test]
fn rejects_invalid_root_filesystems_without_replacing_tags() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let saved = temp.path().join("saved.tar");
    fixture(&saved, "config.json");
    ok(&home, &["load", "-i", saved.to_str().unwrap()]);
    let before = fs::read(home.join("images.json")).unwrap();
    let layer_count = fs::read_dir(home.join("layers")).unwrap().count();
    let path = temp.path().join("bad.tar");
    let mut archive = tar::Builder::new(Vec::new());
    entry(&mut archive, "message.txt", b"truncated");
    let truncated = archive.into_inner().unwrap();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&truncated).unwrap();
    let mut invalid_gzip = encoder.finish().unwrap();
    let checksum = invalid_gzip.len() - 8;
    invalid_gzip[checksum] ^= 1;
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.as_mut_bytes()[..9].copy_from_slice(b"../escape");
    header.set_size(0);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append(&header, &[][..]).unwrap();
    let traversal = archive.into_inner().unwrap();
    for (label, bytes) in [
        ("text", &b"not a tar"[..]),
        ("empty", &[]),
        ("truncated file", &truncated[..513]),
        ("missing end marker", &truncated[..1024]),
        ("invalid gzip checksum", &invalid_gzip),
        ("traversal", &traversal),
    ] {
        fs::write(&path, bytes).unwrap();
        let result = cli(&home, &["import", path.to_str().unwrap(), "example/tiny"]);
        assert!(!result.status.success(), "{label}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("root filesystem archive"),
            "{label}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
        assert_eq!(
            fs::read_dir(home.join("layers")).unwrap().count(),
            layer_count
        );
    }
}

fn history(home: &Path) -> Vec<Value> {
    ok(
        home,
        &[
            "image",
            "history",
            "--no-trunc",
            "--human=false",
            "--format",
            "json",
            "example/tiny",
        ],
    )
    .lines()
    .map(|line| serde_json::from_str(line).unwrap())
    .collect()
}

#[test]
fn image_history_is_newest_first_and_distinguishes_metadata_only_layers() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let path = temp.path().join("image.tar");
    let command = "RUN a long command whose complete text should remain available with --no-trunc";
    fixture_with_history(
        &path,
        "config.json",
        json!([
            {"created": "2024-03-03T01:00:00Z", "created_by": "ADD base"},
            {"created": "2024-03-02T01:00:00Z", "created_by": command, "comment": "second"},
            {"created": "2024-03-01T01:00:00Z", "created_by": "CMD /sample", "empty_layer": true}
        ]),
    );
    ok(&home, &["load", "-i", path.to_str().unwrap()]);
    let image: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "example/tiny"])).unwrap();
    let id = image[0]["Id"].as_str().unwrap();
    let rows = history(&home);
    assert_eq!(rows, json!([
        {"ID": id, "CreatedAt": "2024-03-01T01:00:00Z", "CreatedSince": "2024-03-01T01:00:00Z",
            "CreatedBy": "CMD /sample", "Size": "0", "Comment": ""},
        {"ID": "<missing>", "CreatedAt": "2024-03-02T01:00:00Z", "CreatedSince": "2024-03-02T01:00:00Z",
            "CreatedBy": command, "Size": "8297", "Comment": "second"},
        {"ID": "<missing>", "CreatedAt": "2024-03-03T01:00:00Z", "CreatedSince": "2024-03-03T01:00:00Z",
            "CreatedBy": "ADD base", "Size": "3", "Comment": ""}
    ]).as_array().unwrap().to_owned());
    let table = ok(&home, &["history", "example/tiny"]);
    assert!(table.starts_with("IMAGE"));
    assert!(table.contains("CREATED BY"));
    assert!(table.contains("ago"));
    assert!(!table.contains(command));
    assert_aligned(
        &table,
        &["IMAGE", "CREATED", "CREATED BY", "SIZE", "COMMENT"],
    );
    let formatted = ok(
        &home,
        &["image", "history", "--format", "json", "example/tiny"],
    );
    let second: Value = serde_json::from_str(formatted.lines().nth(1).unwrap()).unwrap();
    assert_eq!(second["Size"], "8.3kB");
    assert_eq!(second["CreatedBy"], format!("{}…", &command[..44]));
    let quiet = ok(&home, &["image", "history", "-q", "example/tiny"]);
    assert_eq!(quiet, format!("{}\n<missing>\n<missing>\n", &id[7..19]));
}

#[test]
fn image_history_handles_missing_fields_and_missing_history() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let path = temp.path().join("image.tar");
    fixture_with_history(
        &path,
        "config.json",
        json!([{"created_by": "only recorded step"}, {}]),
    );
    ok(&home, &["load", "-i", path.to_str().unwrap()]);
    let rows = history(&home);
    assert_eq!(rows.len(), 2);
    for key in ["CreatedAt", "CreatedSince", "CreatedBy", "Comment"] {
        assert_eq!(rows[0][key], "", "{key}");
    }
    assert_eq!(rows[1]["CreatedBy"], "only recorded step");
    assert_eq!(rows[1]["CreatedAt"], "");

    fixture_with_history(
        &path,
        "config.json",
        json!([{"created": null, "comment": "partial"}]),
    );
    ok(&home, &["load", "-i", path.to_str().unwrap()]);
    let rows = history(&home);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["Comment"], "partial");
    assert_eq!(rows[0]["Size"], "");

    fixture(&path, "config.json");
    ok(&home, &["load", "-i", path.to_str().unwrap()]);
    assert!(history(&home).is_empty());
}

fn save_tags(home: &Path, reference: &str) -> Value {
    let saved = cli(home, &["save", reference]);
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let mut archive = tar::Archive::new(Cursor::new(saved.stdout));
    let mut manifest = archive
        .entries()
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.path().unwrap() == Path::new("manifest.json"))
        .unwrap();
    let entries: Value = serde_json::from_reader(&mut manifest).unwrap();
    entries[0]["RepoTags"].clone()
}

#[test]
fn resolves_docker_hub_aliases_and_writes_one_familiar_tag() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    fixture(&archive, "config.json");
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    let original = ok(
        &home,
        &["image", "inspect", "-f", "{{.Id}}", "example/tiny"],
    );
    assert_eq!(
        ok(
            &home,
            &[
                "image",
                "inspect",
                "-f",
                "{{.Id}}",
                "docker.io/example/tiny:latest"
            ]
        ),
        original
    );
    ok(
        &home,
        &[
            "image",
            "tag",
            "index.docker.io/example/tiny",
            "docker.io/library/pantry",
        ],
    );
    for name in [
        "pantry",
        "pantry:latest",
        "library/pantry",
        "docker.io/pantry",
        "docker.io/library/pantry:latest",
        "index.docker.io/library/pantry",
    ] {
        assert_eq!(
            ok(&home, &["image", "inspect", "-f", "{{.Id}}", name]),
            original,
            "{name}"
        );
    }
    assert!(
        !cli(
            &home,
            &["image", "inspect", "registry-1.docker.io/library/pantry"]
        )
        .status
        .success()
    );
    let images = ok(&home, &["images"]);
    assert!(images.contains("\npantry:latest "));
    assert!(!images.contains("docker.io"));
    assert_eq!(
        save_tags(&home, "docker.io/library/pantry"),
        json!(["pantry:latest"])
    );
    ok(&home, &["rmi", "index.docker.io/pantry"]);
    assert!(!cli(&home, &["image", "inspect", "pantry"]).status.success());
    assert_eq!(
        ok(
            &home,
            &["image", "inspect", "-f", "{{.Id}}", "example/tiny"]
        ),
        original
    );
}

#[test]
fn resolves_and_updates_legacy_aliases_without_confusing_registry_or_digest() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    let id = fixture_with_history(&archive, "config.json", Value::Null);
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    let pin = format!("sha256:{}", "1".repeat(64));
    let index_path = home.join("images.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
    index["tags"] = json!({
        "index.docker.io/library/pantry:latest": id,
        "docker.io/pantry:latest": id,
        "other.example:5000/pantry:latest": id,
        format!("index.docker.io/library/pantry@{pin}"): id,
        "old-name_.:latest": id
    });
    fs::write(&index_path, serde_json::to_vec(&index).unwrap()).unwrap();

    for name in [
        "pantry",
        "docker.io/library/pantry",
        "other.example:5000/pantry",
        "old-name_.",
        &format!("pantry:debug@{pin}"),
    ] {
        let image: Value = serde_json::from_str(&ok(&home, &["image", "inspect", name])).unwrap();
        assert_eq!(image[0]["Id"], id, "{name}");
    }
    assert!(
        !cli(&home, &["image", "inspect", &format!("pantry@{id}")])
            .status
            .success()
    );
    assert_eq!(save_tags(&home, "pantry"), json!(["pantry:latest"]));
    ok(&home, &["image", "rm", "pantry"]);
    assert!(
        !cli(&home, &["image", "inspect", "docker.io/pantry"])
            .status
            .success()
    );
    assert!(ok(&home, &["image", "inspect", "other.example:5000/pantry"]).contains(&id));
    assert!(ok(&home, &["image", "inspect", &format!("pantry@{pin}")]).contains(&id));
}

#[test]
fn retagging_an_alias_replaces_the_same_local_reference() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    let previous = fixture_with_history(&archive, "config.json", Value::Null);
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    ok(&home, &["tag", "example/tiny", "pantry"]);
    let latest = fixture_with_history(&archive, "config.json", json!([{"comment": "updated"}]));
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);

    // Earlier releases could store different IDs for equivalent names.
    let index_path = home.join("images.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
    index["tags"]["docker.io/pantry:latest"] = json!(latest);
    let before = serde_json::to_vec(&index).unwrap();
    fs::write(&index_path, &before).unwrap();
    assert!(ok(&home, &["image", "inspect", "pantry"]).contains(&previous));
    let ambiguous = cli(&home, &["rmi", "library/pantry"]);
    assert!(!ambiguous.status.success());
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("ambiguous"));
    assert_eq!(fs::read(&index_path).unwrap(), before);

    ok(&home, &["tag", &latest, "index.docker.io/library/pantry"]);
    assert!(ok(&home, &["image", "inspect", "pantry"]).contains(&latest));
    assert_eq!(ok(&home, &["images"]).matches("pantry:latest ").count(), 1);
}

#[test]
fn short_and_bare_image_ids_work_across_local_commands() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    let id = fixture_with_history(
        &archive,
        "config.json",
        json!([{"comment": "local history"}]),
    );
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    let short = &id[7..19];
    let prefixed = &id[..19];
    let original = ok(
        &home,
        &["image", "inspect", "-f", "{{.Id}}", "example/tiny"],
    );
    for name in [short, prefixed, &id[7..]] {
        assert_eq!(
            ok(&home, &["image", "inspect", "-f", "{{.Id}}", name]),
            original
        );
    }
    assert_eq!(
        ok(&home, &["history", "-q", prefixed]),
        format!("{short}\n")
    );
    ok(&home, &["tag", short, "example/also"]);
    ok(
        &home,
        &["create", "--pull=always", "--name", "by-id", short],
    );
    assert_eq!(
        fs::read(home.join("containers/by-id/rootfs/message.txt")).unwrap(),
        b"new"
    );
    assert_eq!(save_tags(&home, short), json!([]));

    let other = fixture_with_history(&archive, "config.json", json!([{"comment": "named image"}]));
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    ok(&home, &["tag", &other, short]);
    assert!(ok(&home, &["image", "inspect", short]).contains(&other));
    assert_eq!(
        ok(&home, &["image", "inspect", "-f", "{{.Id}}", prefixed]),
        original
    );
    ok(&home, &["rmi", "-f", prefixed]);
    assert!(!cli(&home, &["image", "inspect", prefixed]).status.success());
    assert!(ok(&home, &["image", "inspect", short]).contains(&other));
}

#[test]
fn ambiguous_ids_fail_without_pulling_or_deleting_and_missing_explicit_ids_stay_local() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    let first = fixture_with_history(&archive, "config.json", json!([{"comment": "first"}]));
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    let short = &first[7..8];
    let collision = (0..512)
        .find_map(|nonce| {
            let id = fixture_with_history(&archive, "config.json", json!([{"comment": nonce}]));
            id[7..].starts_with(short).then_some(id)
        })
        .expect("two configs share the first hex digit");
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    assert!(ok(&home, &["image", "inspect", &first]).contains(&first));
    assert!(ok(&home, &["image", "inspect", &collision]).contains(&collision));
    let index_path = home.join("images.json");
    let before = fs::read(&index_path).unwrap();
    let explicit = format!("sha256:{short}");
    for args in [
        &["image", "inspect", short][..],
        &["create", "--pull=always", short][..],
        &["rmi", &explicit][..],
    ] {
        let result = cli(&home, args);
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains("ambiguous"),
            "{args:?}: {error}"
        );
        assert_eq!(fs::read(&index_path).unwrap(), before);
    }
    let missing = "sha256:deadbeefdead";
    let result = cli(&home, &["create", "--pull=always", missing]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && error.contains("not loaded"),
        "{error}"
    );
}

#[test]
fn rejects_malformed_tag_paths_and_uses_local_aliases_for_builds() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("fixture.tar");
    fixture(&archive, "config.json");
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    for invalid in ["example/repo..name", "example/repo_", "example/_repo"] {
        let result = cli(&home, &["tag", "example/tiny", invalid]);
        assert!(!result.status.success(), "{invalid}");
    }
    let context = temp.path().join("context");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("Dockerfile"), "FROM docker.io/example/tiny\n").unwrap();
    ok(
        &home,
        &[
            "build",
            "-t",
            "docker.io/library/derived",
            context.to_str().unwrap(),
        ],
    );
    ok(
        &home,
        &["create", "--pull=never", "--name", "derived", "derived"],
    );
    assert_eq!(
        fs::read(home.join("containers/derived/rootfs/message.txt")).unwrap(),
        b"new"
    );
}

fn rootfs_archive(path: &Path) {
    let mut archive = tar::Builder::new(Vec::new());
    entry(&mut archive, "app/program", b"imported program");
    fs::write(path, archive.into_inner().unwrap()).unwrap();
}

#[test]
fn import_changes_configure_default_process_and_preserve_docker_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("rootfs.tar");
    rootfs_archive(&archive);
    ok(
        &home,
        &[
            "image",
            "import",
            "-c",
            "WORKDIR /tmp/../app/nested",
            "-c",
            r#"ENV MODE="test fixtures" OVERWRITE=old"#,
            "-c",
            "ENV OVERWRITE new value",
            "-c",
            r#"ENTRYPOINT ["/app/program"]"#,
            "-c",
            r#"CMD ["--check", "some value"]"#,
            "-c",
            "USER 0",
            "-c",
            "LABEL legacy test value",
            "-c",
            r#"LABEL alpha="two words""#,
            "-c",
            "EXPOSE 80-81 53/udp",
            "-c",
            r#"VOLUME ["/data", "/cache"]"#,
            "-c",
            "STOPSIGNAL SIGINT",
            "-c",
            "HEALTHCHECK --interval=2.5s --retries=3 CMD /app/program --check",
            "-c",
            "ONBUILD RUN /app/program --prepare",
            archive.to_str().unwrap(),
            "local/imported",
        ],
    );
    let image: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "local/imported"])).unwrap();
    let config = &image[0]["Config"];
    assert_eq!(config["WorkingDir"], "/app/nested");
    assert_eq!(
        config["Labels"],
        json!({"legacy": "test value", "alpha": "two words"})
    );
    assert_eq!(
        config["ExposedPorts"],
        json!({"80/tcp": {}, "81/tcp": {}, "53/udp": {}})
    );
    assert_eq!(config["Volumes"], json!({"/data": {}, "/cache": {}}));
    assert_eq!(config["StopSignal"], "SIGINT");
    assert_eq!(
        config["Healthcheck"],
        json!({"Test": ["CMD-SHELL", "/app/program --check"], "Interval": 2500000000_u64, "Retries": 3})
    );
    assert_eq!(config["OnBuild"], json!(["RUN /app/program --prepare"]));
    ok(
        &home,
        &[
            "create",
            "--pull=never",
            "--name",
            "from-config",
            "local/imported",
        ],
    );
    let spec: Value =
        serde_json::from_slice(&fs::read(home.join("containers/from-config/config.json")).unwrap())
            .unwrap();
    assert_eq!(
        spec["process"]["args"],
        json!(["/app/program", "--check", "some value"])
    );
    assert_eq!(spec["process"]["cwd"], "/app/nested");
    assert!(
        home.join("containers/from-config/rootfs/app/nested")
            .is_dir()
    );
    let env = spec["process"]["env"].as_array().unwrap();
    assert!(env.contains(&json!("MODE=test fixtures")));
    assert!(env.contains(&json!("OVERWRITE=new value")));
    assert!(!env.contains(&json!("OVERWRITE=old")));
}

#[test]
fn import_rejects_invalid_changes_without_replacing_a_reference() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("rootfs.tar");
    rootfs_archive(&archive);
    ok(
        &home,
        &["import", archive.to_str().unwrap(), "local/imported"],
    );
    let before = fs::read(home.join("images.json")).unwrap();
    for change in [
        "RUN echo this must never execute",
        "COPY input /tmp",
        "CMD [42]",
        "ENV KEY",
        "EXPOSE 65536",
        "VOLUME []",
        "STOPSIGNAL SIGUNKNOWN",
        "HEALTHCHECK --retries=0 CMD /check",
        "ONBUILD FROM scratch",
        "WORKDIR",
    ] {
        let result = cli(
            &home,
            &[
                "import",
                "-c",
                change,
                archive.to_str().unwrap(),
                "local/imported",
            ],
        );
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains("change"),
            "{change}: {error}"
        );
        assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
    }
}

#[test]
fn import_and_history_select_platform_metadata_and_reject_mismatches() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("rootfs.tar");
    let saved = temp.path().join("saved.tar");
    rootfs_archive(&archive);
    ok(
        &home,
        &[
            "import",
            "--platform",
            "linux/arm64/v8",
            archive.to_str().unwrap(),
            "local/arm",
        ],
    );
    let image: Value =
        serde_json::from_str(&ok(&home, &["image", "inspect", "local/arm"])).unwrap();
    assert_eq!(image[0]["Os"], "linux");
    assert_eq!(image[0]["Architecture"], "arm64");
    assert_eq!(image[0]["Variant"], "v8");
    let expected = ok(
        &home,
        &["history", "--human=false", "--format", "json", "local/arm"],
    );
    assert_eq!(
        ok(
            &home,
            &[
                "history",
                "--platform",
                "linux/aarch64",
                "--human=false",
                "--format",
                "json",
                "local/arm"
            ]
        ),
        expected,
    );
    for platform in ["linux/arm64/v9", "linux/amd64", "linux//amd64"] {
        let failure = cli(
            &home,
            &["image", "history", "--platform", platform, "local/arm"],
        );
        assert!(!failure.status.success(), "{platform}");
        assert!(failure.stdout.is_empty());
        assert!(String::from_utf8_lossy(&failure.stderr).contains("platform"));
    }
    let invalid_os = cli(
        &home,
        &[
            "import",
            "--platform",
            "windows/amd64",
            archive.to_str().unwrap(),
        ],
    );
    assert!(!invalid_os.status.success());
    assert!(String::from_utf8_lossy(&invalid_os.stderr).contains("platform"));
    ok(&home, &["save", "-o", saved.to_str().unwrap(), "local/arm"]);
    let restored = temp.path().join("restored");
    ok(&restored, &["load", "-i", saved.to_str().unwrap()]);
    assert_eq!(
        ok(&restored, &["image", "inspect", "local/arm"]),
        ok(&home, &["image", "inspect", "local/arm"]),
    );
}

#[test]
fn history_formats_templates_table_headers_and_errors() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archive = temp.path().join("image.tar");
    let id = fixture_with_history(
        &archive,
        "config.json",
        json!([
            {"created_by": "FROM previous"},
            {"created_by": "COPY program", "comment": "layer comment"},
            {"created_by": "CMD /sample", "comment": "newest", "empty_layer": true}
        ]),
    );
    ok(&home, &["load", "-i", archive.to_str().unwrap()]);
    assert_eq!(
        ok(
            &home,
            &[
                "history",
                "--no-trunc",
                "--human=false",
                "--format",
                r#"{{if .Comment}}{{.ID}} {{.Comment | upper}} {{.Size}}{{else}}base{{end}}"#,
                "example/tiny"
            ]
        ),
        format!("{id} NEWEST 0\n<missing> LAYER COMMENT 8297\nbase\n"),
    );
    let table = ok(
        &home,
        &[
            "image",
            "history",
            "--format",
            r"table {{.ID}}\t{{.CreatedBy}}",
            "example/tiny",
        ],
    );
    let lines: Vec<_> = table.lines().collect();
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["IMAGE", "CREATED", "BY"]
    );
    assert!(lines[1].starts_with(&id[7..19]) && lines[1].ends_with("CMD /sample"));
    assert!(lines[2].ends_with("COPY program"));

    let rendered_json = ok(
        &home,
        &["history", "--format", "{{json .}}", "example/tiny"],
    );
    let builtin_json = ok(&home, &["history", "--format", "json", "example/tiny"]);
    let parse = |value: String| -> Vec<Value> {
        value
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    assert_eq!(parse(rendered_json), parse(builtin_json));
    for format in ["{{unclosed", "{{.UnknownField}}"] {
        let result = cli(&home, &["history", "--format", format, "example/tiny"]);
        assert!(!result.status.success(), "{format}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("template"));
    }
}

#[test]
fn build_history_records_final_stage_steps_and_survives_save_and_load() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let context = temp.path().join("context");
    let archive = temp.path().join("image.tar");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("program"), "some bytes").unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch AS seed\nENV DISCARDED=yes\nCOPY program /program\nFROM scratch\nCOPY --from=seed /program /program\nENV ACTIVE=yes\nCMD [\"/program\"]\n",
    ).unwrap();
    ok(
        &home,
        &["build", "-t", "local/build", context.to_str().unwrap()],
    );
    let data = ok(
        &home,
        &[
            "history",
            "--no-trunc",
            "--human=false",
            "--format",
            "json",
            "local/build",
        ],
    );
    let rows: Vec<Value> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let steps: Vec<_> = rows
        .iter()
        .map(|row| row["CreatedBy"].as_str().unwrap())
        .collect();
    assert_eq!(
        steps,
        [
            "Bocker filesystem snapshot",
            r#"CMD ["/program"]"#,
            "ENV ACTIVE=yes",
            "COPY --from=seed /program /program",
        ]
    );
    assert_eq!(rows[0]["Size"], "10");
    assert!(rows[1..].iter().all(|row| row["Size"] == "0"));
    ok(
        &home,
        &["save", "-o", archive.to_str().unwrap(), "local/build"],
    );
    let restored = temp.path().join("restored");
    ok(&restored, &["load", "-i", archive.to_str().unwrap()]);
    assert_eq!(
        ok(
            &restored,
            &[
                "history",
                "--no-trunc",
                "--human=false",
                "--format",
                "json",
                "local/build"
            ]
        ),
        data,
    );
}

fn load_image_fixture(
    home: &Path,
    reference: Option<&str>,
    created: &str,
    label: &str,
    contents: &[u8],
) -> String {
    let mut layer = tar::Builder::new(Vec::new());
    entry(&mut layer, "payload", contents);
    let layer = layer.into_inner().unwrap();
    let config = serde_json::to_vec(&json!({
        "os": "linux",
        "architecture": architecture(),
        "created": created,
        "config": {"Cmd": ["/payload"], "Labels": {"team": label}}
    }))
    .unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    entry(&mut archive, "layer.tar", &layer);
    entry(&mut archive, "config.json", &config);
    entry(
        &mut archive,
        "manifest.json",
        &serde_json::to_vec(&json!([{
            "Config": "config.json",
            "RepoTags": reference.into_iter().collect::<Vec<_>>(),
            "Layers": ["layer.tar"]
        }]))
        .unwrap(),
    );
    let path = tempfile::NamedTempFile::new().unwrap();
    fs::write(path.path(), archive.into_inner().unwrap()).unwrap();
    ok(home, &["load", "-i", path.path().to_str().unwrap()]);
    format!("sha256:{:x}", Sha256::digest(&config))
}

#[test]
fn image_list_filters_and_formats_local_images() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let api = load_image_fixture(
        &home,
        Some("example/api:v1"),
        "2024-01-01T00:00:00Z",
        "backend",
        b"service",
    );
    ok(&home, &["tag", "example/api:v1", "example/api:latest"]);
    let worker = load_image_fixture(
        &home,
        Some("example/worker:v1"),
        "2024-02-01T00:00:00Z",
        "backend",
        b"worker",
    );
    let dangling = load_image_fixture(&home, None, "2024-03-01T00:00:00Z", "build", b"draft");
    let combined = ok(
        &home,
        &[
            "image",
            "ls",
            "--filter",
            "reference=example/api:v*",
            "--filter",
            "reference=example/worker:v*",
            "--filter",
            "label=team=backend",
            "--format",
            "{{.Repository}}:{{.Tag}} {{.ID}}",
            "--no-trunc",
        ],
    );
    assert_eq!(
        combined,
        format!("example/worker:v1 {worker}\nexample/api:v1 {api}\n")
    );
    let before = ok(
        &home,
        &[
            "images",
            "-f",
            "before=example/worker:v1",
            "-q",
            "--no-trunc",
        ],
    );
    assert_eq!(before.trim(), api);
    let since = ok(
        &home,
        &[
            "image",
            "list",
            "-f",
            "since=example/api:v1",
            "-f",
            "dangling=false",
            "--format",
            "json",
        ],
    );
    let row: Value = serde_json::from_str(since.trim()).unwrap();
    assert_eq!(row["Repository"], "example/worker");
    assert_eq!(row["Tag"], "v1");
    assert_eq!(row["ID"], &worker[7..19]);
    assert_eq!(row["Size"], "6B");
    let untagged = ok(
        &home,
        &[
            "images",
            "-f",
            "dangling=true",
            "--format",
            "{{.Repository}} {{.Tag}} {{.ID}}",
        ],
    );
    assert_eq!(
        untagged.trim(),
        format!("<none> <none> {}", &dangling[7..19])
    );

    let table = ok(
        &home,
        &[
            "image",
            "ls",
            "example/api:v1",
            "--format",
            "table {{upper .Repository}}\\t{{.Tag}}",
        ],
    );
    assert_eq!(
        table
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec!["REPOSITORY", "TAG"], vec!["EXAMPLE/API", "v1"]]
    );
    for args in [
        vec!["image", "ls", "--filter", "unknown=value"],
        vec!["image", "ls", "--filter", "dangling=maybe"],
        vec!["image", "ls", "--filter", "before=example/missing"],
        vec!["image", "ls", "--format", "{{.DoesNotExist}}"],
    ] {
        let result = cli(&home, &args);
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn batch_image_removal_processes_valid_references_around_a_missing_image() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let shared = b"shared layer";
    let first = load_image_fixture(
        &home,
        Some("example/old:v1"),
        "2024-01-01T00:00:00Z",
        "test",
        shared,
    );
    let kept = load_image_fixture(
        &home,
        Some("example/kept:v1"),
        "2024-02-01T00:00:00Z",
        "test",
        shared,
    );
    let last = load_image_fixture(
        &home,
        Some("example/last:v1"),
        "2024-03-01T00:00:00Z",
        "test",
        b"private layer",
    );
    let result = cli(
        &home,
        &[
            "image",
            "rm",
            "example/old:v1",
            "example/missing:v1",
            &last[7..19],
        ],
    );
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("image example/missing:v1 is not loaded")
    );
    assert!(!cli(&home, &["image", "inspect", &first]).status.success());
    assert!(!cli(&home, &["image", "inspect", &last]).status.success());
    assert!(ok(&home, &["image", "inspect", "example/kept:v1"]).contains(&kept));
    assert_eq!(fs::read_dir(home.join("layers")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(home.join("configs")).unwrap().count(), 1);
    ok(
        &home,
        &[
            "create",
            "--pull=never",
            "--name",
            "remaining",
            "example/kept:v1",
        ],
    );
    assert_eq!(
        fs::read(home.join("containers/remaining/rootfs/payload")).unwrap(),
        shared
    );
}

#[test]
fn batch_rmi_and_image_remove_share_reference_semantics() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let image = load_image_fixture(
        &home,
        Some("example/kept:latest"),
        "2024-01-01T00:00:00Z",
        "test",
        b"payload",
    );
    for tag in ["v1", "v2", "v3", "v4"] {
        ok(&home, &["tag", &image, &format!("example/kept:{tag}")]);
    }
    ok(&home, &["rmi", "example/kept:v1", "example/kept:v2"]);
    ok(
        &home,
        &["image", "remove", "example/kept:v3", "example/kept:v4"],
    );
    assert_eq!(
        save_tags(&home, "example/kept"),
        json!(["example/kept:latest"])
    );
}

#[test]
fn image_prune_preserves_containers_and_shared_layers_and_requires_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let shared = b"shared during prune";
    let removable = load_image_fixture(&home, None, "2024-01-01T00:00:00Z", "test", shared);
    let kept = load_image_fixture(
        &home,
        Some("example/images:kept"),
        "2024-02-01T00:00:00Z",
        "test",
        shared,
    );
    let in_use = load_image_fixture(
        &home,
        None,
        "2024-03-01T00:00:00Z",
        "test",
        b"used by an inactive container",
    );
    ok(
        &home,
        &["create", "--pull=never", "--name", "inactive", &in_use],
    );
    let pending = ok(&home, &["image", "prune"]);
    assert!(pending.contains("Are you sure you want to continue? [y/N]"));
    assert!(ok(&home, &["image", "inspect", &removable]).contains(&removable));

    let pruned = ok(&home, &["image", "prune", "--force"]);
    assert!(pruned.contains(&format!("deleted: {removable}")));
    assert!(pruned.contains("Total reclaimed space: "));
    assert!(
        !cli(&home, &["image", "inspect", &removable])
            .status
            .success()
    );
    assert!(ok(&home, &["image", "inspect", &in_use]).contains(&in_use));
    assert!(ok(&home, &["image", "inspect", &kept]).contains(&kept));
    assert_eq!(fs::read_dir(home.join("layers")).unwrap().count(), 2);
    assert_eq!(fs::read_dir(home.join("configs")).unwrap().count(), 2);

    let second = ok(&home, &["image", "prune", "--all", "--force"]);
    assert!(second.contains("untagged: example/images:kept"));
    assert!(second.contains(&format!("deleted: {kept}")));
    assert!(ok(&home, &["image", "inspect", &in_use]).contains(&in_use));
    assert_eq!(fs::read_dir(home.join("layers")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(home.join("configs")).unwrap().count(), 1);
    assert!(ok(&home, &["image", "prune", "-af"]).contains("Total reclaimed space: 0B"));
}

#[test]
fn image_prune_filters_by_age_and_labels_and_accepts_an_explicit_yes() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let tags = [
        ("example/prune:eligible", "2024-01-01T00:00:00Z", "backend"),
        ("example/prune:excluded", "2024-01-02T00:00:00Z", "keep"),
        ("example/prune:new", "2024-03-01T00:00:00Z", "backend"),
    ];
    let ids: Vec<_> = tags
        .iter()
        .map(|(tag, date, label)| load_image_fixture(&home, Some(tag), date, label, tag.as_bytes()))
        .collect();
    let invalid = cli(
        &home,
        &["image", "prune", "-af", "--filter", "until=invalid"],
    );
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    assert_eq!(fs::read_dir(home.join("layers")).unwrap().count(), 3);

    let mut child = command(
        &home,
        &[
            "image",
            "prune",
            "--all",
            "--filter",
            "until=2024-02-01T00:00:00Z",
            "--filter",
            "label!=team=keep",
            "--filter",
            "label=team",
        ],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&format!("deleted: {}", ids[0])));
    assert!(!cli(&home, &["image", "inspect", &ids[0]]).status.success());
    assert!(ok(&home, &["image", "inspect", &ids[1]]).contains(&ids[1]));
    assert!(ok(&home, &["image", "inspect", &ids[2]]).contains(&ids[2]));
}

fn parse_rust_version(value: &str) -> (u64, u64, u64) {
    let mut parts = value.split('.').map(|part| part.parse::<u64>().unwrap());
    (
        parts.next().unwrap(),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[test]
fn manifest_declares_the_minimum_rust_version_of_locked_dependencies() {
    let platform = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .args(["--filter-platform", &platform, "--manifest-path"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    let declared = packages
        .iter()
        .find(|package| package["name"] == "bocker")
        .and_then(|package| package["rust_version"].as_str())
        .expect("Cargo.toml must declare package.rust-version");
    let (required, dependency) = packages
        .iter()
        .filter(|package| package["name"] != "bocker")
        .filter_map(|package| {
            let version = package["rust_version"].as_str()?;
            Some((parse_rust_version(version), package["name"].as_str()?))
        })
        .max()
        .unwrap();
    assert!(
        parse_rust_version(declared) >= required,
        "rust-version {declared} is older than {dependency}'s {required:?}"
    );
}

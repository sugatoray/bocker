use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::Path,
    process::{Command, Output},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const INDEX: &str = "application/vnd.oci.image.index.v1+json";
const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const CONFIG: &str = "application/vnd.oci.image.config.v1+json";
const LAYER: &str = "application/vnd.oci.image.layer.v1.tar+gzip";
const REF: &str = "org.opencontainers.image.ref.name";

type Files = BTreeMap<String, Vec<u8>>;

fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    }
}

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .env("PATH", "/no-external-container-engine")
        .args(args)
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

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn blob_path(descriptor: &Value) -> String {
    let digest = descriptor["digest"]
        .as_str()
        .unwrap()
        .strip_prefix("sha256:")
        .unwrap();
    format!("blobs/sha256/{digest}")
}

fn blob(files: &mut Files, media_type: &str, bytes: Vec<u8>) -> Value {
    let descriptor = json!({"mediaType": media_type, "digest": sha(&bytes), "size": bytes.len()});
    files.insert(blob_path(&descriptor), bytes);
    descriptor
}

fn append(tar: &mut tar::Builder<impl Write>, path: &str, bytes: &[u8]) {
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    header.set_cksum();
    tar.append_data(&mut header, path, bytes).unwrap();
}

fn layer(message: &str) -> (Vec<u8>, Vec<u8>) {
    let mut tar = tar::Builder::new(Vec::new());
    append(&mut tar, "message", message.as_bytes());
    let bytes = tar.into_inner().unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&bytes).unwrap();
    (bytes, gzip.finish().unwrap())
}

fn config(arch: &str, diff_id: String) -> Vec<u8> {
    // Retain noncompact JSON so the tests detect accidental config reserialization.
    serde_json::to_vec_pretty(&json!({
        "os": "linux", "architecture": arch,
        "config": {"Cmd": ["/sample"]},
        "rootfs": {"type": "layers", "diff_ids": [diff_id]}
    }))
    .unwrap()
}

fn image(files: &mut Files, arch: &str, message: &str) -> (Value, Value) {
    let (raw, encoded) = layer(message);
    let config = blob(files, CONFIG, config(arch, sha(&raw)));
    let layer = blob(files, LAYER, encoded);
    let body = json!({
        "schemaVersion": 2, "mediaType": MANIFEST,
        "config": config, "layers": [layer]
    });
    let mut descriptor = blob(files, MANIFEST, serde_json::to_vec(&body).unwrap());
    descriptor["platform"] = json!({"os": "linux", "architecture": arch});
    (descriptor, body)
}

fn index(manifests: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"schemaVersion": 2, "manifests": manifests})).unwrap()
}

fn layout(files: &mut Files, manifests: Vec<Value>) {
    files.insert(
        "oci-layout".into(),
        br#"{"imageLayoutVersion":"1.0.0"}"#.to_vec(),
    );
    files.insert("index.json".into(), index(manifests));
}

fn write_tar(path: &Path, files: &Files) {
    let mut archive = tar::Builder::new(fs::File::create(path).unwrap());
    for (name, bytes) in files {
        append(&mut archive, name, bytes);
    }
    archive.finish().unwrap();
}

fn read_tar(archive: Vec<u8>) -> Files {
    tar::Archive::new(Cursor::new(archive))
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_str().unwrap().to_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

fn checked_blob<'a>(files: &'a Files, descriptor: &Value) -> &'a [u8] {
    let bytes = &files[&blob_path(descriptor)];
    assert_eq!(descriptor["size"], bytes.len());
    assert_eq!(descriptor["digest"], sha(bytes));
    bytes
}

#[test]
fn loads_an_oci_index_and_selects_the_requested_platform() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archived = temp.path().join("multi.tar");
    let mut files = Files::new();
    let other = if host_arch() == "amd64" {
        "arm64"
    } else {
        "amd64"
    };
    let (host, host_image) = image(&mut files, host_arch(), "host rootfs");
    let (foreign, foreign_image) = image(&mut files, other, "foreign rootfs");
    let mut group = blob(&mut files, INDEX, index(vec![foreign, host]));
    group["annotations"][REF] = json!("local/multi:oci");
    layout(&mut files, vec![group]);
    write_tar(&archived, &files);
    let archived = archived.to_str().unwrap();

    assert!(ok(&home, &["load", "-i", archived]).contains("local/multi:oci"));
    let host_image_id = host_image["config"]["digest"].as_str().unwrap();
    assert!(ok(&home, &["image", "inspect", "local/multi:oci"]).contains(host_image_id));
    ok(
        &home,
        &["create", "--pull=never", "--name", "oci", "local/multi:oci"],
    );
    assert_eq!(
        fs::read(home.join("containers/oci/rootfs/message")).unwrap(),
        b"host rootfs"
    );

    let separate = temp.path().join("foreign");
    let result = Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", &separate)
        .args(["load", "--platform", &format!("linux/{other}")])
        .stdin(fs::File::open(archived).unwrap())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        ok(&separate, &["image", "inspect", "local/multi:oci"])
            .contains(foreign_image["config"]["digest"].as_str().unwrap())
    );
    assert!(!ok(&separate, &["images"]).contains(host_image_id));
    let mismatch = cli(
        &home,
        &["load", "--platform", "linux/s390x/v999", "-i", archived],
    );
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("platform"));
}

#[test]
fn saves_a_digest_checked_oci_layout_with_tags_and_preserves_image_identity() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archived = temp.path().join("docker.tar");
    let (raw, encoded) = layer("exported");
    let config = config(host_arch(), sha(&raw));
    let id = sha(&config);
    write_tar(&archived, &Files::from([
        ("manifest.json".into(), serde_json::to_vec(&json!([
            {"Config": "config.json", "RepoTags": ["local/first:oci"], "Layers": ["layer.tar"]}
        ])).unwrap()),
        ("config.json".into(), config.clone()),
        ("layer.tar".into(), encoded.clone()),
    ]));
    ok(&home, &["load", "-i", archived.to_str().unwrap()]);
    ok(&home, &["tag", &id, "local/second:oci"]);
    let result = cli(
        &home,
        &[
            "image",
            "save",
            "--format",
            "oci",
            "local/first:oci",
            "local/second:oci",
        ],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let files = read_tar(result.stdout.clone());
    let version: Value = serde_json::from_slice(&files["oci-layout"]).unwrap();
    assert_eq!(version["imageLayoutVersion"], "1.0.0");
    let index: Value = serde_json::from_slice(&files["index.json"]).unwrap();
    assert_eq!(index["schemaVersion"], 2);
    let descriptors = index["manifests"].as_array().unwrap();
    assert_eq!(descriptors.len(), 2);
    assert_eq!(descriptors[0]["annotations"][REF], "local/first:oci");
    assert_eq!(descriptors[1]["annotations"][REF], "local/second:oci");
    assert_eq!(descriptors[0]["digest"], descriptors[1]["digest"]);
    assert_eq!(descriptors[0]["platform"]["architecture"], host_arch());
    let manifest: Value = serde_json::from_slice(checked_blob(&files, &descriptors[0])).unwrap();
    assert_eq!(manifest["config"]["digest"], id);
    assert_eq!(checked_blob(&files, &manifest["config"]), config);
    assert_eq!(manifest["layers"][0]["mediaType"], LAYER);
    assert_eq!(checked_blob(&files, &manifest["layers"][0]), encoded);

    let exported = temp.path().join("exported.tar");
    fs::write(&exported, result.stdout).unwrap();
    let restored = temp.path().join("restored");
    ok(&restored, &["load", "-i", exported.to_str().unwrap()]);
    assert!(ok(&restored, &["image", "inspect", "local/second:oci"]).contains(&id));

    let docker = cli(&home, &["save", "local/first:oci"]);
    assert!(docker.status.success());
    assert!(read_tar(docker.stdout).contains_key("manifest.json"));
}

#[test]
fn rejects_corrupted_oci_descriptors_and_blobs_without_registering_any_image() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let archived = temp.path().join("oci.tar");
    let mut files = Files::new();
    let (mut original, _) = image(&mut files, host_arch(), "existing image");
    original["annotations"][REF] = json!("local/image:oci");
    layout(&mut files, vec![original]);
    write_tar(&archived, &files);
    let archived = archived.to_str().unwrap();
    ok(&home, &["load", "-i", archived]);
    let before = fs::read(home.join("images.json")).unwrap();
    let layers = fs::read_dir(home.join("layers")).unwrap().count();
    let (mut newer, _) = image(&mut files, host_arch(), "replacement image");
    newer["annotations"][REF] = json!("local/image:oci");
    let (mut bad, manifest) = image(&mut files, host_arch(), "broken image");
    bad["annotations"][REF] = json!("local/broken:oci");
    layout(&mut files, vec![newer.clone(), bad.clone()]);
    for corrupt in [
        blob_path(&bad),
        blob_path(&manifest["config"]),
        blob_path(&manifest["layers"][0]),
    ] {
        let mut modified = files.clone();
        modified.get_mut(&corrupt).unwrap()[0] ^= 1;
        write_tar(Path::new(archived), &modified);
        let result = cli(&home, &["load", "-i", archived]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("digest mismatch"));
        assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
        assert_eq!(fs::read_dir(home.join("layers")).unwrap().count(), layers);
    }
    bad["size"] = json!(bad["size"].as_u64().unwrap() + 1);
    layout(&mut files, vec![newer, bad]);
    write_tar(Path::new(archived), &files);
    let result = cli(&home, &["load", "-i", archived]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("size mismatch"));
    assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
}

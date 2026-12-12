use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Output},
    thread,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn cli(home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .args(args)
        .output()
        .unwrap()
}

fn output(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn builds_a_scratch_image_from_the_context() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nWORKDIR /app\nCOPY . .\nENV EXAMPLE=one\nCMD [\"/app/program\"]\n",
    )
    .unwrap();
    fs::write(context.join(".dockerignore"), "private\n").unwrap();
    fs::write(context.join("program"), "executable fixture").unwrap();
    fs::write(context.join("private"), "excluded").unwrap();
    output(cli(
        &home,
        &["build", "-t", "local:latest", context.to_str().unwrap()],
    ));
    output(cli(&home, &["create", "--name", "check", "local:latest"]));
    let bundle = home.join("containers/check");
    assert_eq!(
        fs::read_to_string(bundle.join("rootfs/app/program")).unwrap(),
        "executable fixture"
    );
    assert!(!bundle.join("rootfs/app/private").exists());
    let spec: Value =
        serde_json::from_slice(&fs::read(bundle.join("config.json")).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/app/program"]));
    assert!(
        spec["process"]["env"]
            .as_array()
            .unwrap()
            .contains(&json!("EXAMPLE=one"))
    );
}

#[test]
fn compose_config_preserves_service_options_and_rejects_cycles() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let file = root.path().join("compose.yaml");
    fs::write(&file, "services:\n  web:\n    image: example:latest\n    ports: ['127.0.0.1:8080:80']\n    environment: { MODE: dev }\n    depends_on: [db]\n  db:\n    image: example:latest\n").unwrap();
    let result = output(cli(
        &home,
        &["compose", "-f", file.to_str().unwrap(), "config"],
    ));
    assert!(result.contains("127.0.0.1:8080:80"));
    assert!(result.contains("MODE"));
    fs::write(
        &file,
        "services:\n  db: { image: example, volumes: ['data:/data'] }\nvolumes:\n  data: {}\n",
    )
    .unwrap();
    assert!(
        output(cli(
            &home,
            &["compose", "-f", file.to_str().unwrap(), "config"]
        ))
        .contains("data:/data")
    );
    fs::write(&file, "services:\n  web: { image: example, depends_on: [db] }\n  db: { image: example, depends_on: [web] }\n").unwrap();
    let error = cli(&home, &["compose", "-f", file.to_str().unwrap(), "config"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("cycle"));
}

#[test]
fn invalid_publish_mapping_fails_before_image_lookup() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let result = cli(&home, &["create", "-p", "80:bad", "missing"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid container port"));
}

fn registry(commands: &[&str]) -> (String, thread::JoinHandle<()>) {
    let configurations = commands
        .iter()
        .map(|command| {
            let architecture = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                other => other,
            };
            let config = serde_json::to_vec(&json!({
                "os": "linux", "architecture": architecture,
                "rootfs": {"type": "layers", "diff_ids": []},
                "config": {"Cmd": [command]}
            }))
            .unwrap();
            let digest = format!("sha256:{:x}", Sha256::digest(&config));
            let manifest = serde_json::to_vec(&json!({
                "schemaVersion": 2, "config": {"digest": digest, "size": config.len()}, "layers": []
            }))
            .unwrap();
            (digest, manifest, config)
        })
        .collect::<Vec<_>>();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for (digest, manifest, config) in configurations {
            for (expected, body) in [
                (String::from("/v2/test/manifests/latest"), manifest),
                (format!("/v2/test/blobs/{digest}"), config),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                assert!(String::from_utf8_lossy(&request).starts_with(&format!("GET {expected} ")));
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(&body).unwrap();
            }
        }
    });
    (format!("{addr}/test"), server)
}

#[test]
fn pulls_a_digest_verified_linux_image_from_a_registry() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/program"]);
    output(cli(
        &home,
        &["image", "pull", "--insecure-registry", &image],
    ));
    server.join().unwrap();
    assert!(output(cli(&home, &["images"])).contains(&format!("{image}:latest")));
}

#[test]
fn create_pulls_missing_images_and_reuses_the_local_copy() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/program"]);
    output(cli(
        &home,
        &["create", "--insecure-registry", "--name", "first", &image],
    ));
    server.join().unwrap();
    output(cli(
        &home,
        &["create", "--insecure-registry", "--name", "cached", &image],
    ));
    let bundle = home.join("containers/cached/config.json");
    let spec: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/program"]));
}

#[test]
fn always_refreshes_an_image_and_pull_never_uses_only_local_data() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/original", "/refreshed"]);
    let missing = cli(
        &home,
        &["run", "--pull=never", "--insecure-registry", &image],
    );
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("not loaded"));
    assert!(!output(cli(&home, &["images"])).contains(&image));

    output(cli(&home, &["pull", "--insecure-registry", &image]));
    output(cli(
        &home,
        &[
            "create",
            "--pull=always",
            "--insecure-registry",
            "--name",
            "fresh",
            &image,
        ],
    ));
    server.join().unwrap();
    output(cli(
        &home,
        &["create", "--pull=never", "--name", "local", &image],
    ));
    let bundle = home.join("containers/local/config.json");
    let spec: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/refreshed"]));
}

fn serve_archive(body: Vec<u8>, response: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(request.starts_with(b"GET /rootfs.tar HTTP/1.1\r\n"));
        write!(
            socket,
            "HTTP/1.1 {response}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        socket.write_all(&body).unwrap();
    });
    (format!("http://{addr}/rootfs.tar"), server)
}

#[test]
fn imports_an_http_archive_and_preserves_tags_on_download_errors() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let mut archive = tar::Builder::new(Vec::new());
    let data = b"downloaded filesystem";
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "message", &data[..])
        .unwrap();
    let archive = archive.into_inner().unwrap();
    let (url, server) = serve_archive(archive, "200 OK");
    output(cli(
        &home,
        &["import", "-c", "CMD /sample", &url, "local/downloaded"],
    ));
    server.join().unwrap();
    let history = output(cli(
        &home,
        &["history", "--format", "json", "local/downloaded"],
    ));
    let row: Value = serde_json::from_str(history.trim()).unwrap();
    assert_eq!(row["Comment"], format!("Imported from {url}"));
    output(cli(
        &home,
        &[
            "create",
            "--pull=never",
            "--name",
            "downloaded",
            "local/downloaded",
        ],
    ));
    assert_eq!(
        fs::read(home.join("containers/downloaded/rootfs/message")).unwrap(),
        data
    );

    let before = fs::read(home.join("images.json")).unwrap();
    for (body, status, expected) in [
        (b"not found".to_vec(), "404 Not Found", "404"),
        (
            b"invalid tar".to_vec(),
            "200 OK",
            "invalid root filesystem archive",
        ),
    ] {
        let (url, server) = serve_archive(body, status);
        let result = cli(&home, &["import", &url, "local/downloaded"]);
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "{error}"
        );
        server.join().unwrap();
        assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
    }
}

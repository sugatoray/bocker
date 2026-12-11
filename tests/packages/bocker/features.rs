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
    let result = cli(root.path(), &["create", "-p", "80:bad", "missing"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid container port"));
}

#[test]
fn pulls_a_digest_verified_linux_image_from_a_registry() {
    let root = tempfile::tempdir().unwrap();
    let config = serde_json::to_vec(&json!({"os":"linux","architecture":"amd64","rootfs":{"type":"layers","diff_ids":[]},"config":{"Cmd":["/program"]}})).unwrap();
    let digest = format!("sha256:{:x}", Sha256::digest(&config));
    let manifest = serde_json::to_vec(
        &json!({"schemaVersion":2,"config":{"digest":digest,"size":config.len()},"layers":[]}),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for (expected, body) in [
            (String::from("/v2/test/manifests/latest"), manifest),
            (format!("/v2/test/blobs/{digest}"), config),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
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
    });
    let name = format!("{addr}/test:latest");
    output(cli(root.path(), &["pull", "--insecure-registry", &name]));
    assert!(output(cli(root.path(), &["images"])).contains(&name));
}

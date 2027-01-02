use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::{
    Agent, Body,
    http::{Request, Response},
};
use url::Url;

const BASIC: &str = "Basic YnVpbGRlcjpmaXh0dXJlLXBhc3N3b3Jk";
const PASSWORD: &[u8] = b"fixture-password\n";
const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";

fn command(home: &Path) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_bocker"));
    // Keep the developer's Docker credentials out of authentication checks.
    process
        .env("BOCKER_HOME", home)
        .env("BOCKER_CREDENTIAL_STORE", "file")
        .env("DOCKER_CONFIG", home.join("no-docker-config"));
    process
}

fn cli(home: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    run_cli(command(home), args, input)
}

fn run_cli(mut command: Command, args: &[&str], input: Option<&[u8]>) -> Output {
    let mut child = command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        let _ = child.stdin.take().unwrap().write_all(input);
    }
    child.wait_with_output().unwrap()
}

fn ok(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn add_user(home: &Path) {
    ok(cli(
        home,
        &["registry", "user", "add", "builder", "--password-stdin"],
        Some(PASSWORD),
    ));
}

struct Server {
    child: Child,
    url: Url,
}

impl Server {
    fn start(home: &Path, port: u16) -> Self {
        let server = Self::start_with(home, port, &[]);
        assert_eq!(server.url.host_str(), Some("127.0.0.1"));
        assert_eq!(server.url.scheme(), "http");
        server
    }

    fn start_with(home: &Path, port: u16, args: &[&str]) -> Self {
        let mut child = command(home)
            .args(["registry", "serve"])
            .args(args)
            .env("BOCKER_REGISTRY_PORT", port.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        if stdout.read_line(&mut line).unwrap() == 0 {
            let mut error = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut error)
                .unwrap();
            child.wait().unwrap();
            panic!("registry failed to start: {error}");
        }
        let url = Url::parse(line.split_whitespace().last().unwrap()).unwrap();
        if port != 0 {
            assert_eq!(url.port_or_known_default(), Some(port));
        } else {
            assert_ne!(url.port_or_known_default(), Some(5000));
        }
        Self { child, url }
    }

    fn authority(&self) -> String {
        format!(
            "{}:{}",
            self.url.host_str().unwrap(),
            self.url.port().unwrap()
        )
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        authorize: bool,
        headers: &[(&str, &str)],
        bytes: &[u8],
    ) -> Response<Body> {
        let agent: Agent = Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into();
        let mut request = Request::builder()
            .method(method)
            .uri(self.url.join(path).unwrap().as_str());
        if authorize {
            request = request.header("Authorization", BASIC);
        }
        for (header, value) in headers {
            request = request.header(*header, *value);
        }
        if bytes.is_empty() {
            agent.run(request.body(()).unwrap()).unwrap()
        } else {
            agent.run(request.body(bytes).unwrap()).unwrap()
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn create_image(root: &Path, home: &Path, reference: &str) -> String {
    let context = root.join("context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY payload /payload\nCMD [\"/payload\"]\nLABEL environment=test\n",
    )
    .unwrap();
    fs::write(context.join("payload"), b"persistent registry test").unwrap();
    ok(cli(
        home,
        &["build", "-t", reference, context.to_str().unwrap()],
        None,
    ));
    image_id(home, reference)
}

fn image_id(home: &Path, reference: &str) -> String {
    let info: Value =
        serde_json::from_str(&ok(cli(home, &["image", "inspect", reference], None))).unwrap();
    info[0]["Id"].as_str().unwrap().to_owned()
}

fn login(home: &Path, server: &Server) {
    ok(cli(
        home,
        &[
            "login",
            "--insecure-registry",
            "-u",
            "builder",
            "--password-stdin",
            &server.authority(),
        ],
        Some(PASSWORD),
    ));
}

/// A new password takes effect while the registry runs, and keeps the grants.
/// A mistyped name makes no account.
#[test]
fn replaces_the_password_of_an_existing_account_only() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    add_user(&home);
    ok(cli(
        &home,
        &[
            "registry",
            "user",
            "grant",
            "builder",
            "team/tool",
            "--role",
            "read",
        ],
        None,
    ));
    let server = Server::start(&home, 0);
    let status = || {
        server
            .request("GET", "/v2/", true, &[], &[])
            .status()
            .as_u16()
    };
    assert_eq!(status(), 200);

    let change = |name: &str, password: &[u8]| {
        let args = ["registry", "user", "password", name, "--password-stdin"];
        cli(&home, &args, Some(password))
    };
    let unknown = change("bulider", b"another");
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("unknown registry user bulider"),
        "{unknown:?}"
    );
    assert!(!change("builder", b"\n").status.success());
    assert_eq!(status(), 200);

    let grants = fs::read_to_string(home.join("registry/access.json")).unwrap();
    ok(change("builder", b"another"));
    assert_eq!(status(), 401);
    ok(change("builder", PASSWORD));
    assert_eq!(status(), 200);
    assert_eq!(
        fs::read_to_string(home.join("registry/access.json")).unwrap(),
        grants
    );
    let users = fs::read_to_string(home.join("registry/users.json")).unwrap();
    assert!(!users.contains("bulider"), "{users}");
}

#[test]
fn serves_on_the_shell_port_and_preserves_an_authenticated_image_across_restart() {
    let temp = tempfile::tempdir().unwrap();
    let registry_home = temp.path().join("registry");
    let source = temp.path().join("source");
    let restored = temp.path().join("restored");
    add_user(&registry_home);
    let users = fs::read_to_string(registry_home.join("registry/users.json")).unwrap();
    assert!(users.contains("$argon2id$"));
    assert!(!users.contains("fixture-password"));
    let server = Server::start(&registry_home, 0);
    assert_eq!(server.request("GET", "/v2/", false, &[], &[]).status(), 401);
    assert_eq!(server.request("GET", "/v2/", true, &[], &[]).status(), 200);
    let reference = format!("{}/team/tool:test", server.authority());
    let before = create_image(temp.path(), &source, &reference);
    login(&source, &server);
    ok(cli(
        &source,
        &["push", "--insecure-registry", &reference],
        None,
    ));
    let port = server.url.port().unwrap();
    drop(server);

    let server = Server::start(&registry_home, port);
    let tags = server.request("GET", "/v2/team/tool/tags/list", true, &[], &[]);
    assert_eq!(tags.status(), 200);
    login(&restored, &server);
    ok(cli(
        &restored,
        &["pull", "--insecure-registry", &reference],
        None,
    ));
    assert_eq!(image_id(&restored, &reference), before);
    ok(cli(
        &restored,
        &["create", "--pull=never", "--name", "restored", &reference],
        None,
    ));
    assert_eq!(
        fs::read(restored.join("containers/restored/rootfs/payload")).unwrap(),
        b"persistent registry test"
    );
}

/// Docker tries HTTPS first, and falls back to HTTP when the answer starts
/// with `HTTP/`. Without an answer, it waits for 10 seconds on each try.
#[test]
fn http_answers_a_tls_attempt_at_once_and_still_serves_http() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(&temp.path().join("registry"), 0);
    // A client that says nothing must not hold up the others.
    let silent = TcpStream::connect(server.authority()).unwrap();

    let mut client = TcpStream::connect(server.authority()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    // A record with a ClientHello of 512 bytes, without a line end in it.
    let mut hello = vec![0x16, 3, 1, 2, 0, 1, 0, 1, 0xfc, 3, 3];
    hello.resize(5 + 512, 0xaa);
    client.write_all(&hello).unwrap();
    let mut answer = String::new();
    client
        .read_to_string(&mut answer)
        .expect("an answer and the end of the connection");
    assert!(
        answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{answer:?}"
    );
    assert!(answer.contains("HTTP, not HTTPS"), "{answer:?}");

    // One byte isn't enough to tell, and requests share a connection.
    let mut client = TcpStream::connect(server.authority()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    for close in ["", "Connection: close\r\n"] {
        client.write_all(b"G").unwrap();
        thread::sleep(Duration::from_millis(20));
        write!(client, "ET /v2/ HTTP/1.1\r\nHost: registry\r\n{close}\r\n").unwrap();
    }
    let mut answers = String::new();
    client.read_to_string(&mut answers).unwrap();
    assert_eq!(answers.matches("HTTP/1.1 401").count(), 2, "{answers}");
    drop(silent);
}

#[test]
fn rejects_missing_blobs_bad_upload_ranges_and_digest_mismatches() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("server");
    add_user(&home);
    let server = Server::start(&home, 0);
    let payload = b"registry blob payload";
    let digest = format!("sha256:{:x}", Sha256::digest(payload));
    let json = serde_json::to_vec(&json!({
        "schemaVersion":2, "mediaType": MANIFEST,
        "config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":digest,"size":payload.len()},
        "layers":[]
    })).unwrap();
    let uri = "/v2/team/test/manifests/latest";
    let response = server.request("PUT", uri, true, &[("Content-Type", MANIFEST)], &json);
    assert_eq!(response.status(), 400);
    let response = server.request("GET", uri, true, &[], &[]);
    assert_eq!(response.status(), 404);
    let upload = server.request("POST", "/v2/team/test/blobs/uploads/", true, &[], &[]);
    assert_eq!(upload.status(), 202);
    let location = upload.headers()["location"].to_str().unwrap();
    let response = server.request("PATCH", location, true, &[("Content-Range", "2-4")], b"bad");
    assert_eq!(response.status(), 416);
    let response = server.request(
        "PATCH",
        location,
        true,
        &[("Content-Range", "0-7")],
        &payload[..8],
    );
    assert_eq!(response.status(), 202);
    let wrong = format!("sha256:{}", "0".repeat(64));
    let invalid = format!("{location}?digest={wrong}");
    assert_eq!(
        server
            .request("PUT", &invalid, true, &[], &payload[8..])
            .status(),
        400
    );
    let target = format!("{location}?digest={digest}");
    assert_eq!(
        server
            .request("PUT", &target, true, &[], &payload[8..])
            .status(),
        201
    );
    let path = format!("/v2/team/test/blobs/{digest}");
    let mut blob = server
        .request("GET", &path, true, &[], &[])
        .into_body()
        .into_reader();
    let mut actual = Vec::new();
    blob.read_to_end(&mut actual).unwrap();
    assert_eq!(actual, payload);
}

#[test]
fn dashboard_serves_bundled_assets_and_protects_live_repository_details() {
    let temp = tempfile::tempdir().unwrap();
    let registry = temp.path().join("registry");
    let source = temp.path().join("source");
    add_user(&registry);
    let server = Server::start(&registry, 0);
    let mut page = server.request("GET", "/", false, &[], &[]);
    assert_eq!(page.status(), 200);
    assert!(
        page.body_mut()
            .read_to_string()
            .unwrap()
            .contains("Bocker Registry")
    );
    assert_eq!(
        server
            .request("GET", "/registry.js", false, &[], &[])
            .status(),
        200
    );
    let unauthenticated = server.request("GET", "/api/repositories", false, &[], &[]);
    assert_eq!(unauthenticated.status(), 401);
    assert!(!unauthenticated.headers().contains_key("www-authenticate"));

    let reference = format!("{}/team/tool:test", server.authority());
    let expected = create_image(temp.path(), &source, &reference);
    login(&source, &server);
    ok(cli(
        &source,
        &["push", "--insecure-registry", &reference],
        None,
    ));

    let mut catalog = server.request("GET", "/api/repositories", true, &[], &[]);
    assert_eq!(catalog.status(), 200);
    let catalog: Value = serde_json::from_reader(catalog.body_mut().as_reader()).unwrap();
    assert_eq!(catalog["repositories"][0]["name"], "team/tool");
    let tag = &catalog["repositories"][0]["tags"][0];
    assert_eq!(tag["name"], "test");
    let mut details = server.request(
        "GET",
        "/api/image?repository=team%2Ftool&tag=test",
        true,
        &[],
        &[],
    );
    assert_eq!(details.status(), 200);
    let details: Value = serde_json::from_reader(details.body_mut().as_reader()).unwrap();
    assert_eq!(details["digest"], tag["digest"]);
    assert_eq!(details["variants"][0]["imageId"], expected);
    assert_eq!(details["variants"][0]["labels"]["environment"], "test");
    assert_eq!(details["variants"][0]["layers"], 1);
}

#[test]
fn deleting_a_tag_keeps_other_tags_and_digest_pulls() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    let source = temp.path().join("source");
    let restored = temp.path().join("restored");
    add_user(&home);
    let server = Server::start(&home, 0);
    let reference = format!("{}/team/tool:old", server.authority());
    let kept = format!("{}/team/tool:keep", server.authority());
    let before = create_image(temp.path(), &source, &reference);
    login(&source, &server);
    ok(cli(&source, &["tag", &reference, &kept], None));
    for reference in [&reference, &kept] {
        ok(cli(
            &source,
            &["push", "--insecure-registry", reference],
            None,
        ));
    }

    let old = "/v2/team/tool/manifests/old";
    let manifest = server.request("HEAD", old, true, &[], &[]);
    let digest = manifest.headers()["docker-content-digest"]
        .to_str()
        .unwrap();
    let by_digest = format!("/v2/team/tool/manifests/{digest}");
    assert_eq!(server.request("DELETE", old, false, &[], &[]).status(), 401);
    assert_eq!(
        server
            .request("DELETE", &by_digest, true, &[], &[])
            .status(),
        405
    );
    let dashboard = "/api/image?repository=team%2Ftool&tag=old";
    let stale = format!("\"sha256:{}\"", "0".repeat(64));
    let response = server.request("DELETE", dashboard, false, &[], &[]);
    assert_eq!(response.status(), 401);
    assert!(!response.headers().contains_key("www-authenticate"));
    assert_eq!(
        server
            .request("DELETE", dashboard, true, &[("If-Match", &stale)], &[])
            .status(),
        412
    );
    assert_eq!(server.request("GET", old, true, &[], &[]).status(), 200);
    assert_eq!(server.request("DELETE", old, true, &[], &[]).status(), 202);
    assert_eq!(server.request("GET", old, true, &[], &[]).status(), 404);
    assert_eq!(server.request("DELETE", old, true, &[], &[]).status(), 404);
    let port = server.url.port().unwrap();
    drop(server);

    let server = Server::start(&home, port);
    assert_eq!(server.request("GET", old, true, &[], &[]).status(), 404);
    assert_eq!(
        server.request("GET", &by_digest, true, &[], &[]).status(),
        200
    );
    let mut tags = server.request("GET", "/v2/team/tool/tags/list", true, &[], &[]);
    let tags: Value = serde_json::from_reader(tags.body_mut().as_reader()).unwrap();
    assert_eq!(tags["tags"], json!(["keep"]));
    login(&restored, &server);
    ok(cli(
        &restored,
        &["pull", "--insecure-registry", &kept],
        None,
    ));
    assert_eq!(image_id(&restored, &kept), before);
}

#[test]
fn gc_reports_and_reclaims_unreferenced_content_while_preserving_indexes_and_uploads() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    let source = temp.path().join("source");
    let restored = temp.path().join("restored");
    add_user(&home);
    let server = Server::start(&home, 0);
    let gone = format!("{}/team/old:release", server.authority());
    let kept = format!("{}/team/kept:platform", server.authority());
    let before = create_image(temp.path(), &source, &gone);
    login(&source, &server);
    ok(cli(&source, &["tag", &gone, &kept], None));
    for reference in [&gone, &kept] {
        ok(cli(
            &source,
            &["push", "--insecure-registry", reference],
            None,
        ));
    }
    let child = "/v2/team/kept/manifests/platform";
    let mut response = server.request("GET", child, true, &[], &[]);
    let manifest = response.headers()["docker-content-digest"]
        .to_str()
        .unwrap()
        .to_owned();
    let content = response.body_mut().read_to_vec().unwrap();
    let document: Value = serde_json::from_slice(&content).unwrap();
    let layer = document["layers"][0]["digest"].as_str().unwrap();
    const INDEX: &str = "application/vnd.oci.image.index.v1+json";
    let index = serde_json::to_vec(&json!({
        "schemaVersion":2, "mediaType":INDEX,
        "manifests":[{"mediaType": MANIFEST, "digest":manifest, "size":content.len(),
                      "platform":{"os":"linux","architecture":std::env::consts::ARCH.replace("x86_64","amd64")}}]
    })).unwrap();
    let collection = "/v2/team/kept/manifests/collection";
    assert_eq!(
        server
            .request("PUT", collection, true, &[("Content-Type", INDEX)], &index)
            .status(),
        201
    );
    assert_eq!(
        server.request("DELETE", child, true, &[], &[]).status(),
        202
    );
    assert_eq!(
        server
            .request("DELETE", "/v2/team/old/manifests/release", true, &[], &[])
            .status(),
        202
    );

    let data = b"unreferenced blob";
    let orphan = format!("sha256:{:x}", Sha256::digest(data));
    let target = format!("/v2/team/old/blobs/uploads/?digest={orphan}");
    assert_eq!(
        server.request("POST", &target, true, &[], data).status(),
        201
    );
    let upload = server.request("POST", "/v2/team/new/blobs/uploads/", true, &[], &[]);
    let location = upload.headers()["location"].to_str().unwrap();
    let pending = b"unfinished upload";
    assert_eq!(
        server
            .request("PATCH", location, true, &[], &pending[..5])
            .status(),
        202
    );
    let port = server.url.port().unwrap();
    let busy = cli(&home, &["registry", "gc"], None);
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("already in use"));
    drop(server);

    let directory = home.join("registry");
    let orphan_file = directory.join("blobs/sha256").join(&orphan[7..]);
    let unindexed = b"interrupted before catalog update";
    let unindexed_path = directory
        .join("blobs/sha256")
        .join(format!("{:x}", Sha256::digest(unindexed)));
    fs::write(&unindexed_path, unindexed).unwrap();
    let previous_index = fs::read(directory.join("index.json")).unwrap();
    let bytes = data.len() + unindexed.len();
    let preview = ok(cli(&home, &["registry", "gc", "--dry-run"], None));
    assert!(
        preview.contains(&format!("2 blobs ({bytes} bytes)")),
        "{preview}"
    );
    assert_eq!(
        fs::read(directory.join("index.json")).unwrap(),
        previous_index
    );
    assert!(orphan_file.is_file() && unindexed_path.is_file());
    let applied = ok(cli(&home, &["registry", "gc"], None));
    assert!(
        applied.contains(&format!("2 blobs ({bytes} bytes)")),
        "{applied}"
    );
    assert!(!orphan_file.exists() && !unindexed_path.exists());
    let repeat = ok(cli(&home, &["registry", "gc", "--dry-run"], None));
    assert!(repeat.contains("0 blobs (0 bytes)"), "{repeat}");

    let server = Server::start(&home, port);
    let path = format!("/v2/team/kept/manifests/{manifest}");
    assert_eq!(server.request("GET", &path, true, &[], &[]).status(), 200);
    let path = format!("/v2/team/old/manifests/{manifest}");
    assert_eq!(server.request("GET", &path, true, &[], &[]).status(), 404);
    let path = format!("/v2/team/old/blobs/{layer}");
    assert_eq!(server.request("GET", &path, true, &[], &[]).status(), 404);
    let path = format!("/v2/team/kept/blobs/{layer}");
    assert_eq!(server.request("GET", &path, true, &[], &[]).status(), 200);
    let digest = format!("sha256:{:x}", Sha256::digest(pending));
    let target = format!("{location}?digest={digest}");
    assert_eq!(
        server
            .request("PUT", &target, true, &[], &pending[5..])
            .status(),
        201
    );
    login(&restored, &server);
    let reference = format!("{}/team/kept:collection", server.authority());
    ok(cli(
        &restored,
        &["pull", "--insecure-registry", &reference],
        None,
    ));
    assert_eq!(image_id(&restored, &reference), before);
}

#[test]
fn gc_leaves_files_alone_when_a_tagged_manifest_is_corrupt() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    let source = temp.path().join("source");
    add_user(&home);
    let server = Server::start(&home, 0);
    let reference = format!("{}/team/tool:keep", server.authority());
    create_image(temp.path(), &source, &reference);
    login(&source, &server);
    ok(cli(
        &source,
        &["push", "--insecure-registry", &reference],
        None,
    ));
    let manifest = server.request("HEAD", "/v2/team/tool/manifests/keep", true, &[], &[]);
    let digest = manifest.headers()["docker-content-digest"]
        .to_str()
        .unwrap();
    drop(server);

    let directory = home.join("registry");
    let blob = directory.join("blobs/sha256").join(&digest[7..]);
    let mut bytes = fs::read(&blob).unwrap();
    bytes.push(b' ');
    fs::write(blob, bytes).unwrap();
    let data = b"orphan";
    let orphan_file = directory
        .join("blobs/sha256")
        .join(format!("{:x}", Sha256::digest(data)));
    fs::write(&orphan_file, data).unwrap();
    let previous_index = fs::read(directory.join("index.json")).unwrap();
    let result = cli(&home, &["registry", "gc"], None);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains(digest));
    assert_eq!(
        fs::read(directory.join("index.json")).unwrap(),
        previous_index
    );
    assert_eq!(fs::read(orphan_file).unwrap(), data);
}

struct Certificates {
    ca: PathBuf,
    cert: PathBuf,
    key: PathBuf,
}

impl Certificates {
    fn generate(dir: &Path) -> Self {
        let openssl = |args: &[&str]| {
            ok(Command::new("openssl")
                .current_dir(dir)
                .args(args)
                .output()
                .expect("OpenSSL CLI is required by the registry HTTPS test"));
        };
        openssl(&[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=Bocker registry test CA",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
            "-keyout",
            "ca.key",
            "-out",
            "ca.crt",
        ]);
        openssl(&[
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            "/CN=localhost",
            "-keyout",
            "server.key",
            "-out",
            "server.csr",
        ]);
        fs::write(
            dir.join("extensions"),
            "subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n",
        )
        .unwrap();
        openssl(&[
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca.crt",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            "extensions",
            "-out",
            "server.crt",
        ]);
        Self {
            ca: dir.join("ca.crt"),
            cert: dir.join("server.crt"),
            key: dir.join("server.key"),
        }
    }

    fn cli(&self, home: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
        let mut cmd = command(home);
        cmd.env("SSL_CERT_FILE", &self.ca);
        run_cli(cmd, args, input)
    }

    fn start(&self, home: &Path, listen: &str) -> Server {
        Server::start_with(
            home,
            0,
            &[
                "--listen",
                listen,
                "--tls-cert",
                self.cert.to_str().unwrap(),
                "--tls-key",
                self.key.to_str().unwrap(),
            ],
        )
    }
}

#[test]
fn https_serves_dashboard_and_round_trips_an_image_with_a_trusted_certificate() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    let source = temp.path().join("source");
    let restored = temp.path().join("restored");
    let certificates = Certificates::generate(temp.path());
    add_user(&home);
    let mut server = certificates.start(&home, "0.0.0.0");
    assert_eq!(server.url.scheme(), "https");
    assert_eq!(server.url.host_str(), Some("0.0.0.0"));
    server.url.set_host(Some("127.0.0.1")).unwrap();
    let authority = server.authority();
    let reference = format!("{authority}/team/tool:release");
    let before = create_image(temp.path(), &source, &reference);

    let args = ["login", &authority, "-u", "builder", "--password-stdin"];
    let untrusted = cli(&source, &args, Some(PASSWORD));
    assert!(!untrusted.status.success());
    assert!(String::from_utf8_lossy(&untrusted.stderr).contains("UnknownIssuer"));
    let agent: Agent = Agent::config_builder()
        .proxy(None)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::Specific(
                    vec![
                        ureq::tls::Certificate::from_pem(&fs::read(&certificates.ca).unwrap())
                            .unwrap()
                            .to_owned(),
                    ]
                    .into(),
                ))
                .build(),
        )
        .build()
        .into();
    let mut page = agent.get(server.url.as_str()).call().unwrap();
    assert!(
        page.body_mut()
            .read_to_string()
            .unwrap()
            .contains("Bocker Registry")
    );
    ok(certificates.cli(&source, &args, Some(PASSWORD)));
    let denied = certificates.cli(&source, &["push", &reference], None);
    assert!(
        !denied.status.success(),
        "HTTPS registry accepted an ungranted push"
    );
    assert!(String::from_utf8_lossy(&denied.stderr).contains("403"));
    grant(&home, "builder", "team/tool", "write");
    ok(certificates.cli(&source, &["push", &reference], None));
    ok(certificates.cli(&restored, &args, Some(PASSWORD)));
    ok(certificates.cli(&restored, &["pull", &reference], None));
    assert_eq!(image_id(&restored, &reference), before);
}

#[test]
fn https_rejects_invalid_keys_and_plaintext_network_listeners() {
    let temp = tempfile::tempdir().unwrap();
    let certificates = Certificates::generate(temp.path());
    let home = temp.path().join("registry");
    let invalid_key = temp.path().join("invalid.key");
    fs::write(&invalid_key, "invalid key").unwrap();
    let wrong_key = temp.path().join("ca.key");
    let failures = [
        (vec!["--listen", "0.0.0.0"], "TLS"),
        (
            vec!["--tls-cert", certificates.cert.to_str().unwrap()],
            "--tls-key",
        ),
        (
            vec![
                "--tls-cert",
                certificates.cert.to_str().unwrap(),
                "--tls-key",
                invalid_key.to_str().unwrap(),
            ],
            "private key",
        ),
        (
            vec![
                "--tls-cert",
                certificates.cert.to_str().unwrap(),
                "--tls-key",
                wrong_key.to_str().unwrap(),
            ],
            "key",
        ),
    ];
    for (options, expected) in failures {
        let mut args = vec!["registry", "serve", "--port", "0"];
        args.extend(options);
        let result = cli(&home, &args, None);
        assert!(!result.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains(expected) && !error.contains("panicked"),
            "{error}"
        );
    }
}

fn grant(home: &Path, user: &str, repo: &str, role: &str) {
    ok(cli(
        home,
        &["registry", "user", "grant", user, repo, "--role", role],
        None,
    ));
}

#[test]
fn grants_limit_repository_visibility_and_mutation_and_apply_to_running_servers() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("registry");
    let source = temp.path().join("source");
    let restored = temp.path().join("restored");
    add_user(&home);
    for user in ["reader", "writer"] {
        ok(cli(
            &home,
            &["registry", "user", "add", user, "--password-stdin"],
            Some(PASSWORD),
        ));
    }
    let server = Server::start(&home, 0);
    let reference = format!("{}/team/tool:release", server.authority());
    let private = format!("{}/team/tool-private:release", server.authority());
    let image = create_image(temp.path(), &source, &reference);
    ok(cli(&source, &["tag", &reference, &private], None));
    login(&source, &server);
    for reference in [&reference, &private] {
        ok(cli(
            &source,
            &["push", "--insecure-registry", reference],
            None,
        ));
    }
    grant(&home, "reader", "team/tool", "read");
    grant(&home, "writer", "team/tool", "write");

    let request = |user: &str, method, path, headers: &[(&str, &str)]| {
        let token = format!(
            "Basic {}",
            STANDARD.encode(format!("{user}:fixture-password"))
        );
        let mut headers = headers.to_vec();
        headers.push(("Authorization", &token));
        server.request(method, path, false, &headers, &[])
    };
    let tag = "/v2/team/tool/manifests/release";
    let dashboard = "/api/image?repository=team%2Ftool&tag=release";
    let mut response = request("reader", "GET", "/v2/_catalog", &[]);
    let value: Value = serde_json::from_reader(response.body_mut().as_reader()).unwrap();
    assert_eq!(value["repositories"], json!(["team/tool"]));
    let mut response = request("reader", "GET", "/api/repositories", &[]);
    let value: Value = serde_json::from_reader(response.body_mut().as_reader()).unwrap();
    assert_eq!(value["repositories"].as_array().unwrap().len(), 1);
    assert_eq!(value["repositories"][0]["name"], "team/tool");
    let mut response = request("reader", "GET", dashboard, &[]);
    let value: Value = serde_json::from_reader(response.body_mut().as_reader()).unwrap();
    assert_eq!(value["canDelete"], false);
    let etag = format!("\"{}\"", value["digest"].as_str().unwrap());

    for (method, path) in [
        ("GET", "/v2/team/tool-private/tags/list"),
        ("GET", "/v2/team/tool-private/manifests/release"),
        (
            "GET",
            "/api/image?repository=team%2Ftool-private&tag=release",
        ),
        ("POST", "/v2/team/tool/blobs/uploads/"),
        ("GET", "/v2/team/tool/blobs/uploads/1234"),
        ("PATCH", "/v2/team/tool/blobs/uploads/1234"),
        ("PUT", "/v2/team/tool/blobs/uploads/1234"),
        ("DELETE", "/v2/team/tool/blobs/uploads/1234"),
        ("PUT", tag),
        ("DELETE", tag),
        ("DELETE", dashboard),
    ] {
        assert_eq!(
            request("reader", method, path, &[("If-Match", &etag)]).status(),
            403,
            "{method} {path}"
        );
    }

    let host = server.authority();
    ok(cli(
        &restored,
        &[
            "login",
            "--insecure-registry",
            "-u",
            "reader",
            "--password-stdin",
            &host,
        ],
        Some(PASSWORD),
    ));
    ok(cli(
        &restored,
        &["pull", "--insecure-registry", &reference],
        None,
    ));
    assert_eq!(image_id(&restored, &reference), image);
    let denied = cli(
        &restored,
        &["push", "--insecure-registry", &reference],
        None,
    );
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("403"));

    assert_eq!(
        request("writer", "POST", "/v2/team/tool/blobs/uploads/", &[]).status(),
        202
    );
    assert_eq!(request("writer", "DELETE", tag, &[]).status(), 403);
    grant(&home, "writer", "team/tool", "admin");
    assert_eq!(
        request("writer", "DELETE", dashboard, &[("If-Match", &etag)]).status(),
        202
    );
    ok(cli(
        &home,
        &["registry", "user", "revoke", "writer", "team/tool"],
        None,
    ));
    assert_eq!(
        request("writer", "GET", "/v2/team/tool/tags/list", &[]).status(),
        403
    );
    assert_eq!(
        request(
            "builder",
            "GET",
            "/v2/team/tool-private/manifests/release",
            &[]
        )
        .status(),
        200
    );
}

#[test]
fn search_lists_matching_repositories_from_bocker_registry() {
    let temp = tempfile::tempdir().unwrap();
    let registry_home = temp.path().join("registry");
    let source = temp.path().join("source");
    add_user(&registry_home);
    let server = Server::start(&registry_home, 0);
    let authority = server.authority();
    let tool = format!("{authority}/team/tool:test");
    let other = format!("{authority}/team/other:test");
    create_image(temp.path(), &source, &tool);
    ok(cli(&source, &["tag", &tool, &other], None));
    login(&source, &server);
    for reference in [&tool, &other] {
        ok(cli(
            &source,
            &["push", "--insecure-registry", reference],
            None,
        ));
    }
    let term = format!("{authority}/too");
    let found = ok(cli(
        &source,
        &[
            "search",
            "--insecure-registry",
            "--format",
            "{{.Name}}",
            &term,
        ],
        None,
    ));
    assert_eq!(found, format!("{authority}/team/tool\n"));
}

fn import_image(root: &Path, home: &Path, reference: &str, platform: &str) -> String {
    let archive = root.join(format!("{}.tar", platform.replace('/', "-")));
    let mut builder = tar::Builder::new(fs::File::create(&archive).unwrap());
    let payload = platform.as_bytes();
    let mut header = tar::Header::new_gnu();
    header.set_size(payload.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, "platform", payload)
        .unwrap();
    builder.finish().unwrap();
    ok(cli(
        home,
        &[
            "import",
            "--platform",
            platform,
            archive.to_str().unwrap(),
            reference,
        ],
        None,
    ));
    image_id(home, reference)
}

fn manifest(home: &Path, args: &[&str]) -> Output {
    let mut all = vec!["manifest"];
    all.extend(args);
    cli(home, &all, None)
}

fn failure(result: Output) -> String {
    assert!(!result.status.success(), "unexpected success");
    String::from_utf8_lossy(&result.stderr).into_owned()
}

#[test]
fn manifest_lists_combine_platform_images_and_publish_an_index() {
    let temp = tempfile::tempdir().unwrap();
    let registry_home = temp.path().join("registry");
    let source = temp.path().join("source");
    let consumer = temp.path().join("consumer");
    add_user(&registry_home);
    let server = Server::start(&registry_home, 0);
    let repository = format!("{}/team/multi", server.authority());
    let amd = format!("{repository}:amd64");
    let arm = format!("{repository}:arm64");
    let list = format!("{repository}:latest");
    import_image(temp.path(), &source, &amd, "linux/amd64");
    let arm_id = import_image(temp.path(), &source, &arm, "linux/arm64");
    login(&source, &server);
    for reference in [&amd, &arm] {
        ok(cli(
            &source,
            &["push", "--insecure-registry", reference],
            None,
        ));
    }

    let single: Value =
        serde_json::from_str(&ok(manifest(&source, &["inspect", "--insecure", &arm]))).unwrap();
    assert_eq!(single["mediaType"], MANIFEST, "{single}");

    let created = ok(manifest(
        &source,
        &["create", "--insecure", &list, &amd, &arm],
    ));
    assert_eq!(created.trim(), format!("Created manifest list {list}"));
    let refused = failure(manifest(&source, &["create", "--insecure", &list, &amd]));
    assert!(refused.contains("refusing to amend"), "{refused}");
    ok(manifest(
        &source,
        &["annotate", &list, &arm, "--variant", "v8"],
    ));
    let missing = failure(manifest(
        &source,
        &["annotate", &list, "example.com/x:y", "--os", "linux"],
    ));
    assert!(missing.contains("does not exist in"), "{missing}");

    let local: Value = serde_json::from_str(&ok(manifest(&source, &["inspect", &list]))).unwrap();
    let platforms = |index: &Value| -> Vec<Value> {
        index["manifests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["platform"].clone())
            .collect()
    };
    let expected = vec![
        json!({"architecture": "amd64", "os": "linux"}),
        json!({"architecture": "arm64", "os": "linux", "variant": "v8"}),
    ];
    assert_eq!(platforms(&local), expected, "{local}");

    let digest = ok(manifest(&source, &["push", "--insecure", "--purge", &list]));
    assert!(digest.trim().starts_with("sha256:"), "{digest}");
    let remote: Value =
        serde_json::from_str(&ok(manifest(&source, &["inspect", "--insecure", &list]))).unwrap();
    assert_eq!(platforms(&remote), expected, "{remote}");
    let removed = failure(manifest(&source, &["rm", &list]));
    assert!(removed.contains("No such manifest"), "{removed}");

    login(&consumer, &server);
    ok(cli(
        &consumer,
        &[
            "pull",
            "--insecure-registry",
            "--platform",
            "linux/arm64",
            &list,
        ],
        None,
    ));
    assert_eq!(image_id(&consumer, &list), arm_id);
}

/// What Docker 29.10.2 prints, except that the fields are in another order.
#[test]
fn manifest_inspect_has_docker_details_and_annotate_sets_the_os_version_and_features() {
    let temp = tempfile::tempdir().unwrap();
    let registry_home = temp.path().join("registry");
    let source = temp.path().join("source");
    add_user(&registry_home);
    let server = Server::start(&registry_home, 0);
    let repository = format!("{}/team/multi", server.authority());
    let app = format!("{repository}:1");
    let list = format!("{repository}:list");
    import_image(temp.path(), &source, &app, "linux/arm64");
    login(&source, &server);
    ok(cli(&source, &["push", "--insecure-registry", &app], None));
    let inspect = |args: &[&str]| -> Value {
        let text = ok(manifest(&source, &[&["inspect"], args].concat()));
        serde_json::from_str(&text).unwrap()
    };

    let plain = inspect(&["--insecure", &app]);
    let single = inspect(&["-v", "--insecure", &app]);
    assert_eq!(single["Ref"], app.as_str());
    assert_eq!(single["OCIManifest"], plain);
    assert_eq!(single.as_object().unwrap().len(), 4, "{single}");
    let raw = single["Raw"].as_str().unwrap();
    let raw = STANDARD.decode(raw).unwrap();
    let digest = format!("sha256:{:x}", Sha256::digest(&raw));
    let expected = |platform: Value| json!({"mediaType": MANIFEST, "digest": digest, "size": raw.len(), "platform": platform});
    let arm = json!({"os": "linux", "architecture": "arm64"});
    assert_eq!(single["Descriptor"], expected(arm));

    ok(manifest(&source, &["create", "--insecure", &list, &app]));
    let annotate = |args: &[&str]| {
        ok(manifest(
            &source,
            &[&["annotate"], args, &[&list, &app]].concat(),
        ));
    };
    annotate(&[
        "--os-version",
        "10.0",
        "--os-features=a,b",
        "--os-features=c",
    ]);
    // Features add up, each of them once. An empty version changes nothing.
    annotate(&["--os-features", "c,d", "--os-version", ""]);
    annotate(&["--variant", "v8"]);
    let platform = json!({"os": "linux", "architecture": "arm64", "variant": "v8",
        "os.version": "10.0", "os.features": ["a", "b", "c", "d"]});
    let index = inspect(&[&list]);
    assert_eq!(index["manifests"], json!([expected(platform.clone())]));

    // With the name of an entry, the manifest itself.
    assert_eq!(inspect(&[&list, &app]), plain);
    let entry = inspect(&["--verbose", &list, &app]);
    assert_eq!(entry["Ref"], app.as_str());
    assert_eq!(entry["Descriptor"], expected(platform.clone()));
    assert_eq!(entry["OCIManifest"], plain);
    assert_eq!(inspect(&["-v", &list]), json!([entry]));
    let missing = failure(manifest(&source, &["inspect", "-v", &list, "other:1"]));
    assert!(missing.contains("other:1"), "{missing}");

    // A list from an older version has no copy of the manifest.
    let saved = fs::read_dir(source.join("manifests")).unwrap();
    for file in saved.map(|file| file.unwrap().path()) {
        let mut saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let entry = saved["entries"][0].as_object_mut().unwrap();
        assert!(entry.remove("raw").is_some());
        fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    }
    assert_eq!(inspect(&["-v", "--insecure", &list]), json!([entry]));

    // An index in a registry names each manifest by its digest.
    ok(manifest(&source, &["push", "--insecure", "--purge", &list]));
    let remote = inspect(&["-v", "--insecure", &list]);
    assert_eq!(remote.as_array().unwrap().len(), 1);
    assert_eq!(remote[0]["Ref"], format!("{list}@{digest}"));
    assert_eq!(remote[0]["Descriptor"], expected(platform));
    assert_eq!(remote[0]["Raw"], single["Raw"]);
}

#[test]
fn manifest_push_rejects_images_from_other_repositories_and_rm_discards_lists() {
    let temp = tempfile::tempdir().unwrap();
    let registry_home = temp.path().join("registry");
    let source = temp.path().join("source");
    add_user(&registry_home);
    let server = Server::start(&registry_home, 0);
    let other = format!("{}/team/other:amd64", server.authority());
    let list = format!("{}/team/multi:latest", server.authority());
    import_image(temp.path(), &source, &other, "linux/amd64");
    login(&source, &server);
    ok(cli(&source, &["push", "--insecure-registry", &other], None));
    ok(manifest(&source, &["create", "--insecure", &list, &other]));
    let rejected = failure(manifest(&source, &["push", "--insecure", &list]));
    assert!(rejected.contains("same repository"), "{rejected}");
    ok(manifest(&source, &["rm", &list]));
    let gone = failure(manifest(
        &source,
        &["annotate", &list, &other, "--os", "linux"],
    ));
    assert!(gone.contains("No such manifest"), "{gone}");
}

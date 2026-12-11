use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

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
    process.env("BOCKER_HOME", home);
    process
}

fn cli(home: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    let mut child = command(home)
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
        let mut child = command(home)
            .args(["registry", "serve"])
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
        assert_eq!(url.host_str(), Some("127.0.0.1"));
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
    info["id"].as_str().unwrap().to_owned()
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

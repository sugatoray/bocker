use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Command, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

const USER: &str = "builder";
const PASSWORD: &str = "fixture-password";
const BASIC: &str = "Basic YnVpbGRlcjpmaXh0dXJlLXBhc3N3b3Jk";
const BEARER: &str = "Bearer fixture-token";
const REPO: &str = "/v2/team/demo";

/// The Docker client configuration directory a test can create for `home`.
/// Tests never read the developer's own Docker configuration.
fn docker_config(home: &Path) -> std::path::PathBuf {
    sibling(home, "docker")
}

/// A directory searched first for `docker-credential-*` helpers.
fn helper_bin(home: &Path) -> std::path::PathBuf {
    sibling(home, "bin")
}

fn sibling(home: &Path, suffix: &str) -> std::path::PathBuf {
    let name = home.file_name().unwrap().to_string_lossy();
    home.with_file_name(format!("{name}-{suffix}"))
}

/// Runs Bocker with logins saved in its own file, so a test never touches the
/// developer's keyring.
fn cli(home: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    run(
        bocker(home, args).env("BOCKER_CREDENTIAL_STORE", "file"),
        input,
    )
}

/// Runs Bocker with the credential store of this computer, for which a test
/// installs a stand-in with `write_secret_tool`.
fn with_store(home: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    run(&mut bocker(home, args), input)
}

fn bocker(home: &Path, args: &[&str]) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_bocker"));
    let path = format!(
        "{}:{}",
        helper_bin(home).display(),
        std::env::var("PATH").unwrap_or_default()
    );
    process
        .env("BOCKER_HOME", home)
        .env("DOCKER_CONFIG", docker_config(home))
        .env("PATH", path)
        .env_remove("BOCKER_CREDENTIAL_STORE")
        .env_remove("BOCKER_HOST")
        .args(args);
    process
}

fn run(process: &mut Command, input: Option<&[u8]>) -> Output {
    process
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = process.spawn().unwrap();
    if let Some(input) = input {
        // A command that reads no input can be gone already.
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

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Copy)]
enum Auth {
    Basic,
    Bearer,
}

#[derive(Default)]
struct State {
    blobs: BTreeMap<String, Vec<u8>>,
    manifest: Option<Vec<u8>>,
    probes: usize,
    starts: usize,
    uploads: usize,
    published: usize,
    fail_upload: Option<usize>,
    scopes: Vec<String>,
    upload_origin: Option<String>,
}

struct Registry {
    endpoint: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

struct Request {
    method: String,
    url: Url,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut impl Read, endpoint: &str) -> io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut request_line = line.split_ascii_whitespace();
    let method = request_line.next().unwrap().to_owned();
    let url = Url::parse(&format!(
        "http://{endpoint}{}",
        request_line.next().unwrap()
    ))
    .unwrap();
    let mut headers = BTreeMap::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line)? > 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .map_or(0, |len| len.parse().unwrap())
    ];
    reader.read_exact(&mut body)?;
    Ok(Request {
        method,
        url,
        headers,
        body,
    })
}

fn respond(
    socket: &mut impl Write,
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<()> {
    write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )?;
    for (name, value) in headers {
        write!(socket, "{name}: {value}\r\n")?;
    }
    socket.write_all(b"\r\n")?;
    socket.write_all(body)
}

fn serve(
    socket: &mut std::net::TcpStream,
    request: Request,
    endpoint: &str,
    auth: Auth,
    state: &mut State,
) -> io::Result<()> {
    let path = request.url.path();
    let authorization = request.headers.get("authorization").map(String::as_str);
    if path == "/token" {
        if authorization != Some(BASIC) {
            return respond(socket, "401 Unauthorized", &[], b"");
        }
        let scope = request
            .url
            .query_pairs()
            .find(|(key, _)| key == "scope")
            .map_or(String::new(), |(_, value)| value.into_owned());
        state.scopes.push(scope);
        return respond(socket, "200 OK", &[], br#"{"token":"fixture-token"}"#);
    }
    let valid = match auth {
        Auth::Basic => BASIC,
        Auth::Bearer => BEARER,
    };
    if authorization != Some(valid) {
        let challenge = match auth {
            Auth::Basic => "Basic realm=\"Bocker fixture\"".to_owned(),
            Auth::Bearer => {
                format!("Bearer realm=\"http://{endpoint}/token\",service=\"bocker-fixture\"")
            }
        };
        return respond(
            socket,
            "401 Unauthorized",
            &[("WWW-Authenticate", &challenge)],
            b"",
        );
    }
    if request.method == "GET" && path == "/v2/" {
        return respond(socket, "200 OK", &[], b"");
    }
    let route = path.strip_prefix(REPO).unwrap();
    if route == "/blobs/uploads/" && request.method == "POST" {
        state.starts += 1;
        let location = if let Some(origin) = &state.upload_origin {
            format!("{origin}/upload")
        } else {
            format!("./{}?state=keep-me", state.starts)
        };
        return respond(socket, "202 Accepted", &[("Location", &location)], b"");
    }
    if route.starts_with("/blobs/uploads/") && request.method == "PUT" {
        state.uploads += 1;
        let query: BTreeMap<_, _> = request.url.query_pairs().collect();
        assert_eq!(query["state"], "keep-me");
        let name = query["digest"].as_ref();
        assert_eq!(sha(&request.body), name);
        assert_eq!(request.headers["content-type"], "application/octet-stream");
        if state.fail_upload == Some(state.uploads) {
            return respond(socket, "503 Service Unavailable", &[], b"");
        }
        state.blobs.insert(name.to_owned(), request.body);
        return respond(
            socket,
            "201 Created",
            &[("Docker-Content-Digest", name)],
            b"",
        );
    }
    if let Some(name) = route.strip_prefix("/blobs/") {
        if request.method == "HEAD" {
            state.probes += 1;
            return if state.blobs.contains_key(name) {
                respond(socket, "200 OK", &[("Docker-Content-Digest", name)], b"")
            } else {
                respond(socket, "404 Not Found", &[], b"")
            };
        }
        assert_eq!(request.method, "GET");
        return respond(socket, "200 OK", &[], &state.blobs[name]);
    }
    assert_eq!(route, "/manifests/dev");
    if request.method == "PUT" {
        assert_eq!(
            request.headers["content-type"],
            "application/vnd.oci.image.manifest.v1+json"
        );
        let manifest: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(manifest["schemaVersion"], 2);
        for descriptor in
            std::iter::once(&manifest["config"]).chain(manifest["layers"].as_array().unwrap())
        {
            let name = descriptor["digest"].as_str().unwrap();
            assert_eq!(
                state.blobs[name].len(),
                descriptor["size"].as_u64().unwrap() as usize
            );
        }
        let digest = sha(&request.body);
        state.published += 1;
        state.manifest = Some(request.body);
        return respond(
            socket,
            "201 Created",
            &[("Docker-Content-Digest", &digest)],
            b"",
        );
    }
    assert_eq!(request.method, "GET");
    if let Some(manifest) = &state.manifest {
        respond(socket, "200 OK", &[], manifest)
    } else {
        respond(socket, "404 Not Found", &[], b"")
    }
}

impl Registry {
    fn new(auth: Auth) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (worker_state, worker_stop, worker_endpoint) =
            (state.clone(), stop.clone(), endpoint.clone());
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        socket
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let request = read_request(&mut socket, &worker_endpoint).unwrap();
                        serve(
                            &mut socket,
                            request,
                            &worker_endpoint,
                            auth,
                            &mut worker_state.lock().unwrap(),
                        )
                        .unwrap();
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        Self {
            endpoint,
            state,
            stop,
            worker: Some(worker),
        }
    }

    fn tagged(&self) -> String {
        format!("{}/team/demo:dev", self.endpoint)
    }

    fn login_args(&self) -> [&str; 6] {
        [
            "login",
            "--insecure-registry",
            "--username",
            USER,
            "--password-stdin",
            &self.endpoint,
        ]
    }

    fn login(&self, home: &Path, password: &str) -> Output {
        let input = format!("{password}\n");
        cli(home, &self.login_args(), Some(input.as_bytes()))
    }

    fn login_with_store(&self, home: &Path) -> Output {
        let input = format!("{PASSWORD}\n");
        with_store(home, &self.login_args(), Some(input.as_bytes()))
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn build(dir: &Path, home: &Path, image: &str) -> String {
    let context = dir.join("context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY payload /payload\nCMD [\"/payload\"]\n",
    )
    .unwrap();
    fs::write(context.join("payload"), b"authenticated image contents").unwrap();
    ok(cli(
        home,
        &["build", "-t", image, context.to_str().unwrap()],
        None,
    ));
    image_id(home, image)
}

fn image_id(home: &Path, reference: &str) -> String {
    let image: Value =
        serde_json::from_str(&ok(cli(home, &["image", "inspect", reference], None))).unwrap();
    image[0]["Id"].as_str().unwrap().to_owned()
}

#[test]
fn logs_in_pushes_pulls_into_a_clean_store_and_logs_out() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("source");
    let clean = root.path().join("clean");
    let tagged = registry.tagged();
    let id = build(root.path(), &home, &tagged);
    ok(registry.login(&home, PASSWORD));
    let auth_file = home.join("registry-auth.json");
    assert_eq!(
        fs::metadata(auth_file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let pushed = ok(cli(
        &home,
        &["image", "push", "--insecure-registry", &tagged],
        None,
    ));
    let manifest = registry.state.lock().unwrap().manifest.clone().unwrap();
    assert!(pushed.contains(&sha(&manifest)));
    let parsed: Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(parsed["config"]["digest"], id);

    let before_login = cli(&clean, &["pull", "--insecure-registry", &tagged], None);
    assert!(!before_login.status.success());
    ok(registry.login(&clean, PASSWORD));
    ok(cli(&clean, &["pull", "--insecure-registry", &tagged], None));
    assert_eq!(image_id(&clean, &tagged), id);
    ok(cli(
        &clean,
        &["create", "--pull=never", "--name", "restored", &tagged],
        None,
    ));
    assert_eq!(
        fs::read(clean.join("containers/restored/rootfs/payload")).unwrap(),
        b"authenticated image contents"
    );

    ok(cli(&clean, &["logout", &registry.endpoint], None));
    let logged_out = cli(&clean, &["pull", "--insecure-registry", &tagged], None);
    assert!(!logged_out.status.success());
}

#[test]
fn bearer_push_skips_existing_blobs_on_retry() {
    let registry = Registry::new(Auth::Bearer);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("source");
    let tagged = registry.tagged();
    build(root.path(), &home, &tagged);
    ok(registry.login(&home, PASSWORD));
    for _ in 0..2 {
        ok(cli(&home, &["push", "--insecure-registry", &tagged], None));
    }
    let state = registry.state.lock().unwrap();
    assert_eq!(state.blobs.len(), 2);
    assert_eq!(state.uploads, 2);
    assert_eq!(state.starts, 2);
    assert_eq!(state.probes, 4);
    assert_eq!(state.published, 2);
    assert_eq!(
        state.scopes,
        [
            "",
            "repository:team/demo:pull,push",
            "repository:team/demo:pull,push"
        ]
    );
}

#[test]
fn failed_upload_keeps_the_manifest_unpublished_and_retry_reuses_blobs() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("source");
    let tagged = registry.tagged();
    build(root.path(), &home, &tagged);
    ok(registry.login(&home, PASSWORD));
    registry.state.lock().unwrap().fail_upload = Some(2);
    let args = ["push", "--insecure-registry", &tagged];
    let failure = cli(&home, &args, None);
    assert!(!failure.status.success());
    let error = String::from_utf8_lossy(&failure.stderr);
    assert!(error.contains("503"), "{error}");
    {
        let state = registry.state.lock().unwrap();
        assert_eq!(state.published, 0);
        assert!(state.manifest.is_none());
        assert_eq!(state.blobs.len(), 1);
    }
    ok(cli(&home, &args, None));
    let state = registry.state.lock().unwrap();
    assert_eq!(state.blobs.len(), 2);
    assert_eq!(state.uploads, 3);
    assert_eq!(state.published, 1);
}

#[test]
fn invalid_credentials_and_external_upload_locations_leave_no_unintended_state() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("source");
    let tagged = registry.tagged();
    build(root.path(), &home, &tagged);
    let wrong = registry.login(&home, "fixture-wrong-password");
    assert!(!wrong.status.success());
    assert!(!String::from_utf8_lossy(&wrong.stderr).contains("fixture-wrong-password"));
    assert!(!home.join("registry-auth.json").exists());

    ok(registry.login(&home, PASSWORD));
    let external = TcpListener::bind("127.0.0.1:0").unwrap();
    external.set_nonblocking(true).unwrap();
    registry.state.lock().unwrap().upload_origin =
        Some(format!("http://{}", external.local_addr().unwrap()));
    let failure = cli(&home, &["push", "--insecure-registry", &tagged], None);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("origin"));
    assert_eq!(
        external.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(registry.state.lock().unwrap().published, 0);
}

fn write_docker_config(home: &Path, config: Value) {
    fs::create_dir_all(docker_config(home)).unwrap();
    fs::write(
        docker_config(home).join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
}

/// Installs `docker-credential-<name>` with a shell `body`. The helper's
/// arguments and stdin are appended to `<bin>/<name>.log`.
fn write_helper(home: &Path, name: &str, body: &str) {
    let bin = helper_bin(home);
    fs::create_dir_all(&bin).unwrap();
    let path = bin.join(format!("docker-credential-{name}"));
    let log = bin.join(format!("{name}.log"));
    fs::write(
        &path,
        format!(
            "#!/bin/sh\nserver=$(cat)\nprintf '%s %s\\n' \"$1\" \"$server\" >> '{}'\n{body}\n",
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn helper_log(home: &Path, name: &str) -> String {
    fs::read_to_string(helper_bin(home).join(format!("{name}.log"))).unwrap_or_default()
}

const FOUND: &str =
    r#"printf '{"ServerURL":"%s","Username":"builder","Secret":"fixture-password"}' "$server""#;
const NOT_FOUND: &str = "echo 'credentials not found in native keychain'; exit 1";

/// Pushes a tagged image with a Bocker login and returns a clean store to pull into.
fn published(registry: &Registry, root: &Path) -> (std::path::PathBuf, String) {
    let home = root.join("source");
    let tagged = registry.tagged();
    build(root, &home, &tagged);
    ok(registry.login(&home, PASSWORD));
    ok(cli(&home, &["push", "--insecure-registry", &tagged], None));
    (root.join("clean"), tagged)
}

#[test]
fn pulls_with_plaintext_credentials_from_docker_config() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    let encoded = BASIC.strip_prefix("Basic ").unwrap();
    write_docker_config(
        &clean,
        serde_json::json!({"auths": {format!("http://{}/", registry.endpoint): {"auth": encoded}}}),
    );
    ok(cli(&clean, &["pull", "--insecure-registry", &tagged], None));
    assert!(!clean.join("registry-auth.json").exists());
}

#[test]
fn per_registry_credential_helper_takes_precedence_over_the_default_store() {
    let registry = Registry::new(Auth::Bearer);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    write_helper(&clean, "fixture", FOUND);
    write_helper(&clean, "default", "exit 1");
    write_docker_config(
        &clean,
        serde_json::json!({"credsStore": "default", "credHelpers": {registry.endpoint.clone(): "fixture"}}),
    );
    ok(cli(&clean, &["pull", "--insecure-registry", &tagged], None));
    assert_eq!(
        helper_log(&clean, "fixture"),
        format!("get {}\n", registry.endpoint)
    );
    assert_eq!(helper_log(&clean, "default"), "");
}

#[test]
fn default_credential_store_supplies_basic_credentials() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    write_helper(&clean, "fixture", FOUND);
    write_docker_config(&clean, serde_json::json!({"credsStore": "fixture"}));
    ok(cli(&clean, &["pull", "--insecure-registry", &tagged], None));
    assert_eq!(
        helper_log(&clean, "fixture"),
        format!("get {}\n", registry.endpoint)
    );
}

#[test]
fn credential_helpers_report_missing_credentials_and_failures() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    let pull = |store: &str| {
        write_docker_config(&clean, serde_json::json!({"credsStore": store}));
        let result = cli(&clean, &["pull", "--insecure-registry", &tagged], None);
        assert!(!result.status.success());
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    write_helper(&clean, "missing", NOT_FOUND);
    let missing = pull("missing");
    assert!(missing.contains("run bocker login"), "{missing}");
    write_helper(&clean, "locked", "echo 'keychain is locked' >&2; exit 1");
    let locked = pull("locked");
    assert!(
        locked.contains("docker-credential-locked") && locked.contains("keychain is locked"),
        "{locked}"
    );
    let absent = pull("absent");
    assert!(absent.contains("docker-credential-absent"), "{absent}");
    let invalid = pull("../escape");
    assert!(invalid.contains("invalid credential helper"), "{invalid}");
}

#[test]
fn saved_bocker_login_takes_precedence_over_docker_credentials() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    write_helper(&clean, "fixture", "exit 1");
    write_docker_config(&clean, serde_json::json!({"credsStore": "fixture"}));
    ok(registry.login(&clean, PASSWORD));
    ok(cli(&clean, &["pull", "--insecure-registry", &tagged], None));
    assert_eq!(helper_log(&clean, "fixture"), "");
}

#[test]
fn anonymous_registries_never_run_a_credential_helper() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("source");
    write_helper(&home, "fixture", FOUND);
    write_docker_config(&home, serde_json::json!({"credsStore": "fixture"}));
    let result = cli(
        &home,
        &["pull", "--insecure-registry", "127.0.0.1:9/none:x"],
        None,
    );
    assert!(!result.status.success());
    assert_eq!(helper_log(&home, "fixture"), "");
    drop(registry);
}

/// Installs a stand-in for `secret-tool`, which reaches the Secret Service of
/// a Linux desktop. It keeps each secret in a file under `<bin>/secrets`, and
/// logs its arguments. `before` runs first, and can refuse.
fn write_secret_tool(home: &Path, before: &str) {
    let bin = helper_bin(home);
    fs::create_dir_all(bin.join("secrets")).unwrap();
    let path = bin.join("secret-tool");
    fs::write(
        &path,
        format!(
            r#"#!/bin/sh
bin='{}'
printf '%s\n' "$*" >> "$bin/secret-tool.log"
{before}
for last; do :; done
file="$bin/secrets/$(printf %s "$last" | tr -c 'a-z0-9\n' _)"
case "$1" in
store) cat > "$file" ;;
lookup) [ -f "$file" ] && cat "$file" ;;
clear) [ -f "$file" ] && rm "$file" ;;
*) exit 2 ;;
esac
"#,
            bin.display()
        ),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

const NO_SERVICE: &str =
    "echo 'secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY' >&2; exit 1";

/// What the stand-in store keeps.
fn secrets(home: &Path) -> Vec<String> {
    fs::read_dir(helper_bin(home).join("secrets"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect()
}

/// Every file directly in Bocker's data folder, as one text.
fn saved_text(home: &Path) -> String {
    fs::read_dir(home)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned())
        .collect()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn login_keeps_the_password_in_the_credential_store() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    write_secret_tool(&clean, "");
    // An older login, saved as text, goes away with the new one.
    ok(registry.login(&clean, PASSWORD));
    assert!(saved_text(&clean).contains(PASSWORD));

    let login = registry.login_with_store(&clean);
    assert_eq!(stderr(&login), "");
    ok(login);
    assert!(!saved_text(&clean).contains(PASSWORD));
    assert!(secrets(&clean)[0].contains(PASSWORD));
    // Other users can read a program's arguments.
    assert!(!helper_log(&clean, "secret-tool").contains(PASSWORD));

    let pull = ["pull", "--insecure-registry", &tagged];
    ok(with_store(&clean, &pull, None));
    ok(with_store(&clean, &["logout", &registry.endpoint], None));
    assert!(secrets(&clean).is_empty());
    let logged_out = with_store(&clean, &pull, None);
    assert!(stderr(&logged_out).contains("run bocker login"));
}

#[test]
fn login_leaves_dockers_own_login_alone() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    write_secret_tool(&home, "");
    write_helper(&home, "fixture", FOUND);
    write_docker_config(&home, serde_json::json!({"credsStore": "fixture"}));
    let config = fs::read(docker_config(&home).join("config.json")).unwrap();
    ok(registry.login_with_store(&home));
    ok(with_store(&home, &["logout", &registry.endpoint], None));
    assert_eq!(helper_log(&home, "fixture"), "");
    assert_eq!(
        fs::read(docker_config(&home).join("config.json")).unwrap(),
        config
    );
    // The entry carries Bocker's name, not only the registry's address.
    for line in helper_log(&home, "secret-tool").lines() {
        assert!(line.contains("service bocker registry http"), "{line}");
    }
}

#[test]
fn login_warns_before_it_saves_readable_text() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let file = home.join("registry-auth.json");
    write_secret_tool(&home, NO_SERVICE);
    let login = registry.login_with_store(&home);
    let warning = stderr(&login);
    ok(login);
    for part in [
        "warning",
        "readable text",
        file.to_str().unwrap(),
        "Cannot autolaunch D-Bus",
        "BOCKER_CREDENTIAL_STORE=file",
    ] {
        assert!(warning.contains(part), "{part}: {warning}");
    }
    assert!(!warning.contains(PASSWORD));
    assert!(fs::read_to_string(&file).unwrap().contains(PASSWORD));

    // No program to reach a store at all.
    let input = format!("{PASSWORD}\n");
    let bare = run(
        bocker(&home, &registry.login_args()).env("PATH", root.path().join("empty")),
        Some(input.as_bytes()),
    );
    assert!(stderr(&bare).contains("secret-tool"), "{}", stderr(&bare));
    ok(bare);

    // Who asks for the file gets no warning.
    let chosen = registry.login(&home, PASSWORD);
    assert_eq!(stderr(&chosen), "");
    ok(chosen);

    let unknown = run(
        bocker(&home, &registry.login_args()).env("BOCKER_CREDENTIAL_STORE", "vault"),
        Some(input.as_bytes()),
    );
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("must be auto or file"));
}

#[test]
fn a_store_that_refuses_never_leads_to_readable_text() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    write_secret_tool(
        &home,
        "echo 'secret-tool: Cannot create an item in a locked collection' >&2; exit 1",
    );
    let login = registry.login_with_store(&home);
    assert!(!login.status.success());
    let message = stderr(&login);
    assert!(message.contains("locked collection"), "{message}");
    assert!(
        message.contains("BOCKER_CREDENTIAL_STORE=file"),
        "{message}"
    );
    assert!(!saved_text(&home).contains(PASSWORD));
}

/// Pulls of public images also meet a challenge (Docker Hub's), and must not
/// ask the user to unlock a store that has nothing for them.
#[test]
fn only_a_saved_login_opens_the_credential_store() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (clean, tagged) = published(&registry, root.path());
    write_secret_tool(&clean, "");
    let pull = ["pull", "--insecure-registry", &tagged];
    assert!(!with_store(&clean, &pull, None).status.success());
    assert_eq!(helper_log(&clean, "secret-tool"), "");

    // A saved login that can't be reached gives way to Docker's.
    ok(registry.login_with_store(&clean));
    write_secret_tool(&clean, NO_SERVICE);
    write_helper(&clean, "fixture", FOUND);
    write_docker_config(&clean, serde_json::json!({"credsStore": "fixture"}));
    let pulled = with_store(&clean, &pull, None);
    let warning = stderr(&pulled);
    ok(pulled);
    assert!(warning.contains("Cannot autolaunch D-Bus"), "{warning}");

    // And logout doesn't claim to have removed it.
    let logout = with_store(&clean, &["logout", &registry.endpoint], None);
    assert!(!logout.status.success());
    assert!(!secrets(&clean).is_empty());
}

/// A program that ends with the test.
struct Ended(std::process::Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// On macOS and Windows the commands run in a VM, and the credential store is
/// outside it.
#[test]
fn through_the_vm_the_password_stays_in_the_hosts_store() {
    let registry = Registry::new(Auth::Basic);
    let root = tempfile::tempdir().unwrap();
    let (_, tagged) = published(&registry, root.path());
    let (host, guest) = (root.path().join("host"), root.path().join("guest"));
    write_secret_tool(&host, "");
    write_secret_tool(&guest, NO_SERVICE);
    let socket = root.path().join("agent.sock");
    let _agent = Ended(
        bocker(
            &guest,
            &[
                "guest-agent",
                "--listen",
                &format!("unix:{}", socket.display()),
            ],
        )
        .stdin(Stdio::null())
        .spawn()
        .unwrap(),
    );
    for _ in 0..500 {
        // The file is there before the agent listens.
        if UnixStream::connect(&socket).is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let client = |args: &[&str], store: &str| {
        run(
            bocker(&host, args)
                .env("BOCKER_HOST", format!("unix://{}", socket.display()))
                .env("BOCKER_CREDENTIAL_STORE", store)
                .env_remove("BOCKER_SHARES"),
            Some(format!("{PASSWORD}\n").as_bytes()),
        )
    };
    let login = client(&registry.login_args(), "");
    assert_eq!(stderr(&login), "");
    ok(login);
    assert!(secrets(&host)[0].contains(PASSWORD));
    assert!(!saved_text(&guest).contains(PASSWORD));
    let pull = ["pull", "--insecure-registry", &tagged];
    ok(client(&pull, ""));
    ok(client(&["logout", &registry.endpoint], ""));
    assert!(secrets(&host).is_empty());
    assert!(!client(&pull, "").status.success());
    assert_eq!(helper_log(&guest, "secret-tool"), "");

    // The setting of the host counts, and a missing store there.
    ok(client(&registry.login_args(), "file"));
    assert!(saved_text(&guest).contains(PASSWORD));
    ok(client(&["logout", &registry.endpoint], ""));
    write_secret_tool(&host, NO_SERVICE);
    let login = client(&registry.login_args(), "");
    assert!(
        stderr(&login).contains("in the Bocker VM"),
        "{}",
        stderr(&login)
    );
    ok(login);
}

//! `bocker ui`: the browser interface's server. The attacks its design lists
//! (`meta/notes/bocker-ui/PROPOSAL.md`) are tried here with raw requests; the
//! page itself is checked in a browser by `desktop_ui.py`.

use std::{
    fs,
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    os::fd::AsRawFd,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

/// Enough of youki to start, stop and delete containers. The container's
/// command runs on the host until the container is killed.
const RUNTIME: &str = r#"#!/bin/sh
set -eu
# In one step, so that nobody reads half a file.
set_state() {
  printf '{"status":"%s"}\n' "$2" > "$root/$1/state.$$"
  /bin/mv -f "$root/$1/state.$$" "$root/$1/state"
}
RUN_PROCESS='import json, os, sys
p = json.load(open(sys.argv[1]))["process"]
os.execve("/bin/sh", p["args"], {"PATH": "/usr/bin:/bin"})'
RUN_EXEC='import json, os, sys
p = json.load(open(sys.argv[1]))
os.execve(p["args"][0], p["args"], dict(e.split("=", 1) for e in p["env"]))'
[ "$1" = "--root" ]
root=$2
shift 2
# Where the runtime writes its messages.
log=
if [ "$1" = "--log" ]; then log=$2; shift 4; fi
command=$1
shift
case "$command" in
  state) /bin/cat "$root/$1/state" ;;
  kill) set_state "$1" stopped ;;
  delete) /bin/rm -rf "$root/$1" ;;
  run)
    pid_file= bundle= previous=
    for name in "$@"; do
      case "$previous" in --pid-file) pid_file=$name ;; --bundle) bundle=$name ;; esac
      previous=$name
    done
    /bin/mkdir -p "$root/$name"
    set_state "$name" running
    if [ -n "$pid_file" ]; then printf '%s\n' "$$" > "$pid_file"; fi
    /usr/bin/python3 -c "$RUN_PROCESS" "$bundle/config.json" || true
    while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
      /bin/sleep 0.05
    done ;;
  exec)
    # The command runs on the host. As youki does for a program that isn't there.
    if [ "$3" = bare ]; then
      echo '{"level":"error","msg":"executable not found in $PATH"}' > "$log"
      exit 255
    fi
    exec /usr/bin/python3 -c "$RUN_EXEC" "$2" ;;
  *) exit 0 ;;
esac
"#;

struct Ui {
    child: Child,
    port: u16,
    /// The one-time code in the address `bocker ui` prints.
    code: String,
    bin: PathBuf,
    home: PathBuf,
    temp: tempfile::TempDir,
}

struct Response {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Response {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Reads `address#code` from what `bocker ui` prints.
fn address(output: impl Read) -> (u16, String) {
    for line in BufReader::new(output).lines() {
        let line = line.unwrap();
        if let Some((_, rest)) = line.split_once("http://127.0.0.1:")
            && let Some((port, code)) = rest.split_once("/#")
        {
            return (port.parse().unwrap(), code.trim().to_owned());
        }
    }
    panic!("bocker ui printed no address");
}

impl Ui {
    fn start() -> Self {
        Self::start_with(&[])
    }

    fn start_with(env: &[(&str, &str)]) -> Self {
        Self::launch(&[], env)
    }

    fn launch(args: &[&str], env: &[(&str, &str)]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("store");
        fs::create_dir_all(temp.path().join("user/site/css")).unwrap();
        // Bocker runs youki from its own folder.
        let source = Path::new(BOCKER);
        let bin = tempfile::tempdir_in(source.parent().unwrap())
            .unwrap()
            .keep();
        fs::hard_link(source, bin.join("bocker")).unwrap();
        fs::write(bin.join("youki"), RUNTIME).unwrap();
        fs::set_permissions(bin.join("youki"), fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = Self::command(&bin, &home)
            .args(["ui", "--no-open", "--port", "0"])
            .args(args)
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (port, code) = address(child.stdout.take().unwrap());
        Self {
            child,
            port,
            code,
            bin,
            home,
            temp,
        }
    }

    fn command(bin: &Path, home: &Path) -> Command {
        let mut command = Command::new(bin.join("bocker"));
        command
            .env("BOCKER_HOME", home)
            // Where the folder rule looks for the user's files.
            .env("HOME", home.parent().unwrap().join("user"))
            .env("DOCKER_CONFIG", home.join("no-docker-config"))
            .env_remove("BOCKER_HOST")
            .env_remove("BOCKER_MACHINE_DRIVER")
            .stdin(Stdio::null());
        command
    }

    fn bocker(&self, args: &[&str]) -> String {
        let output = Self::command(&self.bin, &self.home)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Sends exactly these headers, and leaves the connection open.
    fn open(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        head += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(head.as_bytes()).unwrap();
        stream
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Response {
        let mut raw = Vec::new();
        self.open(method, path, headers, body)
            .read_to_end(&mut raw)
            .unwrap();
        parse(&raw)
    }

    /// Trades the one-time code for the key, as the page does.
    fn sign_in(&self, code: &str) -> Response {
        let host = format!("127.0.0.1:{}", self.port);
        let body = json!({ "code": code }).to_string();
        let headers = [("Host", host.as_str()), ("Origin", &self.origin())];
        self.send("POST", "/api/session", &headers, &body)
    }

    fn page(&self) -> Page<'_> {
        let key = self.sign_in(&self.code).json()["key"]
            .as_str()
            .unwrap()
            .to_owned();
        Page { ui: self, key }
    }

    /// An image whose containers print a line and an escape, then wait.
    fn image(&self, name: &str) {
        let archive = self.temp.path().join("rootfs.tar");
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "hello.txt", Cursor::new(b"hello"))
            .unwrap();
        fs::write(&archive, tar.into_inner().unwrap()).unwrap();
        self.bocker(&[
            "import",
            "--change",
            r#"CMD ["/bin/sh", "-c", "echo to-stdout; echo to-stderr >&2"]"#,
            "--change",
            "EXPOSE 8080",
            archive.to_str().unwrap(),
            name,
        ]);
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.bin);
    }
}

/// A signed-in page.
struct Page<'a> {
    ui: &'a Ui,
    key: String,
}

impl Page<'_> {
    fn headers(&self) -> Vec<(&'static str, String)> {
        vec![
            ("Host", format!("127.0.0.1:{}", self.ui.port)),
            ("Origin", self.ui.origin()),
            ("X-Bocker-Key", self.key.clone()),
        ]
    }

    fn get(&self, path: &str) -> Response {
        let headers = self.headers();
        let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        self.ui.send("GET", path, &headers, "")
    }

    fn post(&self, path: &str, body: Value) -> Response {
        let headers = self.headers();
        let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        self.ui.send("POST", path, &headers, &body.to_string())
    }
}

fn parse(raw: &[u8]) -> Response {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no HTTP response: {:?}", String::from_utf8_lossy(raw)));
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut rest = &raw[split + 4..];
    let mut body = Vec::new();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        loop {
            let end = rest.windows(2).position(|w| w == b"\r\n").unwrap();
            let size =
                usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap(), 16).unwrap();
            if size == 0 {
                break;
            }
            body.extend_from_slice(&rest[end + 2..end + 2 + size]);
            rest = &rest[end + 4 + size..];
        }
    } else {
        body.extend_from_slice(rest);
    }
    Response {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body,
    }
}

#[test]
fn the_page_is_public_but_every_action_needs_the_key() {
    let ui = Ui::start();
    let host = format!("127.0.0.1:{}", ui.port);
    let page = ui.send("GET", "/", &[("Host", &host)], "");
    assert_eq!(page.status, 200);
    for header in [
        "Content-Security-Policy: default-src 'self'; object-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'",
        "X-Content-Type-Options: nosniff",
        "Referrer-Policy: no-referrer",
        "Cross-Origin-Resource-Policy: same-origin",
        "Cache-Control: no-store",
    ] {
        assert!(page.head.contains(header), "{header} not in {}", page.head);
    }
    // The page's files hold no key and no code.
    assert!(!page.text().contains(&ui.code));

    let signed_in = ui.page();
    let origin = ui.origin();
    let wrong = "0".repeat(signed_in.key.len());
    for path in [
        "/api/containers",
        "/api/images",
        "/api/machine",
        "/api/hub/search?q=x",
        "/api/registry/api/repositories",
        "/api/nothing",
    ] {
        for key in [None, Some(wrong.as_str()), Some("")] {
            let mut headers = vec![("Host", host.as_str()), ("Origin", origin.as_str())];
            headers.extend(key.map(|key| ("X-Bocker-Key", key)));
            assert_eq!(
                ui.send("GET", path, &headers, "").status,
                401,
                "{path} {key:?}"
            );
        }
    }
    assert_eq!(signed_in.get("/api/containers").json(), json!([]));
    // A key in the address or a cookie, which browsers send to other ports,
    // isn't accepted.
    let cookie = format!("X-Bocker-Key={}; key={}", signed_in.key, signed_in.key);
    let path = format!("/api/containers?key={}", signed_in.key);
    let headers = [("Host", host.as_str()), ("Cookie", &cookie)];
    assert_eq!(ui.send("GET", &path, &headers, "").status, 401);
}

#[test]
fn the_cli_reference_runs_only_its_own_script() {
    let ui = Ui::start();
    let host = format!("127.0.0.1:{}", ui.port);
    let policies = |path: &str| -> Vec<String> {
        let page = ui.send("GET", path, &[("Host", &host)], "");
        assert_eq!(page.status, 200, "{path}");
        page.head
            .lines()
            .filter_map(|line| line.strip_prefix("Content-Security-Policy: "))
            .map(str::to_owned)
            .collect()
    };
    let page = ui.send("GET", "/cli-tour", &[("Host", &host)], "");
    assert_eq!(page.status, 200);
    assert!(
        page.head.contains("Content-Type: text/html"),
        "{}",
        page.head
    );
    // The committed page, which `npm run tour` builds.
    let committed = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/cli-tour/cli-tour.html");
    assert_eq!(page.text(), fs::read_to_string(committed).unwrap());

    // Two policies would both count, and the strict one would stop the page.
    let [policy] = &policies("/cli-tour")[..] else {
        panic!("not one policy: {}", page.head);
    };
    for rule in [
        "default-src 'none'",
        "script-src 'sha256-",
        "style-src 'sha256-",
        "font-src 'self'",
        "frame-ancestors 'none'",
        "base-uri 'none'",
    ] {
        assert!(policy.contains(rule), "{rule} not in {policy}");
    }
    assert!(!policy.contains("unsafe"), "{policy}");
    assert_eq!(policy.matches("sha256-").count(), 2, "{policy}");
    // No other page gets to run a script of this kind.
    for path in ["/", "/app.js"] {
        let [policy] = &policies(path)[..] else {
            panic!("not one policy for {path}");
        };
        assert!(!policy.contains("sha256-"), "{path}: {policy}");
    }
}

#[test]
fn other_websites_are_refused_even_with_the_key() {
    let ui = Ui::start();
    let page = ui.page();
    let host = format!("127.0.0.1:{}", ui.port);
    let key = page.key.as_str();
    // Another origin, including a page of a container on another port.
    for origin in [
        "https://example.com",
        "http://127.0.0.1:8080",
        "http://localhost:1",
        "null",
    ] {
        for (method, path) in [
            ("GET", "/api/containers"),
            ("POST", "/api/containers/run"),
            ("POST", "/api/session"),
        ] {
            let headers = [
                ("Host", host.as_str()),
                ("Origin", origin),
                ("X-Bocker-Key", key),
            ];
            let answer = ui.send(method, path, &headers, "{}");
            assert_eq!(answer.status, 403, "{origin} {method} {path}");
            assert!(
                !answer
                    .head
                    .to_ascii_lowercase()
                    .contains("access-control-allow"),
                "{}",
                answer.head
            );
        }
    }
    // A change must name its origin.
    let headers = [("Host", host.as_str()), ("X-Bocker-Key", key)];
    assert_eq!(
        ui.send("POST", "/api/containers/remove", &headers, "{}")
            .status,
        403
    );
    // A preflight from another website gets no permission.
    let headers = [
        ("Host", host.as_str()),
        ("Origin", "https://example.com"),
        ("Access-Control-Request-Headers", "x-bocker-key"),
    ];
    assert_eq!(
        ui.send("OPTIONS", "/api/containers", &headers, "").status,
        403
    );
}

#[test]
fn a_name_pointed_at_this_computer_is_refused() {
    let ui = Ui::start();
    let page = ui.page();
    let port = ui.port;
    for host in [
        format!("attacker.example:{port}"),
        "attacker.example".into(),
        "127.0.0.1".into(),
        "127.0.0.1:1".into(),
        format!("127.0.0.1:{port}.attacker.example"),
        format!("[::1]:{port}"),
    ] {
        let origin = format!("http://{host}");
        let headers = [
            ("Host", host.as_str()),
            ("Origin", &origin),
            ("X-Bocker-Key", &page.key),
        ];
        for path in ["/", "/api/containers"] {
            assert_eq!(
                ui.send("GET", path, &headers, "").status,
                403,
                "{host} {path}"
            );
        }
    }
    assert_eq!(ui.send("GET", "/", &[], "").status, 403);
    let own = format!("127.0.0.1:{port}");
    let twice = [("Host", own.as_str()), ("Host", "attacker.example")];
    assert_eq!(ui.send("GET", "/", &twice, "").status, 403);
    // `localhost` is this computer: the page opens at its one address.
    let local = format!("localhost:{port}");
    let moved = ui.send("GET", "/", &[("Host", &local)], "");
    assert_eq!(moved.status, 307);
    assert!(
        moved
            .head
            .contains(&format!("Location: http://127.0.0.1:{port}/")),
        "{}",
        moved.head
    );
    let headers = [("Host", local.as_str()), ("X-Bocker-Key", &page.key)];
    assert_eq!(ui.send("GET", "/api/containers", &headers, "").status, 403);
}

#[test]
fn listens_on_loopback_only() {
    let ui = Ui::start();
    // 0100007F is 127.0.0.1; 0A is LISTEN.
    let table = fs::read_to_string("/proc/net/tcp").unwrap();
    let port = format!(":{:04X}", ui.port);
    let listening: Vec<&str> = table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let (local, _, state) = (fields.next()?, fields.next()?, fields.next()?);
            (local.ends_with(&port) && state == "0A").then_some(local)
        })
        .collect();
    assert_eq!(listening, [format!("0100007F{port}")]);
}

#[test]
fn a_code_works_once_and_a_second_bocker_ui_gets_its_own() {
    let ui = Ui::start();
    assert_eq!(ui.sign_in("wrong").status, 401);
    let first = ui.sign_in(&ui.code);
    assert_eq!(first.status, 200);
    assert_eq!(ui.sign_in(&ui.code).status, 401);

    // The file that lets a second command ask for a code is private.
    let record = ui.home.join("ui.json");
    assert_eq!(
        fs::metadata(&record).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let output = Ui::command(&ui.bin, &ui.home)
        .args(["ui", "--no-open", "--port", &ui.port.to_string()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (port, code) = address(Cursor::new(output.stdout));
    assert_eq!(port, ui.port);
    assert_ne!(code, ui.code);
    assert_eq!(ui.sign_in(&code).json(), first.json());

    // Another program on the port is an error, and gets no key.
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port().to_string();
    let output = Ui::command(&ui.bin, &ui.home)
        .args(["ui", "--no-open", "--port", &port])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        message.contains(&format!("port {port} is in use")),
        "{message}"
    );
    assert!(message.contains("BOCKER_UI_PORT"), "{message}");
    other.set_nonblocking(true).unwrap();
    assert!(other.accept().is_err(), "the other program was contacted");
}

/// The browser gets a private file to open, never an address with a code on
/// a command line that other users can list.
#[test]
fn opens_the_browser_through_a_private_file() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let opened = temp.path().join("opened");
    let tools = temp.path().join("tools");
    fs::create_dir(&tools).unwrap();
    let script = format!("#!/bin/sh\nprintf '%s' \"$*\" > '{}'\n", opened.display());
    fs::write(tools.join("xdg-open"), script).unwrap();
    fs::set_permissions(tools.join("xdg-open"), fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(BOCKER)
        .args(["ui", "--port", "0"])
        .env("BOCKER_HOME", &home)
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env_remove("BOCKER_HOST")
        .env_remove("BOCKER_MACHINE_DRIVER")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (port, code) = address(child.stdout.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::read(&opened).unwrap_or_default().is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let file = fs::read_to_string(&opened).unwrap_or_default();
    let page = fs::read_to_string(&file).unwrap_or_default();
    let mode = fs::metadata(&file).map(|file| file.permissions().mode() & 0o777);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!file.contains(&code), "{file}");
    assert_eq!(mode.unwrap(), 0o600);
    assert!(
        page.contains(&format!("http://127.0.0.1:{port}/#{code}")),
        "{page}"
    );
}

#[test]
fn runs_stops_starts_and_deletes_a_container() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    let run = page.post(
        "/api/containers/run",
        json!({
            "image": "local/web:v1",
            "name": "web",
            "env": ["GREETING=hello, world"],
            // Only the fields the form has are passed on.
            "HostConfig": {"Binds": ["/:/host"], "Privileged": true},
            "binds": ["/:/host"],
        }),
    );
    assert_eq!(run.status, 200, "{}", run.text());
    let id = run.json()["Id"].as_str().unwrap().to_owned();
    let listed = page.get("/api/containers").json();
    assert_eq!(listed[0]["Names"], json!(["/web"]));
    assert_eq!(listed[0]["State"], "running");
    let details = page.get(&format!("/api/container?id={id}")).json();
    assert!(
        details["Config"]["Env"]
            .as_array()
            .unwrap()
            .contains(&json!("GREETING=hello, world")),
        "{details}"
    );
    assert!(!details.to_string().contains("/host"), "{details}");

    for (action, state) in [
        ("stop", "exited"),
        ("start", "running"),
        ("restart", "running"),
    ] {
        let path = format!("/api/containers/{action}");
        let done = page.post(&path, json!({ "id": id }));
        assert_eq!(done.status, 200, "{action}: {}", done.text());
        assert_eq!(page.get("/api/containers").json()[0]["State"], state);
    }
    let gone = page.post("/api/containers/remove", json!({ "id": id }));
    assert_eq!(gone.status, 200, "{}", gone.text());
    assert_eq!(page.get("/api/containers").json(), json!([]));
    // Docker's own message reaches the page.
    let missing = page.post("/api/containers/start", json!({ "id": "web" }));
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["message"], "No such container: web");
}

#[test]
fn a_container_that_cannot_start_is_not_left_behind() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let run = page.post(
        "/api/containers/run",
        json!({"image": "local/web:v1", "name": "web", "hostPort": port, "containerPort": 8080}),
    );
    assert!(run.status >= 400, "{}", run.text());
    assert!(
        run.json()["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
    assert_eq!(page.get("/api/containers").json(), json!([]));
    for ports in [json!({"hostPort": 0}), json!({"hostPort": 8080})] {
        let mut body = json!({"image": "local/web:v1"});
        body.as_object_mut()
            .unwrap()
            .extend(ports.as_object().unwrap().clone());
        assert_eq!(page.post("/api/containers/run", body).status, 400);
    }
}

#[test]
fn logs_stream_as_plain_text_and_end_with_the_reader() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    page.post(
        "/api/containers/run",
        json!({"image": "local/web:v1", "name": "web"}),
    );
    let headers = page.headers();
    let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let threads = |ui: &Ui| {
        fs::read_dir(format!("/proc/{}/task", ui.child.id()))
            .unwrap()
            .count()
    };
    let before = threads(&ui);
    let mut stream = ui.open("GET", "/api/logs?id=web", &headers, "");
    let mut seen = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !(seen.contains("to-stdout\n") && seen.contains("to-stderr\n")) {
        assert!(Instant::now() < deadline, "{seen:?}");
        let mut buffer = [0; 1024];
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "the log ended: {seen:?}");
        seen += &String::from_utf8_lossy(&buffer[..read]);
    }
    assert!(!seen.contains('\0'), "Docker's frames are left: {seen:?}");
    // The container prints nothing more, and the page moves on.
    stream.shutdown(Shutdown::Both).unwrap();
    drop(stream);
    while threads(&ui) > before {
        assert!(Instant::now() < deadline, "the closed log is still read");
        thread::sleep(Duration::from_millis(50));
    }
}

/// Reads the chunks of a shell's output until `wanted` is in it.
fn read_until(stream: &mut TcpStream, seen: &mut String, wanted: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !seen.contains(wanted) {
        assert!(Instant::now() < deadline, "no {wanted:?} in {seen:?}");
        let mut buffer = [0; 1024];
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "the shell ended without {wanted:?}: {seen:?}");
        *seen += &String::from_utf8_lossy(&buffer[..read]);
    }
}

#[test]
fn opens_a_shell_in_a_container() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    for name in ["web", "bare"] {
        let form = json!({ "image": "local/web:v1", "name": name });
        assert_eq!(page.post("/api/containers/run", form).status, 200);
    }
    let owned = page.headers();
    let headers: Vec<_> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let path = "/api/shell/container";
    let open = |id: &str| {
        // Only the container and the size count.
        let body = json!({ "container": id, "rows": 31, "cols": 97, "Cmd": ["/bin/false"], "Privileged": true });
        let mut stream = ui.open("POST", path, &headers, &body.to_string());
        let mut seen = String::new();
        read_until(&mut stream, &mut seen, "\r\n\r\n");
        let shell = seen
            .lines()
            .find_map(|line| line.strip_prefix("X-Bocker-Shell: "))
            .unwrap_or_else(|| panic!("no shell: {seen}"))
            .to_owned();
        (stream, shell)
    };
    let typed = |shell: &str, text: &str| {
        page.post("/api/shell/input", json!({ "id": shell, "data": text }))
            .status
    };

    let (mut stream, shell) = open("web");
    let mut seen = String::new();
    // What the shell tells Bocker isn't for the user.
    assert_eq!(
        typed(&shell, "stty -echo; echo \"[$(stty size) $TERM]\"\n"),
        200
    );
    read_until(&mut stream, &mut seen, "[31 97 xterm-256color]");
    let first = seen.split("\r\n").nth(1).unwrap_or_default();
    assert!(!first.trim().parse::<u32>().is_ok(), "{seen:?}");
    let size = json!({ "id": shell, "rows": 20, "cols": 60 });
    assert_eq!(page.post("/api/shell/size", size).status, 200);
    typed(&shell, "stty size; echo pid=$$.\n");
    read_until(&mut stream, &mut seen, "20 60");
    read_until(&mut stream, &mut seen, ".\r\n");
    let pid = seen.rsplit_once("pid=").unwrap().1;
    let pid = pid.split_once('.').unwrap().0.to_owned();
    let runs = |pid: &str| Path::new("/proc").join(pid).join("cmdline").exists();
    assert!(runs(&pid));

    // The page closes, and the shell ends with the program that runs in it.
    typed(&shell, "sleep 1000 & echo job=$!.; wait\n");
    read_until(&mut stream, &mut seen, "job=");
    read_until(&mut stream, &mut seen, ".\r\n");
    stream.shutdown(Shutdown::Both).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while runs(&pid) {
        assert!(Instant::now() < deadline, "the shell still runs");
        thread::sleep(Duration::from_millis(50));
    }
    while typed(&shell, "x") != 404 {
        assert!(Instant::now() < deadline, "the shell still has its place");
        thread::sleep(Duration::from_millis(50));
    }

    // One that the user ends is over for the page too.
    let (mut stream, shell) = open("web");
    typed(&shell, "exit\n");
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    assert!(rest.ends_with(b"0\r\n\r\n"), "{rest:?}");

    // Only three at a time, as for the VM.
    let held = [open("web"), open("web"), open("web")];
    let ask = |id: &str| page.post(path, json!({ "container": id, "rows": 30, "cols": 90 }));
    assert_eq!(ask("web").status, 429);
    drop(held);

    let refused = ask("none");
    assert_eq!(refused.status, 404, "{}", refused.text());
    assert_eq!(refused.json()["message"], "No such container: none");
    assert_eq!(ask("../web").status, 400);
    assert_eq!(page.post(path, json!({ "container": "web" })).status, 400);
    while ask("bare").status == 429 {
        assert!(Instant::now() < deadline, "the places stay taken");
        thread::sleep(Duration::from_millis(50));
    }
    let bare = ask("bare");
    assert_eq!(bare.status, 409, "{}", bare.text());
    let message = bare.json()["message"].to_string();
    assert!(message.contains("has no shell"), "{message}");
    page.post("/api/containers/stop", json!({ "id": "web" }));
    let stopped = ask("web");
    assert_eq!(stopped.status, 409, "{}", stopped.text());
    assert!(
        stopped.text().contains("is not running"),
        "{}",
        stopped.text()
    );
}

#[test]
fn images_volumes_and_networks_are_listed_and_deleted() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    ui.bocker(&["volume", "create", "data"]);
    ui.bocker(&["network", "create", "shop"]);
    let page = ui.page();
    let images = page.get("/api/images").json();
    assert_eq!(images[0]["RepoTags"], json!(["local/web:v1"]));
    let image = page.get("/api/image?id=local/web:v1").json();
    assert!(
        image["Config"]["ExposedPorts"]["8080/tcp"].is_object(),
        "{image}"
    );
    assert_eq!(
        page.get("/api/volumes").json()["Volumes"][0]["Name"],
        "data"
    );
    let named = |page: &Page| {
        let networks = page.get("/api/networks").json();
        networks
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["Name"] == "shop")
    };
    assert!(named(&page));
    for (kind, id) in [
        ("images", "local/web:v1"),
        ("volumes", "data"),
        ("networks", "shop"),
    ] {
        let gone = page.post(&format!("/api/{kind}/remove"), json!({ "id": id }));
        assert_eq!(gone.status, 200, "{kind}: {}", gone.text());
    }
    assert_eq!(page.get("/api/images").json(), json!([]));
    assert!(!named(&page));
}

#[test]
fn creates_volumes_and_networks_from_the_forms_fields() {
    let ui = Ui::start();
    let page = ui.page();
    let made = page.post(
        "/api/volumes/create",
        json!({ "name": "data", "DriverOpts": {"type": "none", "o": "bind", "device": "/"} }),
    );
    assert_eq!(made.status, 200, "{}", made.text());
    let volume: Value = serde_json::from_str(&ui.bocker(&["volume", "inspect", "data"])).unwrap();
    assert!(
        volume[0]["Options"]
            .as_object()
            .is_none_or(|o| o.is_empty()),
        "{volume}"
    );
    // Docker answers this with the old one, as if it were new.
    let again = page.post("/api/volumes/create", json!({ "name": "data" }));
    assert_eq!(again.status, 409);
    assert_eq!(
        again.json()["message"],
        "There is already a volume with the name data"
    );

    let form = json!({
        "name": "shop", "subnet": "10.77.0.0/24", "gateway": "10.77.0.9", "internal": true,
    });
    let made = page.post("/api/networks/create", form.clone());
    assert_eq!(made.status, 200, "{}", made.text());
    let network: Value = serde_json::from_str(&ui.bocker(&["network", "inspect", "shop"])).unwrap();
    assert_eq!(network[0]["Internal"], true);
    assert_eq!(
        network[0]["IPAM"]["Config"][0],
        json!({ "Subnet": "10.77.0.0/24", "Gateway": "10.77.0.9" })
    );
    assert_eq!(page.post("/api/networks/create", form).status, 409);
    let plain = json!({ "name": "plain", "subnet": "", "gateway": " ", "internal": false });
    let made = page.post("/api/networks/create", plain);
    assert_eq!(made.status, 200, "{}", made.text());

    for (kind, form) in [
        ("volumes", json!({ "name": "../a" })),
        ("volumes", json!({})),
        ("networks", json!({ "name": "a b" })),
        ("networks", json!({ "name": "net", "subnet": 5 })),
        ("networks", json!({ "name": "net", "subnet": "10.0.0" })),
        ("networks", json!({ "name": "net", "gateway": "10.0.0.1" })),
    ] {
        let refused = page.post(&format!("/api/{kind}/create"), form.clone());
        assert_eq!(refused.status, 400, "{kind} {form}: {}", refused.text());
    }
}

/// A container gets only the folders the form names, and the whole home
/// folder only with a separate yes, whatever sends the request.
#[test]
fn shares_folders_only_as_the_user_chose() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    let user = ui.temp.path().join("user").canonicalize().unwrap();
    let run = |folder: Value, agreed: bool| {
        page.post(
            "/api/containers/run",
            json!({"image": "local/web:v1", "folders": [folder], "shareHome": agreed}),
        )
    };
    let at = |host: &Path| json!({"host": host, "container": "/data"});

    let link = ui.temp.path().join("link");
    std::os::unix::fs::symlink(&user, &link).unwrap();
    let above = user.parent().unwrap();
    for host in [
        user.as_path(),
        &user.join("site/.."),
        &link,
        above,
        Path::new("/"),
    ] {
        let asked = run(at(host), false);
        assert_eq!(asked.status, 409, "{host:?}: {}", asked.text());
        assert_eq!(asked.json()["confirm"], "home");
    }
    for (folder, why) in [
        (json!({"host": "site", "container": "/data"}), "full path"),
        (at(&user.join("missing")), "no folder"),
        (at(&ui.temp.path().join("rootfs.tar")), "no folder"),
        (at(&ui.home), "Bocker keeps"),
        (
            json!({"host": user.join("site"), "container": "data"}),
            "full path",
        ),
        (
            json!({"host": user.join("site"), "container": "/a,source=/"}),
            "comma",
        ),
        (json!({"host": user.join("site"), "container": "/"}), "/"),
        (json!(user.join("site")), "folder"),
    ] {
        let refused = run(folder.clone(), true);
        assert_eq!(refused.status, 400, "{folder}: {}", refused.text());
        assert!(refused.text().contains(why), "{folder}: {}", refused.text());
    }
    // A comma would start another field of the mount.
    let comma = user.join("a,source=");
    fs::create_dir(&comma).unwrap();
    assert_eq!(run(at(&comma), true).status, 400);
    assert_eq!(page.get("/api/containers").json(), json!([]));

    let mounts = |answer: Response| {
        assert_eq!(answer.status, 200, "{}", answer.text());
        let id = answer.json()["Id"].as_str().unwrap().to_owned();
        page.get(&format!("/api/container?id={id}")).json()["Mounts"].clone()
    };
    let site = user.join("site");
    let shared = mounts(run(
        json!({"host": site, "container": "/data", "readOnly": true}),
        false,
    ));
    assert_eq!(shared.as_array().unwrap().len(), 1, "{shared}");
    assert_eq!(shared[0]["Source"], json!(site));
    assert_eq!(shared[0]["Destination"], "/data");
    assert_eq!(shared[0]["RW"], false);
    assert_eq!(mounts(run(at(&user), true))[0]["Source"], json!(user));

    // The page picks from the folders the server lists.
    let listed = page.get("/api/folders").json();
    assert_eq!(listed["path"], json!(user));
    assert_eq!(listed["folders"], json!(["a,source=", "site"]));
    let query: String =
        url::form_urlencoded::byte_serialize(site.to_str().unwrap().as_bytes()).collect();
    let listed = page.get(&format!("/api/folders?path={query}")).json();
    assert_eq!(listed["parent"], json!(user));
    assert_eq!(listed["folders"], json!(["css"]));
}

/// The page updates itself from the store's events, and leaves no reader
/// behind when it closes.
#[test]
fn events_stream_and_end_with_the_reader() {
    let ui = Ui::start();
    let page = ui.page();
    let headers = page.headers();
    let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let threads = || {
        fs::read_dir(format!("/proc/{}/task", ui.child.id()))
            .unwrap()
            .count()
    };
    let before = threads();
    let mut stream = ui.open("GET", "/api/events", &headers, "");
    let mut seen = String::new();
    let mut buffer = [0; 4096];
    while !seen.contains("\r\n\r\n") {
        let read = stream.read(&mut buffer).unwrap();
        seen += &String::from_utf8_lossy(&buffer[..read]);
    }
    thread::sleep(Duration::from_millis(200));
    ui.bocker(&["volume", "create", "data"]);
    // The answer comes in chunks, some as small as one word.
    while !seen.contains("volume") {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "{seen}");
        seen += &String::from_utf8_lossy(&buffer[..read]);
    }
    drop(stream);
    let deadline = Instant::now() + Duration::from_secs(5);
    while threads() > before {
        assert!(Instant::now() < deadline, "the closed stream is still read");
        thread::sleep(Duration::from_millis(50));
    }
}

/// The registry's own sign-in passes through, to the local registry only.
#[test]
fn relays_the_local_registry_and_nothing_else() {
    let registry = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = registry.local_addr().unwrap().port();
    let ui = Ui::start_with(&[("BOCKER_REGISTRY_PORT", &port.to_string())]);
    let page = ui.page();
    let served = thread::spawn(move || {
        let (mut stream, _) = registry.accept().unwrap();
        let mut head = String::new();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        while !head.ends_with("\r\n\r\n") {
            reader.read_line(&mut head).unwrap();
        }
        stream
            .write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic\r\nSet-Cookie: a=b\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        // Closing it isn't enough: a process that another test starts at the
        // time has a copy for a moment, which would still take connections.
        assert_eq!(
            unsafe { libc::shutdown(registry.as_raw_fd(), libc::SHUT_RD) },
            0
        );
        head
    });
    let mut headers = page.headers();
    headers.push(("Authorization", "Basic YTpi".into()));
    headers.push(("Cookie", "secret=1".into()));
    let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let answer = ui.send("GET", "/api/registry/v2/_catalog?n=5", &headers, "");
    assert_eq!((answer.status, answer.text().as_str()), (401, "{}"));
    // The browser would ask for a password, keep a cookie, or show a page.
    for header in ["www-authenticate", "set-cookie", "text/html"] {
        assert!(
            !answer.head.to_ascii_lowercase().contains(header),
            "{}",
            answer.head
        );
    }
    assert!(
        answer
            .head
            .contains(&format!("X-Bocker-Registry: 127.0.0.1:{port}")),
        "{}",
        answer.head
    );
    let head = served.join().unwrap();
    assert!(
        head.starts_with("GET /v2/_catalog?n=5 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("Authorization: Basic YTpi\r\n"), "{head}");
    for private in [page.key.as_str(), "secret=1"] {
        assert!(!head.contains(private), "{head}");
    }
    // Nothing listens there now. A process that another test starts can hold a
    // copy of the closed socket for a moment: it connects, and then resets.
    let deadline = Instant::now() + Duration::from_secs(5);
    let gone = loop {
        let gone = page.get("/api/registry/v2/");
        if gone.status != 502 || Instant::now() >= deadline {
            break gone;
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(gone.status, 503, "{}", gone.text());
    assert!(
        gone.text().contains("bocker registry serve"),
        "{}",
        gone.text()
    );
}

/// A registry that serves over HTTPS with the certificate of `bocker registry
/// https` shows as one over HTTP does.
#[test]
fn relays_a_registry_over_https() {
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port().to_string();
    drop(free);
    let ui = Ui::start_with(&[("BOCKER_REGISTRY_PORT", &port)]);
    let page = ui.page();
    ui.bocker(&["registry", "https", "setup", "--no-trust"]);
    let ask = |options: &[&str]| {
        let mut server = Ui::command(&ui.bin, &ui.home)
            .args(["registry", "serve", "--port", &port])
            .args(options)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let answer = page.get("/api/registry/v2/");
        server.kill().unwrap();
        server.wait().unwrap();
        answer
    };
    for (options, scheme) in [(&["--https"][..], "https"), (&[], "http")] {
        let answer = ask(options);
        assert_eq!(answer.status, 401, "{}", answer.text());
        for header in [
            format!("X-Bocker-Registry: 127.0.0.1:{port}"),
            format!("X-Bocker-Registry-Scheme: {scheme}"),
        ] {
            assert!(answer.head.contains(&header), "{}", answer.head);
        }
    }
    // A certificate that Bocker didn't make.
    let files = ui.home.join("registry/https");
    let other = ui.temp.path().join("other");
    fs::rename(&files, &other).unwrap();
    let (certificate, key) = (other.join("cert.pem"), other.join("key.pem"));
    let own = [
        "--tls-cert",
        certificate.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
    ];
    let without = ask(&own);
    ui.bocker(&["registry", "https", "setup", "--no-trust"]);
    for answer in [without, ask(&own)] {
        assert_eq!(answer.status, 502, "{}", answer.text());
        assert!(
            answer.text().contains("bocker registry serve --https"),
            "{}",
            answer.text()
        );
    }
}

/// Someone who forgot the password of their registry account sets a new one
/// from the page, which needs its key as for every action.
#[test]
fn sets_a_new_password_for_a_registry_account() {
    let ui = Ui::start();
    let page = ui.page();
    let users = || fs::read_to_string(ui.home.join("registry/users.json")).unwrap();
    for name in ["sam", "--password-stdin"] {
        let mut add = Ui::command(&ui.bin, &ui.home)
            .args(["registry", "user", "add", "--password-stdin", "--", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        add.stdin.take().unwrap().write_all(b"old").unwrap();
        assert!(add.wait().unwrap().success());
    }
    let before = users();
    let change = |body: Value| page.post("/api/registry-password", body);

    let unknown = change(json!({ "username": "sma", "password": "new" }));
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    assert_eq!(
        unknown.json()["message"],
        "There is no account called “sma” on this computer. Check the name."
    );
    for body in [
        json!({}),
        json!({ "username": "sam" }),
        json!({ "username": "sam", "password": "" }),
        json!({ "username": "", "password": "new" }),
        json!({ "username": ["sam"], "password": "new" }),
        json!({ "username": "s\u{0}m", "password": "new" }),
    ] {
        let refused = change(body.clone());
        assert_eq!(refused.status, 400, "{body}: {}", refused.text());
    }
    let body = r#"{"username":"sam","password":"new"}"#;
    let (host, origin) = (format!("127.0.0.1:{}", ui.port), ui.origin());
    let headers = [("Host", host.as_str()), ("Origin", origin.as_str())];
    let keyless = ui.send("POST", "/api/registry-password", &headers, body);
    assert_eq!(keyless.status, 401);
    assert_eq!(users(), before);

    // A name that looks like an option is a name.
    for name in ["sam", "--password-stdin"] {
        let before: Value = serde_json::from_str(&users()).unwrap();
        let changed = change(json!({ "username": name, "password": "new" }));
        assert_eq!(changed.status, 200, "{}", changed.text());
        let after: Value = serde_json::from_str(&users()).unwrap();
        assert_ne!(after[name], before[name]);
        assert_eq!(after.as_object().unwrap().len(), 2, "{after}");
    }
}

/// Names go to the Engine API as one path segment, and nothing but the
/// listed actions is there.
#[test]
fn offers_only_its_own_actions() {
    let ui = Ui::start();
    let page = ui.page();
    for id in [
        "../images/json",
        "a/b",
        "a?force=1",
        "a%2Fjson",
        "",
        "-x",
        "a b",
    ] {
        let refused = page.post("/api/containers/remove", json!({ "id": id }));
        assert_eq!(refused.status, 400, "{id:?}: {}", refused.text());
    }
    for path in [
        "/api/containers/exec",
        "/api/containers/create",
        "/api/build",
        "/containers/json",
        "/v1.47/containers/json",
    ] {
        assert_eq!(page.post(path, json!({ "id": "a" })).status, 404, "{path}");
    }
    assert_eq!(page.get("/api/containers/run").status, 404);
    assert_eq!(page.get("/../Cargo.toml").status, 404);
    // On Linux there is no VM to manage.
    assert_eq!(page.get("/api/machine").json()["state"], "none");
    assert_eq!(page.post("/api/machine/stop", json!({})).status, 404);
    let shell = json!({ "rows": 30, "cols": 100, "shareHome": true });
    assert_eq!(page.post("/api/shell", shell).status, 404);
}

/// The report that a user copies when something doesn't work: what `bocker
/// info` prints, word for word, and what this computer knows.
#[test]
fn diagnostics_say_what_bocker_info_says() {
    let ui = Ui::start();
    let page = ui.page();
    let printed = Ui::command(&ui.bin, &ui.home).arg("info").output().unwrap();
    // The command prints its warnings apart.
    let printed = [printed.stdout, printed.stderr].concat();
    let report = page.get("/api/diagnostics").json();
    assert_eq!(report["info"], String::from_utf8(printed).unwrap());
    assert_eq!(report["problem"], Value::Null);
    assert_eq!(report["outdated"], Value::Null);
    let version = env!("CARGO_PKG_VERSION");
    let facts = report["facts"].to_string();
    assert!(facts.contains(&format!("{version} (linux/")), "{facts}");
    assert!(facts.contains("this computer"), "{facts}");
    // What the page hides.
    let user = ui.temp.path().join("user").canonicalize().unwrap();
    assert_eq!(report["homes"][0], user.to_str().unwrap());
    // The label beside the name.
    assert_eq!(page.get("/api/machine").json()["version"], version);
}

/// The report matters most when the engine doesn't answer, and asking for it
/// never starts the VM.
#[test]
fn diagnostics_work_without_an_engine() {
    let ui = Ui::launch(&["--forward", "unix:///nowhere/engine.sock"], &[]);
    let report = ui.page().get("/api/diagnostics");
    assert_eq!(report.status, 200, "{}", report.text());
    let report = report.json();
    assert_eq!(report["info"], Value::Null);
    let problem = report["problem"].as_str().unwrap();
    assert!(problem.contains("doesn't answer"), "{problem}");
    let facts = report["facts"].to_string();
    assert!(facts.contains("unix:///nowhere/engine.sock"), "{facts}");

    let tools = tempfile::tempdir().unwrap();
    let (wsl, log) = (tools.path().join("wsl"), tools.path().join("log"));
    fs::write(
        &wsl,
        format!("#!/bin/sh\necho \"$*\" >> {}\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&wsl, fs::Permissions::from_mode(0o700)).unwrap();
    let ui = Ui::launch(
        &[],
        &[
            ("BOCKER_MACHINE_DRIVER", "wsl"),
            ("BOCKER_WSL_PATH", wsl.to_str().unwrap()),
        ],
    );
    let report = ui.page().get("/api/diagnostics").json();
    assert_eq!(report["info"], Value::Null);
    assert_eq!(report["problem"], "The Bocker VM is stopped");
    let facts = report["facts"].to_string();
    assert!(facts.contains("Bocker VM (WSL2), not created"), "{facts}");
    let asked = fs::read_to_string(&log).unwrap();
    assert!(
        asked.lines().all(|line| line.starts_with("--list")),
        "{asked}"
    );
}

/// The terminal's look is a file that the user edits, and the page changes.
#[test]
fn keeps_the_terminal_settings_in_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let (real, link) = (folder.path().join("real.json"), folder.path().join("link"));
    fs::write(
        &real,
        r##"{"fontSize": 16, "themes": {"Mine": {"red": "#ff0000"}}}"##,
    )
    .unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let ui = Ui::start_with(&[("BOCKER_UI_TERMINAL_PATH", link.to_str().unwrap())]);
    let page = ui.page();
    let read = || serde_json::from_slice::<Value>(&fs::read(&real).unwrap()).unwrap();

    let answer = page.get("/api/terminal").json();
    assert_eq!(answer["theme"], "Match the app");
    assert_eq!(answer["path"], link.to_str().unwrap());

    // A change keeps the rest of the file, and a link stays a link.
    let changed = page.post("/api/terminal", json!({ "theme": "Mine" }));
    assert_eq!(changed.json()["theme"], "Mine", "{}", changed.text());
    assert_eq!(read()["fontSize"], 16);
    assert_eq!(read()["themes"]["Mine"]["red"], "#ff0000");
    assert!(link.is_symlink());

    // A bad change leaves the file alone.
    let before = fs::read(&real).unwrap();
    for bad in [
        json!({ "theme": "None" }),
        json!({ "path": "/x" }),
        json!([]),
    ] {
        assert_eq!(page.post("/api/terminal", bad.clone()).status, 400, "{bad}");
    }
    assert_eq!(fs::read(&real).unwrap(), before);

    // Null deletes, and a file with a mistake is never written over.
    let gone = json!({ "theme": null, "themes": { "Mine": null } });
    assert_eq!(page.post("/api/terminal", gone).status, 200);
    assert_eq!(read(), json!({ "fontSize": 16 }));
    fs::write(&real, "{ oops").unwrap();
    let answer = page.get("/api/terminal").json();
    assert!(answer["error"].as_str().unwrap().contains("mistake"));
    assert_eq!(
        page.post("/api/terminal", json!({ "theme": "Nord" }))
            .status,
        409
    );
    assert_eq!(fs::read(&real).unwrap(), b"{ oops");
}

/// The form's fields reach the container as they are, or not at all.
#[test]
fn checks_every_field_of_the_run_form() {
    let ui = Ui::start();
    ui.image("local/web:v1");
    let page = ui.page();
    for (field, value, why) in [
        ("image", json!("--privileged"), "name of an image"),
        ("image", json!(null), "name of an image"),
        ("name", json!("a/b"), "name or ID"),
        ("env", json!(["NOVALUE"]), "NAME=VALUE"),
        ("env", json!(["=x"]), "NAME=VALUE"),
        ("env", json!("A=1"), "list"),
        ("command", json!(["sh", 1]), "list"),
        ("folders", json!("/"), "list"),
        ("hostPort", json!(65536), "65535"),
        ("containerPort", json!("80"), "65535"),
    ] {
        let mut form = json!({ "image": "local/web:v1" });
        form[field] = value.clone();
        let refused = page.post("/api/containers/run", form);
        assert_eq!(refused.status, 400, "{field} {value}: {}", refused.text());
        assert!(refused.text().contains(why), "{field}: {}", refused.text());
    }
    assert_eq!(page.get("/api/containers").json(), json!([]));

    let run = page.post(
        "/api/containers/run",
        json!({
            "image": "local/web:v1", "name": " web ", "command": ["/bin/sh", "-c", "echo 'a  b'"],
        }),
    );
    assert_eq!(run.status, 200, "{}", run.text());
    let details = page.get("/api/container?id=web").json();
    assert_eq!(
        details["Config"]["Cmd"],
        json!(["/bin/sh", "-c", "echo 'a  b'"])
    );
}

#[test]
fn lists_folders_for_the_picker() {
    let ui = Ui::start();
    let page = ui.page();
    let user = ui.temp.path().join("user").canonicalize().unwrap();
    for name in [".hidden", "Beta", "alpha"] {
        fs::create_dir(user.join(name)).unwrap();
    }
    fs::write(user.join("file"), "").unwrap();
    let listed = page.get("/api/folders").json();
    assert_eq!(listed["folders"], json!(["alpha", "Beta", "site"]));
    assert_eq!(page.get("/api/folders?path=site").status, 400);
    let missing = page.get("/api/folders?path=/nowhere");
    assert_eq!(missing.status, 404, "{}", missing.text());
    assert!(missing.text().contains("/nowhere"), "{}", missing.text());
    assert_eq!(
        page.get("/api/folders?path=/").json()["parent"],
        json!(null)
    );
}

/// `--forward` shows another Engine API, which may answer in ways that
/// Bocker's own doesn't.
#[test]
fn shows_another_engine_and_survives_its_answers() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("engine.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let (sender, created) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).unwrap() > 0 {}
            let (_, rest) = head.split_once("Content-Length: ").unwrap();
            let mut sent = vec![0; rest.lines().next().unwrap().parse().unwrap()];
            reader.read_exact(&mut sent).unwrap();
            let (status, kind, body) = match head.split(' ').nth(1).unwrap() {
                "/containers/json?all=1" => ("200 OK", "application/json", r#"[{"Id":"far"}]"#),
                // The output of a terminal has no frames.
                path if path.starts_with("/containers/a/logs") => (
                    "200 OK",
                    "application/vnd.docker.raw-stream",
                    "plain output\n",
                ),
                "/containers/json" => (
                    "200 OK",
                    "application/json",
                    r#"[{"Id":"busy"},{"Id":"old"},{"Id":"../x"}]"#,
                ),
                // Like an engine in a VM, which can be older than this program.
                "/containers/old/stats?stream=0&one-shot=1" => (
                    "404 Not Found",
                    "application/json",
                    r#"{"message":"page not found"}"#,
                ),
                "/containers/busy/stats?stream=0&one-shot=1" => (
                    "200 OK",
                    "application/json",
                    r#"{"cpu_stats":{"cpu_usage":{"total_usage":7},"system_cpu_usage":90,"online_cpus":4},"memory_stats":{"usage":50,"limit":200,"stats":{"inactive_file":20}}}"#,
                ),
                "/volumes" => ("200 OK", "text/html", "<script>1</script>"),
                "/containers/create?name=web" => {
                    sender.send(sent).unwrap();
                    ("201 Created", "application/json", r#"{"Id":"b2"}"#)
                }
                "/containers/b2/start" => ("204 No Content", "text/plain", ""),
                "/containers/a/stop" => ("304 Not Modified", "text/plain", ""),
                _ => ("500 Internal Server Error", "text/plain", "oops"),
            };
            let length = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\r\n{body}"
            );
        }
    });
    let ui = Ui::launch(&["--forward", &format!("unix://{}", socket.display())], &[]);
    let page = ui.page();
    assert_eq!(page.get("/api/containers").json()[0]["Id"], "far");
    assert_eq!(page.get("/api/logs?id=a").text(), "plain output\n");
    // The page computes the rest from two of these.
    assert_eq!(
        page.get("/api/usage").json(),
        json!({ "busy": { "cpu": 7, "system": 90, "cpus": 4, "memory": 30, "limit": 200 } })
    );
    // Stopped already, which is what the user wanted.
    let stopped = page.post("/api/containers/stop", json!({ "id": "a" }));
    assert_eq!((stopped.status, stopped.json()), (200, json!({})));
    // A port is for this computer only.
    let form = json!({ "image": "a", "name": "web", "hostPort": 8081, "containerPort": 80 });
    let run = page.post("/api/containers/run", form);
    assert_eq!((run.status, run.json()), (200, json!({ "Id": "b2" })));
    let container: Value = serde_json::from_slice(&created.recv().unwrap()).unwrap();
    assert_eq!(
        container["HostConfig"]["PortBindings"],
        json!({ "80/tcp": [{ "HostIp": "127.0.0.1", "HostPort": "8081" }] })
    );
    // Only JSON passes, never a page.
    let odd = page.get("/api/volumes");
    assert_eq!(odd.status, 502, "{}", odd.text());
    assert!(!odd.text().contains("script"), "{}", odd.text());
    let failed = page.get("/api/networks");
    assert_eq!(failed.status, 500);
    assert!(failed.json()["message"].as_str().unwrap().contains("500"));
    // It has no VM that this command could stop.
    assert_eq!(page.get("/api/machine").json()["state"], "none");
    fs::remove_file(&socket).unwrap();
    let gone = page.get("/api/containers");
    assert_eq!(gone.status, 503, "{}", gone.text());
}

/// Idle connections can't use up the computer, and a place comes free when
/// one closes.
#[test]
fn limits_its_connections() {
    let ui = Ui::start();
    let page = ui.page();
    let headers = page.headers();
    let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let mut idle: Vec<_> = (0..64)
        .map(|_| TcpStream::connect(("127.0.0.1", ui.port)).unwrap())
        .collect();
    let asks = || {
        let mut answer = Vec::new();
        let mut stream = TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
        let request = format!(
            "GET / HTTP/1.1\r\n{}: {}\r\n\r\n",
            headers[0].0, headers[0].1
        );
        let _ = stream.write_all(request.as_bytes());
        let _ = stream.read_to_end(&mut answer);
        answer.starts_with(b"HTTP/1.1 200")
    };
    assert!(!asks());
    idle.clear();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !asks() {
        assert!(Instant::now() < deadline, "no place came free");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Pulls from a registry that isn't there: the failure reaches the page.
#[test]
fn a_failed_pull_says_why() {
    let ui = Ui::start();
    let page = ui.page();
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let pull = page.post(
        "/api/images/pull",
        json!({ "image": format!("127.0.0.1:{port}/none:v1") }),
    );
    assert!(pull.status >= 400, "{}", pull.text());
    assert!(
        pull.json()["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
    assert_eq!(
        page.post("/api/images/pull", json!({"image": ""})).status,
        400
    );
}

#[test]
fn another_program_can_start_it_and_end_it() {
    let temp = tempfile::tempdir().unwrap();
    let command = |args: &[&str]| {
        let mut command = Command::new(BOCKER);
        command
            .args(["ui", "--json"])
            .args(args)
            .env("BOCKER_HOME", temp.path().join("store"))
            .env_remove("BOCKER_HOST")
            .env_remove("BOCKER_MACHINE_DRIVER");
        command
    };
    let mut child = command(&["--exit-with-stdin", "--port", "0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let details: Value = serde_json::from_str(&line).expect(&line);
    assert_eq!(details["reused"], false);
    let (address, code) = details["url"].as_str().unwrap().split_once("/#").unwrap();
    let port: u16 = address
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(code.len(), 64, "{line}");

    // A second one hands over a page of the first, and ends.
    let second = command(&["--port", &port.to_string()]).output().unwrap();
    let again: Value = serde_json::from_slice(&second.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&second.stderr)));
    assert_eq!(again["reused"], true);
    assert!(again["url"].as_str().unwrap().starts_with(address));
    assert_ne!(again["url"], details["url"]);

    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "it still runs");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

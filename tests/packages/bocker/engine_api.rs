//! The Docker Engine API served by `bocker system service`. Requests go over
//! the Unix socket as raw HTTP, and through the real `docker` CLI when one is
//! installed. No Docker daemon is used.

use std::{
    fs,
    io::{Cursor, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

/// A stand-in for youki, enough to start, stop and probe containers. A
/// container named `exits` exits with status 37. A container whose command
/// starts with `/bin/sh` runs that command on the host, with the stdio the
/// runtime gets, and exits with its status; `exec` does the same. Other
/// containers run until killed. A spec that names a network namespace by
/// path (a container on a user-defined network) makes it join the holder's
/// user and network namespaces first, as youki does, keeping its PID.
const RUNTIME: &str = r#"#!/bin/sh
set -eu
# In one step, so that nobody reads half a file.
set_state() {
  printf '{"status":"%s"}\n' "$2" > "$root/$1/state.$$"
  /bin/mv -f "$root/$1/state.$$" "$root/$1/state"
}
# Whether a process (in a spec, or a process file with key ".") runs /bin/sh.
SHELL_COMMAND='import json, sys
p = json.load(open(sys.argv[1]))
p = p if sys.argv[2:] == ["."] else p["process"]
sys.exit(0 if p["args"][:1] == ["/bin/sh"] else 1)'
# Runs that process on the host with its environment.
RUN_PROCESS='import json, os, sys
p = json.load(open(sys.argv[1]))
p = p if sys.argv[2] == "." else p["process"]
if sys.argv[3:]:
    open(sys.argv[3], "w").write(str(os.getpid()))
env = dict(e.split("=", 1) for e in p.get("env", []))
os.path.isdir(p.get("cwd", "")) and os.chdir(p["cwd"])
os.execve(p["args"][0], p["args"], env)'
# Exits 0 when the spec joins a network namespace by path.
JOINS_NETWORK='import json, sys
spec = json.load(open(sys.argv[1]))
sys.exit(0 if any(n["type"] == "network" and n.get("path") for n in spec["linux"]["namespaces"]) else 1)'
# Joins the spec's user and network namespaces, then runs the rest again.
JOIN='import json, os, sys
spec = json.load(open(sys.argv[1]))
paths = {n["type"]: n.get("path") for n in spec["linux"]["namespaces"]}
for kind, flag in (("user", os.CLONE_NEWUSER), ("network", os.CLONE_NEWNET)):
    with open(paths[kind]) as namespace:
        os.setns(namespace.fileno(), flag)
os.environ["FAKE_JOINED"] = "1"
os.execv("/bin/sh", ["/bin/sh"] + sys.argv[2:])'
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
  kill)
    set_state "$1" stopped
    # Any signal ends a command on the host, so that nothing outlives its test.
    if [ -f "$root/$1/workload" ]; then
      /bin/kill -s KILL "$(/bin/cat "$root/$1/workload")" 2>/dev/null || :
    fi ;;
  delete) /bin/rm -rf "$root/$1" ;;
  run)
    detach=false
    next_pid=false
    next_bundle=false
    pid_file=
    bundle=
    for name in "$@"; do
      if [ "$next_pid" = true ]; then pid_file=$name; next_pid=false; fi
      if [ "$next_bundle" = true ]; then bundle=$name; next_bundle=false; fi
      if [ "$name" = "--pid-file" ]; then next_pid=true; fi
      if [ "$name" = "--bundle" ]; then next_bundle=true; fi
      if [ "$name" = "--detach" ]; then detach=true; fi
    done
    if [ -z "${FAKE_JOINED:-}" ] && [ -n "$bundle" ] && /usr/bin/python3 -c "$JOINS_NETWORK" "$bundle/config.json"; then
      exec /usr/bin/python3 -c "$JOIN" "$bundle/config.json" "$0" --root "$root" run "$@"
    fi
    /bin/mkdir -p "$root/$name"
    set_state "$name" running
    if [ -n "$pid_file" ]; then printf '%s\n' "$$" > "$pid_file"; fi
    if [ -n "$bundle" ] && /usr/bin/python3 -c "$SHELL_COMMAND" "$bundle/config.json"; then
      set +e
      /usr/bin/python3 -c "$RUN_PROCESS" "$bundle/config.json" process "$root/$name/workload"
      code=$?
      set_state "$name" stopped
      exit $code
    fi
    if [ "$name" = exits ]; then
      set_state "$name" stopped
      exit 37
    fi
    if [ "$detach" = false ]; then
      while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
        /bin/sleep 0.05
      done
    fi ;;
  exec)
    if [ "$1" = "--process" ] && /usr/bin/python3 -c "$SHELL_COMMAND" "$2" .; then
      exec /usr/bin/python3 -c "$RUN_PROCESS" "$2" .
    fi
    # As youki does for a program that isn't there.
    if /bin/grep -q '"nosuch"' "$2"; then
      echo '{"level":"error","msg":"executable not found in $PATH"}' > "$log"
      exit 255
    fi
    exit 0 ;;
  pause) set_state "$1" paused ;;
  resume) set_state "$1" running ;;
  update) exit 0 ;;
  *) exit 99 ;;
esac
"#;
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Service {
    child: Child,
    bin: PathBuf,
    socket: PathBuf,
    home: PathBuf,
    temp: tempfile::TempDir,
}

impl Service {
    fn start() -> Self {
        Self::start_with(&[])
    }

    fn start_with(env: &[(&str, &str)]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("store");
        let socket = temp.path().join("run/docker.sock");
        // Bocker runs youki from its own directory: link the binary next to a
        // stand-in runtime, on the binary's filesystem.
        let source = Path::new(BOCKER);
        let bin = tempfile::tempdir_in(source.parent().unwrap())
            .unwrap()
            .keep();
        fs::hard_link(source, bin.join("bocker")).unwrap();
        fs::write(bin.join("youki"), RUNTIME).unwrap();
        fs::set_permissions(bin.join("youki"), fs::Permissions::from_mode(0o700)).unwrap();
        let child = Command::new(bin.join("bocker"))
            .args(["system", "service", "--host"])
            .arg(format!("unix://{}", socket.display()))
            .env("BOCKER_HOME", &home)
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "the service didn't listen on {}",
                socket.display()
            );
            thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            bin,
            socket,
            home,
            temp,
        }
    }

    fn bocker(&self) -> Command {
        let mut command = Command::new(self.bin.join("bocker"));
        command
            .env("BOCKER_HOME", &self.home)
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .env("DOCKER_CONFIG", self.temp.path().join("no-docker-config"))
            .env_remove("BOCKER_HOST");
        command
    }

    fn request(&self, method: &str, path: &str) -> Response {
        self.send(method, path, None)
    }

    /// Sends a request with an optional JSON body.
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Response {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        let body = body.map_or_else(Vec::new, |b| serde_json::to_vec(b).unwrap());
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(&body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        Response::parse(&raw)
    }

    /// The installed docker CLI pointed at this service, or None.
    fn docker(&self) -> Option<Command> {
        let docker = std::env::var("BOCKER_TEST_DOCKER").unwrap_or_else(|_| "docker".into());
        Command::new(&docker).arg("--version").output().ok()?;
        let mut command = Command::new(docker);
        command
            .env("DOCKER_HOST", format!("unix://{}", self.socket.display()))
            .env("DOCKER_CONFIG", self.temp.path().join("docker-config"))
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_API_VERSION");
        Some(command)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.bin);
    }
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn parse(raw: &[u8]) -> Self {
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("no end of headers");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        let mut body = raw[split + 4..].to_vec();
        if headers
            .iter()
            .any(|(n, v)| n == "transfer-encoding" && v.eq_ignore_ascii_case("chunked"))
        {
            body = dechunk(&body);
        }
        Self {
            status,
            headers,
            body,
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
}

fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n").unwrap();
        let size =
            usize::from_str_radix(std::str::from_utf8(&body[..line_end]).unwrap().trim(), 16)
                .unwrap();
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&body[line_end + 2..line_end + 2 + size]);
        body = &body[line_end + 4 + size..];
    }
}

fn rootfs(path: &Path) {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(5);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "hello.txt", Cursor::new(b"hello"))
        .unwrap();
    fs::write(path, archive.into_inner().unwrap()).unwrap();
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn ping_reports_the_api_version() {
    let service = Service::start();
    let ping = service.request("GET", "/_ping");
    assert_eq!(ping.status, 200);
    assert_eq!(text(&ping.body), "OK");
    assert_eq!(ping.header("api-version"), Some("1.50"));
    assert_eq!(ping.header("ostype"), Some("linux"));
    assert_eq!(ping.header("docker-experimental"), Some("false"));
    assert_eq!(
        ping.header("server"),
        Some(format!("Bocker/{VERSION} (linux)").as_str())
    );
    let head = service.request("HEAD", "/_ping");
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.header("api-version"), Some("1.50"));
    assert_eq!(service.request("GET", "/v1.47/_ping").status, 200);
}

#[test]
fn the_socket_is_private() {
    let service = Service::start();
    let mode = fs::metadata(&service.socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn version_describes_bocker() {
    let service = Service::start();
    for path in ["/version", "/v1.47/version", "/v1.24/version"] {
        let response = service.request("GET", path);
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(response.header("content-type"), Some("application/json"));
        let version = response.json();
        assert_eq!(version["Version"], VERSION);
        assert_eq!(version["ApiVersion"], "1.50");
        assert_eq!(version["MinAPIVersion"], "1.24");
        assert_eq!(version["Os"], "linux");
        assert_eq!(
            version["Arch"],
            if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "amd64"
            }
        );
        assert_eq!(version["Platform"]["Name"], format!("Bocker {VERSION}"));
        assert_eq!(version["Components"][0]["Name"], "Engine");
        assert_eq!(version["Components"][0]["Version"], VERSION);
        assert!(
            version["KernelVersion"]
                .as_str()
                .is_some_and(|k| !k.is_empty())
        );
    }
}

#[test]
fn refuses_unsupported_api_versions_and_unknown_paths() {
    let service = Service::start();
    let new = service.request("GET", "/v1.99/version");
    assert_eq!(new.status, 400);
    assert_eq!(
        new.json()["message"],
        "client version 1.99 is too new. Maximum supported API version is 1.50"
    );
    let old = service.request("GET", "/v1.12/version");
    assert_eq!(old.status, 400);
    assert_eq!(
        old.json()["message"],
        "client version 1.12 is too old. Minimum supported API version is 1.24, please upgrade your client to a newer version"
    );
    let missing = service.request("GET", "/v1.47/no/such/endpoint");
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["message"], "page not found");
    let wrong_method = service.request("DELETE", "/version");
    assert_eq!(wrong_method.status, 404);
}

#[test]
fn info_reports_the_hosts_cgroup_version() {
    // A directory that isn't a cgroup v2 mount, as on a cgroup v1 host.
    let v1 = tempfile::tempdir().unwrap();
    let root = v1.path().to_str().unwrap();
    let service = Service::start_with(&[("BOCKER_CGROUP_ROOT_PATH", root)]);
    let info = service.request("GET", "/info").json();
    assert_eq!(info["CgroupVersion"], "1");
    let warning = info["Warnings"][0].as_str().unwrap();
    assert!(warning.contains("need cgroup v2"), "{warning}");

    let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
    let v2 = mounts
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .find(|fields| fields[2] == "cgroup2")
        .expect("a cgroup v2 mount")[1];
    let service = Service::start_with(&[("BOCKER_CGROUP_ROOT_PATH", v2)]);
    let info = service.request("GET", "/info").json();
    assert_eq!(info["CgroupVersion"], "2");
    assert_eq!(info["Warnings"], serde_json::json!([]));
}

#[test]
fn info_counts_the_store() {
    let service = Service::start();
    let empty = service.request("GET", "/info").json();
    assert_eq!(empty["Images"], 0);
    assert_eq!(empty["Containers"], 0);

    let archive = service.temp.path().join("rootfs.tar");
    rootfs(&archive);
    let import = service
        .bocker()
        .arg("import")
        .arg(&archive)
        .arg("sample:local")
        .output()
        .unwrap();
    assert!(import.status.success(), "{}", text(&import.stderr));

    let info = service.request("GET", "/v1.47/info").json();
    assert_eq!(info["Images"], 1);
    assert_eq!(info["Containers"], 0);
    assert_eq!(info["ContainersRunning"], 0);
    assert_eq!(info["ServerVersion"], VERSION);
    assert_eq!(info["OSType"], "linux");
    assert_eq!(info["Driver"], "bocker");
    assert_eq!(info["DefaultRuntime"], "youki");
    assert_eq!(info["DockerRootDir"], service.home.to_str().unwrap());
    assert!(info["NCPU"].as_u64().unwrap() >= 1);
    assert!(info["MemTotal"].as_u64().unwrap() > 0);
    let security: Vec<_> = info["SecurityOptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(security.contains(&"name=rootless"), "{security:?}");
}

#[test]
fn the_docker_cli_talks_to_bocker() {
    let service = Service::start();
    let Some(mut docker) = service.docker() else {
        eprintln!("skipped: no docker CLI");
        return;
    };
    let version = docker
        .args([
            "version",
            "--format",
            "{{.Server.Version}}|{{.Server.APIVersion}}|{{.Server.Os}}",
        ])
        .output()
        .unwrap();
    assert!(version.status.success(), "{}", text(&version.stderr));
    assert_eq!(
        text(&version.stdout).trim(),
        format!("{VERSION}|1.50|linux")
    );

    let archive = service.temp.path().join("rootfs.tar");
    rootfs(&archive);
    let import = service
        .bocker()
        .arg("import")
        .arg(&archive)
        .arg("sample:local")
        .output()
        .unwrap();
    assert!(import.status.success(), "{}", text(&import.stderr));
    let info = service
        .docker()
        .unwrap()
        .args([
            "info",
            "--format",
            "{{.Images}}|{{.ServerVersion}}|{{.OSType}}|{{.Driver}}",
        ])
        .output()
        .unwrap();
    assert!(info.status.success(), "{}", text(&info.stderr));
    assert_eq!(
        text(&info.stdout).trim(),
        format!("1|{VERSION}|linux|bocker")
    );
}

// Slice E2: read-only images, containers, networks, volumes and disk usage.

impl Service {
    /// Runs bocker against this service's store and returns its stdout.
    fn run(&self, args: &[&str]) -> String {
        let output = self.bocker().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "bocker {args:?}: {}",
            text(&output.stderr)
        );
        text(&output.stdout).trim().to_owned()
    }

    /// Imports a one-file image as `sample:local` and returns its ID.
    fn sample_image(&self) -> String {
        let archive = self.temp.path().join("rootfs.tar");
        rootfs(&archive);
        self.run(&["import", archive.to_str().unwrap(), "sample:local"])
    }

    fn get(&self, path: &str) -> Value {
        let response = self.request("GET", path);
        assert_eq!(response.status, 200, "{path}: {}", text(&response.body));
        response.json()
    }

    fn missing(&self, path: &str, message: &str) {
        let response = self.request("GET", path);
        assert_eq!(response.status, 404, "{path}: {}", text(&response.body));
        assert_eq!(response.json()["message"], message, "{path}");
    }

    fn docker_output(&self, args: &[&str]) -> Option<String> {
        let output = self.docker()?.args(args).output().unwrap();
        assert!(
            output.status.success(),
            "docker {args:?}: {}",
            text(&output.stderr)
        );
        Some(text(&output.stdout).trim().to_owned())
    }
}

/// Percent-encodes a query parameter value.
fn query(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn names(list: &Value, field: &str) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item[field].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn lists_and_inspects_images() {
    let service = Service::start();
    assert_eq!(service.get("/images/json"), serde_json::json!([]));
    let id = service.sample_image();
    assert!(id.starts_with("sha256:"), "{id}");

    let images = service.get("/v1.47/images/json");
    assert_eq!(images.as_array().unwrap().len(), 1, "{images}");
    let image = &images[0];
    assert_eq!(image["Id"], id.as_str());
    assert_eq!(image["RepoTags"], serde_json::json!(["sample:local"]));
    assert_eq!(image["ParentId"], "");
    assert!(image["Created"].is_i64(), "{image}");
    assert!(image["Size"].as_u64().unwrap() > 0, "{image}");

    let other = query(r#"{"reference":["other*"]}"#);
    assert_eq!(
        service.get(&format!("/images/json?filters={other}")),
        serde_json::json!([])
    );
    let sample = query(r#"{"reference":["sample"]}"#);
    assert_eq!(
        names(
            &service.get(&format!("/images/json?filters={sample}")),
            "Id"
        ),
        std::slice::from_ref(&id)
    );
    let dangling = query(r#"{"dangling":["true"]}"#);
    assert_eq!(
        service.get(&format!("/images/json?filters={dangling}")),
        serde_json::json!([])
    );

    for name in ["sample:local", id.as_str(), &id[7..19]] {
        let inspect = service.get(&format!("/images/{name}/json"));
        assert_eq!(inspect["Id"], id.as_str(), "{name}");
        assert_eq!(inspect["RepoTags"], serde_json::json!(["sample:local"]));
        assert_eq!(inspect["Os"], "linux");
        assert_eq!(inspect["RootFS"]["Type"], "layers");
        assert!(inspect["Created"].is_string(), "{inspect}");
        assert!(inspect["Size"].as_u64().unwrap() > 0);
    }
    let history = service.get("/images/sample:local/history");
    assert!(history.is_array(), "{history}");
    assert_eq!(history[0]["Id"], id.as_str());

    service.missing("/images/nope/json", "No such image: nope:latest");
    service.missing("/images/nope:1/history", "No such image: nope:1");
}

#[test]
fn lists_and_inspects_containers() {
    let service = Service::start();
    let image = service.sample_image();
    service.run(&[
        "create",
        "--name",
        "web",
        "--label",
        "app=demo",
        "sample:local",
        "/hello.txt",
        "now",
    ]);
    let id = service.run(&["ps", "-aq", "--no-trunc"]);
    assert_eq!(id.len(), 64, "{id}");

    assert_eq!(service.get("/containers/json"), serde_json::json!([]));
    let all = service.get("/containers/json?all=1");
    assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    let summary = &all[0];
    assert_eq!(summary["Id"], id.as_str());
    assert_eq!(summary["Names"], serde_json::json!(["/web"]));
    assert_eq!(summary["Image"], "sample:local");
    assert_eq!(summary["ImageID"], image.as_str());
    assert_eq!(summary["Command"], "/hello.txt now");
    assert_eq!(summary["State"], "created");
    assert_eq!(summary["Status"], "Created");
    assert_eq!(summary["Labels"]["app"], "demo");
    assert!(summary["Created"].is_i64(), "{summary}");
    assert_eq!(summary["Ports"], serde_json::json!([]));

    for (filters, expected) in [
        (r#"{"label":["app=demo"]}"#, 1),
        (r#"{"label":["app=other"]}"#, 0),
        (r#"{"name":["we"]}"#, 1),
        (r#"{"name":["nope"]}"#, 0),
        (r#"{"status":["created"]}"#, 1),
        (r#"{"status":["exited"]}"#, 0),
    ] {
        let found = service.get(&format!(
            "/containers/json?all=true&filters={}",
            query(filters)
        ));
        assert_eq!(found.as_array().unwrap().len(), expected, "{filters}");
    }
    let prefix = &id[..12];
    let by_id = service.get(&format!(
        "/containers/json?all=1&filters={}",
        query(&format!(r#"{{"id":["{prefix}"]}}"#))
    ));
    assert_eq!(names(&by_id, "Id"), std::slice::from_ref(&id));
    let bad = service.request(
        "GET",
        &format!("/containers/json?filters={}", query(r#"{"bogus":["x"]}"#)),
    );
    assert_eq!(bad.status, 400);
    assert_eq!(bad.json()["message"], "invalid filter 'bogus'");

    for name in ["web", "/web", prefix, id.as_str()] {
        let inspect = service.get(&format!("/containers/{name}/json"));
        assert_eq!(inspect["Id"], id.as_str(), "{name}");
        assert_eq!(inspect["Name"], "/web");
        assert_eq!(inspect["Image"], image.as_str());
        assert_eq!(inspect["Path"], "/hello.txt");
        assert_eq!(inspect["Args"], serde_json::json!(["now"]));
        assert_eq!(inspect["State"]["Status"], "created");
        assert_eq!(inspect["State"]["Running"], false);
        assert_eq!(inspect["State"]["ExitCode"], 0);
        assert_eq!(inspect["Config"]["Image"], "sample:local");
        assert_eq!(inspect["Config"]["Labels"]["app"], "demo");
        assert_eq!(inspect["Config"]["Hostname"], "web");
        assert!(inspect["Created"].is_string(), "{inspect}");
        assert_eq!(inspect["HostConfig"]["NetworkMode"], "none");
    }
    service.missing("/containers/nope/json", "No such container: nope");
}

#[test]
fn lists_and_inspects_networks_and_volumes() {
    let service = Service::start();
    let network = service.run(&["network", "create", "front"]);
    service.run(&["volume", "create", "data"]);

    // Bocker has no bridge network; its default is none.
    assert_eq!(
        names(&service.get("/networks"), "Name"),
        ["front", "host", "none"]
    );
    let expected: Value =
        serde_json::from_str(&service.run(&["network", "inspect", "front"])).unwrap();
    for name in ["front", &network[..12]] {
        let inspect = service.get(&format!("/networks/{name}"));
        assert_eq!(inspect["Id"], network.as_str(), "{name}");
        assert_eq!(inspect["IPAM"], expected[0]["IPAM"]);
        assert_eq!(inspect["Driver"], "bridge");
    }
    let custom = query(r#"{"name":["fro"]}"#);
    assert_eq!(
        names(&service.get(&format!("/networks?filters={custom}")), "Name"),
        ["front"]
    );
    // The Docker CLI parses every creation time.
    assert_eq!(
        service.get("/networks/host")["Created"],
        "0001-01-01T00:00:00Z"
    );
    service.missing("/networks/nope", "network nope not found");

    let volumes = service.get("/volumes");
    assert_eq!(names(&volumes["Volumes"], "Name"), ["data"]);
    assert_eq!(volumes["Warnings"], serde_json::json!([]));
    let volume = service.get("/v1.47/volumes/data");
    assert_eq!(volume["Name"], "data");
    assert_eq!(volume["Driver"], "local");
    assert_eq!(
        volume["Mountpoint"],
        service.home.join("volumes/data/_data").to_str().unwrap()
    );
    for (filters, expected) in [
        (r#"{"name":["dat"]}"#, 1),
        (r#"{"name":["other"]}"#, 0),
        (r#"{"dangling":["true"]}"#, 1),
        (r#"{"dangling":["false"]}"#, 0),
    ] {
        let found = service.get(&format!("/volumes?filters={}", query(filters)));
        assert_eq!(
            found["Volumes"].as_array().unwrap().len(),
            expected,
            "{filters}"
        );
    }
    service.missing("/volumes/nope", "get nope: no such volume");
}

#[test]
fn system_df_reports_disk_usage() {
    let service = Service::start();
    let image = service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    service.run(&["volume", "create", "data"]);
    let df = service.get("/system/df");
    assert!(df["LayersSize"].as_u64().unwrap() > 0, "{df}");
    assert_eq!(names(&df["Images"], "Id"), [image]);
    assert_eq!(df["Images"][0]["Containers"], 1);
    assert_eq!(names(&df["Containers"], "Image"), ["sample:local"]);
    assert_eq!(names(&df["Volumes"], "Name"), ["data"]);
    assert_eq!(df["Volumes"][0]["UsageData"]["RefCount"], 0);
    assert_eq!(df["BuildCache"], serde_json::json!([]));
}

#[test]
fn the_docker_cli_reads_the_store() {
    let service = Service::start();
    if service.docker().is_none() {
        eprintln!("skipped: no docker CLI");
        return;
    }
    let image = service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    let id = service.run(&["ps", "-aq", "--no-trunc"]);
    service.run(&["network", "create", "front"]);
    service.run(&["volume", "create", "data"]);
    let docker = |args: &[&str]| service.docker_output(args).unwrap();

    assert_eq!(
        docker(&[
            "images",
            "--no-trunc",
            "--format",
            "{{.Repository}}:{{.Tag}} {{.ID}}"
        ]),
        format!("sample:local {image}")
    );
    assert_eq!(
        docker(&[
            "image",
            "inspect",
            "sample:local",
            "--format",
            "{{.Id}} {{.Os}}"
        ]),
        format!("{image} linux")
    );
    assert!(docker(&["history", "sample:local"]).contains("CREATED"));
    assert_eq!(docker(&["ps", "--format", "{{.Names}}"]), "");
    assert_eq!(
        docker(&["ps", "-a", "--format", "{{.Names}} {{.Image}} {{.Status}}"]),
        "web sample:local Created"
    );
    assert_eq!(
        docker(&[
            "inspect",
            "web",
            "--format",
            "{{.Id}} {{.State.Status}} {{.Name}}"
        ]),
        format!("{id} created /web")
    );
    let networks = docker(&["network", "ls", "--format", "{{.Name}}"]);
    assert_eq!(
        networks.lines().collect::<Vec<_>>(),
        ["front", "host", "none"]
    );
    assert_eq!(
        docker(&[
            "network",
            "inspect",
            "front",
            "--format",
            "{{.Name}} {{.Driver}}"
        ]),
        "front bridge"
    );
    assert_eq!(docker(&["volume", "ls", "--format", "{{.Name}}"]), "data");
    assert_eq!(
        docker(&["volume", "inspect", "data", "--format", "{{.Mountpoint}}"]),
        service.home.join("volumes/data/_data").to_str().unwrap()
    );
    let df = docker(&["system", "df", "--format", "{{.Type}} {{.TotalCount}}"]);
    assert!(df.contains("Images 1"), "{df}");
    assert!(df.contains("Containers 1"), "{df}");
    assert!(df.contains("Local Volumes 1"), "{df}");

    let missing = service
        .docker()
        .unwrap()
        .args(["inspect", "nope"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    let error = text(&missing.stderr).to_lowercase();
    assert!(error.contains("no such object: nope"), "{error}");
}

// `bocker inspect` in Docker's layout: the same documents as the Engine API,
// and as the Docker CLI prints them.

#[test]
fn bocker_inspect_prints_what_docker_inspect_prints() {
    let service = Service::start();
    let archive = service.temp.path().join("rootfs.tar");
    rootfs(&archive);
    service.run(&[
        "import",
        "--change",
        "EXPOSE 80 53/udp",
        "--change",
        "VOLUME /data",
        "--change",
        "HEALTHCHECK --interval=5s CMD /probe",
        archive.to_str().unwrap(),
        "same:1",
    ]);
    service.run(&["network", "create", "front"]);
    service.run(&["volume", "create", "stored"]);
    service.run(&[
        "create",
        "--name",
        "web",
        "--network",
        "front",
        "--network-alias",
        "www",
        "-p",
        "8080:80",
        "same:1",
        "/hello.txt",
    ]);
    // A container found before an image of the same name.
    service.run(&["create", "--name", "same", "same:1", "/hello.txt"]);
    service.run(&["create", "--name", "exits", "same:1", "/hello.txt"]);
    service.run(&["start", "exits"]);
    service.run(&["wait", "exits"]);

    let document = |path: &str| serde_json::json!([service.get(path)]);
    let bocker = |args: &[&str]| -> Value { serde_json::from_str(&service.run(args)).unwrap() };
    let web = document("/containers/web/json");
    assert_eq!(bocker(&["inspect", "web"]), web);
    assert_eq!(bocker(&["container", "inspect", "web"]), web);
    let sized = document("/containers/web/json?size=1");
    assert!(sized[0]["SizeRootFs"].as_u64().unwrap() > 0, "{sized}");
    assert_eq!(sized[0]["SizeRw"], 0);
    assert!(web[0].get("SizeRw").is_none(), "{web}");
    assert_eq!(bocker(&["container", "inspect", "--size", "web"]), sized);
    let image = document("/images/same:1/json");
    assert_eq!(bocker(&["inspect", "same:1"]), image);
    assert_eq!(bocker(&["image", "inspect", "same:1"]), image);
    assert_eq!(bocker(&["inspect", "front"]), document("/networks/front"));
    assert_eq!(bocker(&["inspect", "stored"]), document("/volumes/stored"));

    if service.docker().is_none() {
        eprintln!("skipped: no docker CLI");
        return;
    }
    for args in [
        &[
            "inspect", "web", "same:1", "front", "stored", "exits", "nope",
        ][..],
        &["inspect", "same"],
        &["inspect", "-s", "web"],
        &["inspect", "-f", "json", "web", "front"],
        &["inspect", "-f", "{{.Id}}", "web", "nope"],
        &[
            "inspect",
            "-f",
            "{{.State.Status}} {{.State.ExitCode}}",
            "exits",
        ],
        &["inspect", "-f", "{{json .Config.Cmd}}", "web"],
        &["inspect", "--type", "image", "same:1"],
        &["inspect", "--type", "image", "-s", "same:1"],
        &["inspect", "--type", "image", "web"],
        &["inspect", "--type", "container", "same:1"],
        &["inspect", "--type", "network", "nope"],
        &["inspect", "--type", "volume", "nope"],
        &["container", "inspect", "-s", "web", "nope"],
        &["image", "inspect", "same:1", "nope"],
        &["image", "inspect", "-f", "{{.Os}} {{.Id}}", "same:1"],
    ] {
        let docker = service.docker().unwrap().args(args).output().unwrap();
        let bocker = service.bocker().args(args).output().unwrap();
        assert_eq!(text(&bocker.stdout), text(&docker.stdout), "{args:?}");
        assert_eq!(bocker.status.code(), docker.status.code(), "{args:?}");
        // Docker 28 writes `Error: No such object`, and 29 `error: no such object`.
        let message = |stderr: &[u8]| {
            text(stderr)
                .to_lowercase()
                .replace("error response from daemon: ", "")
                .replace("error: ", "")
                .replace("bocker: ", "")
        };
        assert_eq!(message(&bocker.stderr), message(&docker.stderr), "{args:?}");
    }
    let bogus = service
        .bocker()
        .args(["inspect", "--type", "bogus", "web"])
        .output()
        .unwrap();
    assert_eq!(bogus.status.code(), Some(1));
    assert!(text(&bogus.stderr).contains(r#"unknown type: "bogus": must be one of"#));
}

#[test]
fn container_documents_show_the_options_given_at_creation() {
    use serde_json::json;
    let service = Service::start();
    service.sample_image();
    let source = service.temp.path().join("src");
    fs::create_dir(&source).unwrap();
    let bind = format!("{}:/src:ro", source.display());
    service.run(&[
        "create",
        "--name",
        "full",
        "--user",
        "0:0",
        "--group-add",
        "0",
        "--cap-add",
        "net_raw",
        "--cap-drop",
        "CAP_CHOWN",
        "--security-opt",
        "seccomp=unconfined",
        "--ulimit",
        "nofile=100:200",
        "--shm-size",
        "1m",
        "--cpus",
        "0.5",
        "--dns",
        "192.0.2.53",
        "--dns-search",
        "corp.example",
        "--dns-option",
        "timeout:2",
        "--add-host",
        "db:10.0.0.9",
        "-v",
        &bind,
        "-v",
        "named:/named",
        "-v",
        "/anonymous",
        "--tmpfs",
        "/scratch:size=1m",
        "-p",
        "9000-9001:80",
        "-p",
        "53/udp",
        "-P",
        "--health-cmd",
        "probe",
        "sample:local",
        "/hello.txt",
    ]);
    let full = service.get("/containers/full/json");
    let host = &full["HostConfig"];
    for (field, expected) in [
        ("GroupAdd", json!(["0"])),
        ("CapAdd", json!(["CAP_NET_RAW"])),
        ("CapDrop", json!(["CAP_CHOWN"])),
        ("Privileged", json!(false)),
        ("SecurityOpt", json!(["seccomp=unconfined"])),
        (
            "Ulimits",
            json!([{"Name": "nofile", "Hard": 200, "Soft": 100}]),
        ),
        ("ShmSize", json!(1048576)),
        ("NanoCpus", json!(500_000_000)),
        // As in Docker, `--cpus` isn't shown as a quota.
        ("CpuQuota", json!(0)),
        ("CpuPeriod", json!(0)),
        ("Dns", json!(["192.0.2.53"])),
        ("DnsSearch", json!(["corp.example"])),
        ("DnsOptions", json!(["timeout:2"])),
        ("ExtraHosts", json!(["db:10.0.0.9"])),
        ("Binds", json!([bind, "named:/named"])),
        ("Tmpfs", json!({"/scratch": "size=1m"})),
        ("PublishAllPorts", json!(true)),
        (
            "PortBindings",
            json!({
                "80/tcp": [{"HostIp": "127.0.0.1", "HostPort": "9000-9001"}],
                "53/udp": [{"HostIp": "127.0.0.1", "HostPort": ""}],
            }),
        ),
    ] {
        assert_eq!(host[field], expected, "{field}");
    }
    assert_eq!(full["Config"]["User"], "0:0");
    assert_eq!(
        full["Config"]["Healthcheck"]["Test"],
        json!(["CMD-SHELL", "probe"])
    );
    assert_eq!(full["Config"]["Volumes"], json!({"/anonymous": {}}));

    service.run(&["create", "--name", "plain", "sample:local", "/hello.txt"]);
    let plain = service.get("/containers/plain/json");
    // As the caller gave it: nothing.
    assert_eq!(plain["Config"]["User"], "");
    assert_eq!(plain["HostConfig"]["ShmSize"], 67108864);
    assert_eq!(plain["HostConfig"]["NanoCpus"], 0);
    assert!(plain["HostConfig"]["CapAdd"].is_null(), "{plain}");
    assert!(plain["Config"].get("Healthcheck").is_none(), "{plain}");

    // `update` moves between the two ways to limit CPU time.
    service.run(&["update", "--cpus", "0.25", "plain"]);
    let host = service.get("/containers/plain/json")["HostConfig"].clone();
    assert_eq!(host["NanoCpus"], 250_000_000);
    assert_eq!(host["CpuQuota"], 0);
    service.run(&["update", "--cpu-quota", "20000", "plain"]);
    let host = service.get("/containers/plain/json")["HostConfig"].clone();
    assert_eq!(host["NanoCpus"], 0);
    assert_eq!(host["CpuQuota"], 20000);

    if let Some(mut docker) = service.docker() {
        // `docker port` reads the whole document into Docker's typed fields.
        let port = docker.args(["port", "full"]).output().unwrap();
        assert!(port.status.success(), "{}", text(&port.stderr));
    }
}

#[test]
fn health_log_entries_use_dockers_names() {
    let service = Service::start();
    service.sample_image();
    service.run(&[
        "run",
        "-d",
        "--name",
        "healthy",
        "--health-cmd",
        "true",
        "--health-interval",
        "100ms",
        "sample:local",
        "/hello.txt",
    ]);
    let health = || service.get("/containers/healthy/json")["State"]["Health"].clone();
    eventually("a healthy status", || health()["Status"] == "healthy");
    let entry = health()["Log"][0].clone();
    assert_eq!(entry["ExitCode"], 0, "{entry}");
    assert!(entry["Start"].is_string() && entry["End"].is_string());
    assert!(entry["Output"].is_string(), "{entry}");
    service.run(&["kill", "healthy"]);
}

// Removing the E2 deviations ("Removing the E2 deviations" in
// docs/design/engine-api.md).

#[test]
fn system_df_counts_only_a_containers_own_changes() {
    let service = Service::start();
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    let df = service.get("/system/df");
    let fresh = df["Containers"][0]["SizeRw"].as_u64().unwrap();
    let image_size = df["Images"][0]["Size"].as_u64().unwrap();
    assert_eq!(fresh, 0, "{df}");
    assert_eq!(df["Containers"][0]["SizeRootFs"], image_size);

    let file = service.temp.path().join("data.bin");
    fs::write(&file, vec![7u8; 1000]).unwrap();
    service.run(&["cp", file.to_str().unwrap(), "web:/data.bin"]);
    let df = service.get("/system/df");
    assert_eq!(df["Containers"][0]["SizeRw"], 1000, "{df}");
    assert_eq!(df["Containers"][0]["SizeRootFs"], image_size + 1000);
}

#[test]
fn container_documents_split_entrypoint_and_cmd() {
    let service = Service::start();
    let archive = service.temp.path().join("rootfs.tar");
    rootfs(&archive);
    service.run(&[
        "import",
        "--change",
        r#"ENTRYPOINT ["/bin/echo", "-n"]"#,
        "--change",
        r#"CMD ["hi"]"#,
        archive.to_str().unwrap(),
        "echo:local",
    ]);
    service.sample_image();
    service.run(&["create", "--name", "defaults", "echo:local"]);
    service.run(&["create", "--name", "args", "echo:local", "bye", "now"]);
    service.run(&[
        "create",
        "--name",
        "override",
        "--entrypoint",
        "/x",
        "echo:local",
    ]);
    service.run(&[
        "create",
        "--name",
        "plain",
        "sample:local",
        "/hello.txt",
        "a",
    ]);

    let config = |name: &str| {
        let inspect = service.get(&format!("/containers/{name}/json"));
        (
            inspect["Config"]["Entrypoint"].clone(),
            inspect["Config"]["Cmd"].clone(),
            inspect["Path"].clone(),
            inspect["Args"].clone(),
        )
    };
    use serde_json::json;
    assert_eq!(
        config("defaults"),
        (
            json!(["/bin/echo", "-n"]),
            json!(["hi"]),
            json!("/bin/echo"),
            json!(["-n", "hi"])
        )
    );
    assert_eq!(
        config("args"),
        (
            json!(["/bin/echo", "-n"]),
            json!(["bye", "now"]),
            json!("/bin/echo"),
            json!(["-n", "bye", "now"])
        )
    );
    // --entrypoint drops the image's CMD, as in Docker.
    assert_eq!(
        config("override"),
        (json!(["/x"]), Value::Null, json!("/x"), json!([]))
    );
    assert_eq!(
        config("plain"),
        (
            Value::Null,
            json!(["/hello.txt", "a"]),
            json!("/hello.txt"),
            json!(["a"])
        )
    );

    // Without its image, the whole command stays in Cmd.
    service.run(&["rmi", "-f", "echo:local"]);
    assert_eq!(
        config("args"),
        (
            Value::Null,
            json!(["/bin/echo", "-n", "bye", "now"]),
            json!("/bin/echo"),
            json!(["-n", "bye", "now"])
        )
    );
}

fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

impl Service {
    /// Names (without the slash) of all containers matching the filters.
    fn containers_matching(&self, filters: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .get(&format!(
                "/containers/json?all=1&filters={}",
                query(filters)
            ))
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["Names"][0].as_str().unwrap()[1..].to_owned())
            .collect();
        names.sort();
        names
    }
}

#[test]
fn container_lists_take_dockers_filters() {
    let service = Service::start();
    service.sample_image();
    let archive = service.temp.path().join("rootfs.tar");
    let echo = service.run(&[
        "import",
        "--change",
        "EXPOSE 8080",
        "--change",
        r#"CMD ["/hello.txt"]"#,
        archive.to_str().unwrap(),
        "echo:local",
    ]);
    let network = service.run(&["network", "create", "front"]);
    service.run(&["volume", "create", "data"]);
    service.run(&[
        "create",
        "--name",
        "first",
        "-v",
        "data:/data",
        "--network",
        "front",
        "--expose",
        "9090",
        "sample:local",
        "/hello.txt",
    ]);
    thread::sleep(Duration::from_millis(20));
    service.run(&["create", "--name", "exits", "echo:local"]);
    service.run(&["start", "exits"]);
    assert_eq!(service.run(&["wait", "exits"]), "37");
    thread::sleep(Duration::from_millis(20));
    service.run(&[
        "run",
        "-d",
        "--name",
        "healthy",
        "--health-cmd",
        "true",
        "--health-interval",
        "100ms",
        "echo:local",
    ]);
    fs::write(
        service.home.join("containers/healthy/ports.json"),
        r#"[{"address":"127.0.0.1:18080","target":80,"protocol":"tcp"}]"#,
    )
    .unwrap();
    eventually("a healthy container", || {
        service.get("/containers/healthy/json")["State"]["Health"]["Status"] == "healthy"
    });

    let all = ["exits", "first", "healthy"];
    for (filters, expected) in [
        (r#"{"ancestor":["sample:local"]}"#, &["first"][..]),
        (r#"{"ancestor":["echo:local"]}"#, &["exits", "healthy"]),
        (
            &format!(r#"{{"ancestor":["{}"]}}"#, &echo[7..19]),
            &["exits", "healthy"],
        ),
        (r#"{"ancestor":["nope"]}"#, &[]),
        (r#"{"before":["healthy"]}"#, &["exits", "first"]),
        (r#"{"since":["first"]}"#, &["exits", "healthy"]),
        (r#"{"exited":["37"]}"#, &["exits"]),
        (r#"{"exited":["0"]}"#, &[]),
        (r#"{"health":["healthy"]}"#, &["healthy"]),
        (r#"{"health":["none"]}"#, &["exits", "first"]),
        (r#"{"network":["front"]}"#, &["first"]),
        (&format!(r#"{{"network":["{network}"]}}"#), &["first"]),
        (r#"{"volume":["data"]}"#, &["first"]),
        (r#"{"volume":["/data"]}"#, &["first"]),
        (r#"{"publish":["80"]}"#, &["healthy"]),
        (r#"{"publish":["79-81/tcp"]}"#, &["healthy"]),
        (r#"{"publish":["80/udp"]}"#, &[]),
        (r#"{"expose":["9090"]}"#, &["first"]),
        (r#"{"expose":["8080/tcp"]}"#, &["exits", "healthy"]),
        (r#"{"name":["^fi"]}"#, &["first"]),
        (r#"{"name":["s$"]}"#, &["exits"]),
        (r#"{"name":["^/first$"]}"#, &["first"]),
        (r#"{"is-task":["false"]}"#, &all),
        (r#"{"isolation":["default"]}"#, &all),
    ] {
        assert_eq!(service.containers_matching(filters), expected, "{filters}");
    }
    let bad = service.request(
        "GET",
        &format!("/containers/json?filters={}", query(r#"{"name":["("]}"#)),
    );
    assert_eq!(bad.status, 400, "{}", text(&bad.body));
    service.missing(
        &format!(
            "/containers/json?filters={}",
            query(r#"{"before":["nope"]}"#)
        ),
        "No such container: nope",
    );

    let exposed = |name: &str| {
        let ports =
            service.get(&format!("/containers/{name}/json"))["Config"]["ExposedPorts"].clone();
        let mut keys: Vec<String> = ports
            .as_object()
            .map_or(Vec::new(), |m| m.keys().cloned().collect());
        keys.sort();
        keys
    };
    assert_eq!(exposed("first"), ["9090/tcp"]);
    assert_eq!(exposed("exits"), ["8080/tcp"]);
    service.run(&["kill", "healthy"]);
}

#[test]
fn container_lists_take_a_limit() {
    let service = Service::start();
    service.sample_image();
    for name in ["first", "second", "third"] {
        service.run(&["create", "--name", name, "sample:local", "/hello.txt"]);
        thread::sleep(Duration::from_millis(20));
    }
    let names = |parameters: &str| -> Vec<String> {
        service
            .get(&format!("/containers/json?{parameters}"))
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["Names"][0].as_str().unwrap()[1..].to_owned())
            .collect()
    };
    // A limit includes containers in any state, newest first.
    assert_eq!(names("limit=2"), ["third", "second"]);
    assert_eq!(names("limit=9"), ["third", "second", "first"]);
    let filters = query(r#"{"name":["^first$"]}"#);
    assert_eq!(names(&format!("limit=1&filters={filters}")), ["first"]);
    // Clients send 0 or a negative number for no limit.
    for none in ["limit=0", "limit=-1", "limit="] {
        assert_eq!(names(none), [""; 0], "{none}");
        assert_eq!(names(&format!("all=1&{none}")).len(), 3, "{none}");
    }
    let bad = service.request("GET", "/containers/json?limit=two");
    assert_eq!(bad.status, 400);

    if let Some(mut docker) = service.docker() {
        let output = docker
            .args(["ps", "-l", "--format", "{{.Names}}"])
            .output()
            .unwrap();
        assert_eq!(text(&output.stdout), "third\n", "{}", text(&output.stderr));
    }
}

#[test]
fn image_and_network_lists_take_dockers_filters() {
    let service = Service::start();
    let image = service.sample_image();
    let images = |filters: &str| {
        names(
            &service.get(&format!("/images/json?filters={}", query(filters))),
            "Id",
        )
    };
    assert_eq!(
        images(r#"{"until":["2999-01-01T00:00:00Z"]}"#),
        std::slice::from_ref(&image)
    );
    assert!(images(r#"{"until":["1970-01-02"]}"#).is_empty());
    assert!(images(r#"{"until":["10m"]}"#).is_empty());
    assert!(images(r#"{"until":["86400"]}"#).is_empty());
    assert_eq!(
        service.run(&["images", "--filter", "until=2999-01-01", "-q"]),
        &image[7..19]
    );
    let bad = service.request(
        "GET",
        &format!("/images/json?filters={}", query(r#"{"until":["soon"]}"#)),
    );
    assert_eq!(bad.status, 400, "{}", text(&bad.body));

    service.run(&["network", "create", "front"]);
    service.run(&["network", "create", "back"]);
    let networks = |filters: &str| {
        names(
            &service.get(&format!("/networks?filters={}", query(filters))),
            "Name",
        )
    };
    assert_eq!(networks(r#"{"dangling":["true"]}"#), ["back", "front"]);
    service.run(&[
        "create",
        "--name",
        "web",
        "--network",
        "front",
        "sample:local",
        "/hello.txt",
    ]);
    assert_eq!(networks(r#"{"dangling":["true"]}"#), ["back"]);
    // In use, or predefined.
    assert_eq!(
        networks(r#"{"dangling":["false"]}"#),
        ["front", "host", "none"]
    );
}

/// `bocker registry serve` on a free loopback port, with user `builder`.
struct Registry {
    child: Child,
    authority: String,
}

impl Registry {
    fn start(service: &Service) -> Self {
        use std::io::BufRead;
        let home = service.temp.path().join("registry");
        let mut add = service
            .bocker()
            .env("BOCKER_HOME", &home)
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .args(["registry", "user", "add", "builder", "--password-stdin"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        add.stdin
            .take()
            .unwrap()
            .write_all(b"secret-password\n")
            .unwrap();
        assert!(add.wait().unwrap().success());
        let mut child = service
            .bocker()
            .env("BOCKER_HOME", &home)
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .env("BOCKER_REGISTRY_PORT", "0")
            .args(["registry", "serve"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let url = line.split_whitespace().last().expect("registry URL");
        let authority = url
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        Self { child, authority }
    }

    fn login(&self, service: &Service) {
        let mut login = service
            .bocker()
            .args([
                "login",
                "--insecure-registry",
                "-u",
                "builder",
                "--password-stdin",
            ])
            .arg(&self.authority)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        login
            .stdin
            .take()
            .unwrap()
            .write_all(b"secret-password\n")
            .unwrap();
        assert!(login.wait().unwrap().success());
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn images_keep_the_digests_registries_gave_them() {
    let source = Service::start();
    let registry = Registry::start(&source);
    registry.login(&source);
    let image = source.sample_image();
    let repository = format!("{}/sample", registry.authority);
    let reference = format!("{repository}:1");
    source.run(&["tag", "sample:local", &reference]);
    assert_eq!(
        source.get("/images/sample:local/json")["RepoDigests"],
        serde_json::json!([])
    );
    let pushed = source.run(&["push", "--insecure-registry", &reference]);
    let digest = pushed
        .rsplit_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{pushed}"))
        .to_owned();
    assert!(digest.starts_with("sha256:"), "{pushed}");
    let expected = serde_json::json!([format!("{repository}@{digest}")]);
    // Pushing records the digest, for every reference to the image.
    assert_eq!(
        source.get(&format!("/images/{reference}/json"))["RepoDigests"],
        expected
    );
    assert_eq!(source.get("/images/json")[0]["RepoDigests"], expected);

    // A list names one platform's image; the image keeps the list's digest.
    let list = format!("{repository}:multi");
    let manifest = |args: &[&str]| source.run(&[&["manifest"][..], args].concat());
    manifest(&["create", "--insecure", &list, &reference]);
    let list_digest = manifest(&["push", "--insecure", "--purge", &list]);
    assert!(list_digest.starts_with("sha256:"), "{list_digest}");

    let consumer = Service::start();
    registry.login(&consumer);
    consumer.run(&["pull", "--insecure-registry", &reference]);
    assert_eq!(
        consumer.get(&format!("/images/{reference}/json"))["Id"],
        image.as_str()
    );
    assert_eq!(
        consumer.get(&format!("/images/{reference}/json"))["RepoDigests"],
        expected
    );
    consumer.run(&["pull", "--insecure-registry", &list]);
    let mut digests: Vec<String> = consumer.get(&format!("/images/{list}/json"))["RepoDigests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap().to_owned())
        .collect();
    digests.sort();
    let mut wanted = vec![
        format!("{repository}@{digest}"),
        format!("{repository}@{list_digest}"),
    ];
    wanted.sort();
    assert_eq!(digests, wanted);
    let digest_reference = format!("{repository}@{digest}");
    assert_eq!(
        consumer.get(&format!("/images/{digest_reference}/json"))["Id"],
        image.as_str()
    );

    // Removing every tag forgets the digests with the image.
    consumer.run(&["rmi", &reference, &list]);
    consumer.missing(
        &format!("/images/{reference}/json"),
        &format!("No such image: {reference}"),
    );

    if let Some(digests) =
        source.docker_output(&["images", "--digests", "--format", "{{.Tag}} {{.Digest}}"])
    {
        assert!(digests.contains(&format!("1 {digest}")), "{digests}");
    }
}

impl Service {
    /// Expects `status` and returns the reply's JSON, or null for no body.
    fn expect(&self, method: &str, path: &str, body: Option<Value>, status: u16) -> Value {
        let response = self.send(method, path, body.as_ref());
        assert_eq!(
            response.status,
            status,
            "{method} {path}: {}",
            text(&response.body)
        );
        if response.body.is_empty() {
            Value::Null
        } else {
            response.json()
        }
    }

    fn conflict(&self, method: &str, path: &str, body: Option<Value>, message: &str) {
        let reply = self.expect(method, path, body, 409);
        let found = reply["message"].as_str().unwrap();
        assert!(found.contains(message), "{method} {path}: {found}");
    }

    fn container_status(&self, name: &str) -> String {
        self.get(&format!("/containers/{name}/json"))["State"]["Status"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

#[test]
fn creates_and_controls_containers() {
    let service = Service::start();
    let image = service.sample_image();
    let body = serde_json::json!({
        "Image": "sample:local",
        "Cmd": ["/hello.txt", "now"],
        "Env": ["GREETING=hi"],
        "Labels": {"app": "demo"},
        "WorkingDir": "/",
        "StopTimeout": 1,
        "HostConfig": {
            "RestartPolicy": {"Name": "on-failure", "MaximumRetryCount": 2},
            "Memory": 67108864,
            "NetworkMode": "default",
            "Init": true,
        },
    });
    let created = service.expect(
        "POST",
        "/containers/create?name=web",
        Some(body.clone()),
        201,
    );
    let id = created["Id"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 64, "{created}");
    assert_eq!(created["Warnings"], serde_json::json!([]));
    assert_eq!(service.run(&["ps", "-aq", "--no-trunc"]), id);
    let inspect = service.get("/containers/web/json");
    assert_eq!(inspect["Image"], image.as_str());
    assert_eq!(inspect["Config"]["Labels"]["app"], "demo");
    assert_eq!(
        inspect["Config"]["Cmd"],
        serde_json::json!(["/hello.txt", "now"])
    );
    assert!(
        inspect["Config"]["Env"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("GREETING=hi")),
        "{inspect}"
    );
    assert_eq!(inspect["Config"]["StopTimeout"], 1);
    assert_eq!(inspect["HostConfig"]["RestartPolicy"]["Name"], "on-failure");
    assert_eq!(
        inspect["HostConfig"]["RestartPolicy"]["MaximumRetryCount"],
        2
    );
    assert_eq!(inspect["HostConfig"]["Memory"], 67108864);
    assert_eq!(inspect["HostConfig"]["NetworkMode"], "none");
    // The init is not part of the command that Docker clients see.
    assert_eq!(inspect["HostConfig"]["Init"], true);
    assert_eq!(inspect["Path"], "/hello.txt");
    assert_eq!(inspect["Args"], serde_json::json!(["now"]));

    service.conflict(
        "POST",
        "/containers/create?name=web",
        Some(body),
        &format!(r#"The container name "/web" is already in use by container "{id}""#),
    );
    let missing = service.expect(
        "POST",
        "/containers/create",
        Some(serde_json::json!({"Image": "nope"})),
        404,
    );
    assert_eq!(missing["message"], "No such image: nope:latest");
    let bad = service.expect(
        "POST",
        "/containers/create",
        Some(serde_json::json!({"Image": "sample:local", "HostConfig": {"RestartPolicy": {"Name": "sometimes"}}})),
        400,
    );
    assert!(
        bad["message"].as_str().unwrap().contains("sometimes"),
        "{bad}"
    );
    // A name is optional, as in Docker.
    let unnamed = service.expect(
        "POST",
        "/containers/create",
        Some(serde_json::json!({"Image": "sample:local", "Cmd": ["/hello.txt"]})),
        201,
    );

    service.expect("POST", "/containers/web/start", None, 204);
    assert_eq!(service.container_status("web"), "running");
    service.expect("POST", "/containers/web/start", None, 304);
    service.expect("POST", "/containers/web/pause", None, 204);
    assert_eq!(service.container_status("web"), "paused");
    service.conflict("POST", "/containers/web/pause", None, "is already paused");
    service.expect("POST", "/containers/web/unpause", None, 204);
    assert_eq!(service.container_status("web"), "running");
    service.conflict("POST", "/containers/web/unpause", None, "is not paused");
    service.expect("POST", "/containers/web/stop?t=1", None, 204);
    assert_eq!(service.container_status("web"), "exited");
    service.expect("POST", "/containers/web/stop", None, 304);
    service.conflict("POST", "/containers/web/kill", None, "is not running");
    service.conflict("POST", "/containers/web/pause", None, "is not running");
    service.expect("POST", "/containers/web/restart?t=1", None, 204);
    assert_eq!(service.container_status("web"), "running");
    service.expect("POST", "/containers/web/kill?signal=SIGKILL", None, 204);
    assert_eq!(service.container_status("web"), "exited");
    assert_eq!(
        service.expect("POST", "/containers/web/start", None, 204),
        Value::Null
    );
    service.expect("POST", "/containers/web/kill?signal=NOPE", None, 400);

    service.expect(
        "POST",
        "/containers/web/update",
        Some(serde_json::json!({"Memory": 33554432, "RestartPolicy": {"Name": "always"}})),
        200,
    );
    let updated = service.get("/containers/web/json");
    assert_eq!(updated["HostConfig"]["Memory"], 33554432);
    assert_eq!(updated["HostConfig"]["RestartPolicy"]["Name"], "always");

    let other = unnamed["Id"].as_str().unwrap();
    service.conflict(
        "POST",
        &format!("/containers/{other}/rename?name=web"),
        None,
        r#"name "/web" is already in use"#,
    );
    service.expect("POST", "/containers/web/rename?name=front", None, 204);
    assert_eq!(
        service.get(&format!("/containers/{id}/json"))["Name"],
        "/front"
    );

    service.conflict(
        "DELETE",
        "/containers/front",
        None,
        "cannot remove container \"/front\": container is running",
    );
    service.expect("DELETE", "/containers/front?force=1", None, 204);
    service.missing("/containers/front/json", "No such container: front");
    let gone = service.expect("DELETE", "/containers/front", None, 404);
    assert_eq!(gone["message"], "No such container: front");
    for path in [
        "start",
        "stop",
        "restart",
        "kill",
        "pause",
        "unpause",
        "wait",
        "rename?name=x",
    ] {
        let reply = service.expect("POST", &format!("/containers/front/{path}"), None, 404);
        assert_eq!(reply["message"], "No such container: front", "{path}");
    }

    let pruned = service.expect("POST", "/containers/prune", None, 200);
    assert_eq!(pruned["ContainersDeleted"], serde_json::json!([other]));
    assert!(pruned["SpaceReclaimed"].is_u64(), "{pruned}");
    assert_eq!(service.get("/containers/json?all=1"), serde_json::json!([]));
}

#[test]
fn waits_for_containers_to_exit() {
    let service = Service::start();
    service.sample_image();
    service.expect(
        "POST",
        "/containers/create?name=exits",
        Some(serde_json::json!({"Image": "sample:local", "Cmd": ["/hello.txt"]})),
        201,
    );
    service.expect("POST", "/containers/exits/start", None, 204);
    let waited = service.expect("POST", "/containers/exits/wait", None, 200);
    assert_eq!(waited["StatusCode"], 37, "{waited}");
    let pruned = service.expect(
        "POST",
        &format!(
            "/containers/prune?filters={}",
            query(r#"{"label":["app=none"]}"#)
        ),
        None,
        200,
    );
    assert_eq!(pruned["ContainersDeleted"], serde_json::json!([]));
    let bad = service.expect(
        "POST",
        &format!("/containers/prune?filters={}", query(r#"{"name":["x"]}"#)),
        None,
        400,
    );
    assert_eq!(bad["message"], "invalid filter 'name'");
}

#[test]
fn the_docker_cli_runs_and_removes_containers() {
    let service = Service::start();
    service.sample_image();
    let Some(id) = service.docker_output(&[
        "run",
        "-d",
        "--name",
        "web",
        "--label",
        "app=demo",
        "--restart",
        "on-failure:3",
        "--memory",
        "64m",
        "-e",
        "GREETING=hi",
        "sample:local",
        "/hello.txt",
    ]) else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    assert_eq!(id.len(), 64, "{id}");
    assert_eq!(service.container_status("web"), "running");
    let inspect = service.get("/containers/web/json");
    assert_eq!(
        inspect["HostConfig"]["RestartPolicy"]["MaximumRetryCount"],
        3
    );
    assert_eq!(inspect["HostConfig"]["Memory"], 67108864);
    service.docker_output(&["pause", "web"]);
    assert_eq!(service.container_status("web"), "paused");
    service.docker_output(&["unpause", "web"]);
    service.docker_output(&["stop", "-t", "1", "web"]);
    assert_eq!(service.container_status("web"), "exited");
    service.docker_output(&["start", "web"]);
    service.docker_output(&["restart", "-t", "1", "web"]);
    service.docker_output(&["kill", "web"]);
    service.docker_output(&["update", "--restart", "always", "web"]);
    assert_eq!(
        service.get("/containers/web/json")["HostConfig"]["RestartPolicy"]["Name"],
        "always"
    );
    service.docker_output(&["rename", "web", "front"]);
    service.docker_output(&["create", "--name", "spare", "sample:local", "/hello.txt"]);
    let failed = service
        .docker()
        .unwrap()
        .args(["create", "--name", "spare", "sample:local"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(
        text(&failed.stderr).contains("already in use"),
        "{}",
        text(&failed.stderr)
    );
    service.docker_output(&["rm", "-f", "front"]);
    assert_eq!(
        service
            .docker_output(&["container", "prune", "-f"])
            .map(|o| o.contains("Deleted Containers")),
        Some(true)
    );
    assert_eq!(service.run(&["ps", "-aq"]), "");
    service.docker_output(&["run", "-d", "--name", "exits", "sample:local", "/hello.txt"]);
    assert_eq!(
        service.docker_output(&["wait", "exits"]).as_deref(),
        Some("37")
    );
}

#[test]
fn tags_removes_and_prunes_images() {
    let service = Service::start();
    let image = service.sample_image();
    let short = &image[7..19];

    service.expect(
        "POST",
        "/images/sample:local/tag?repo=copy&tag=v1",
        None,
        201,
    );
    service.expect(
        "POST",
        "/images/sample:local/tag?repo=localhost:5000/team/copy",
        None,
        201,
    );
    let tags = service.get("/images/sample:local/json")["RepoTags"].clone();
    assert_eq!(
        tags,
        serde_json::json!(["copy:v1", "localhost:5000/team/copy:latest", "sample:local"]),
    );
    let missing = service.expect("POST", "/images/nope/tag?repo=copy", None, 404);
    assert_eq!(missing["message"], "No such image: nope:latest");
    service.expect("POST", "/images/sample:local/tag", None, 400);
    service.expect(
        "POST",
        "/images/sample:local/tag?repo=Bad%20Name",
        None,
        400,
    );

    let removed = service.expect("DELETE", "/images/localhost:5000/team/copy", None, 200);
    assert_eq!(
        removed,
        serde_json::json!([{"Untagged": "localhost:5000/team/copy:latest"}])
    );
    let gone = service.expect("DELETE", "/images/nope", None, 404);
    assert_eq!(gone["message"], "No such image: nope:latest");
    // An ID that names more than one repository needs force.
    service.conflict(
        "DELETE",
        &format!("/images/{short}"),
        None,
        "image is referenced in multiple repositories",
    );

    service.run(&["create", "--name", "user", "sample:local", "/hello.txt"]);
    let container = service.run(&["ps", "-aq"]);
    assert_eq!(
        service.expect("DELETE", "/images/sample:local", None, 200),
        serde_json::json!([{"Untagged": "sample:local"}])
    );
    service.conflict(
        "DELETE",
        "/images/copy:v1",
        None,
        &format!(
            "unable to remove repository reference \"copy:v1\" (must force) - container {} is using its referenced image {short}",
            &container[..12]
        ),
    );
    assert_eq!(
        service.expect("DELETE", "/images/copy:v1?force=1", None, 200),
        serde_json::json!([{"Untagged": "copy:v1"}, {"Deleted": image}])
    );
    assert_eq!(service.get("/images/json"), serde_json::json!([]));
    service.run(&["rm", "user"]);

    // A dangling image, then a tagged one.
    let old = service.sample_image();
    let archive = service.temp.path().join("rootfs.tar");
    let new = service.run(&[
        "import",
        "--change",
        r#"CMD ["/hello.txt"]"#,
        archive.to_str().unwrap(),
        "sample:local",
    ]);
    assert_ne!(old, new);
    let dangling = service.expect("POST", "/images/prune", None, 200);
    assert_eq!(
        dangling["ImagesDeleted"],
        serde_json::json!([{"Deleted": old}])
    );
    assert!(dangling["SpaceReclaimed"].is_u64(), "{dangling}");
    let labelled = service.expect(
        "POST",
        &format!(
            "/images/prune?filters={}",
            query(r#"{"dangling":["false"],"label":["none=here"]}"#)
        ),
        None,
        200,
    );
    assert_eq!(labelled["ImagesDeleted"], serde_json::json!([]));
    let all = service.expect(
        "POST",
        &format!(
            "/images/prune?filters={}",
            query(r#"{"dangling":["false"]}"#)
        ),
        None,
        200,
    );
    assert_eq!(
        all["ImagesDeleted"],
        serde_json::json!([{"Untagged": "sample:local"}, {"Deleted": new}])
    );
    let bad = service.expect(
        "POST",
        &format!("/images/prune?filters={}", query(r#"{"reference":["x"]}"#)),
        None,
        400,
    );
    assert_eq!(bad["message"], "invalid filter 'reference'");
}

#[test]
fn the_docker_cli_tags_and_removes_images() {
    let service = Service::start();
    let image = service.sample_image();
    if service
        .docker_output(&["tag", "sample:local", "copy:v1"])
        .is_none()
    {
        eprintln!("skipping: no docker CLI");
        return;
    }
    assert!(service.run(&["images"]).contains("copy"));
    assert_eq!(
        service.docker_output(&["rmi", "copy:v1"]).as_deref(),
        Some("Untagged: copy:v1")
    );
    let pruned = service.docker_output(&["image", "prune", "-af"]).unwrap();
    assert!(pruned.contains(&format!("deleted: {image}")), "{pruned}");
    assert!(pruned.contains("untagged: sample:local"), "{pruned}");
    assert_eq!(service.get("/images/json"), serde_json::json!([]));
}

#[test]
fn networks_take_address_ranges_and_gateway_priorities() {
    let service = Service::start();
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    let config = serde_json::json!({
        "Subnet": "10.89.0.0/16", "IPRange": "10.89.7.0/24", "Gateway": "10.89.0.1",
        "AuxiliaryAddresses": {"router": "10.89.7.0"},
    });
    service.expect(
        "POST",
        "/networks/create",
        Some(serde_json::json!({
            "Name": "ranged",
            "IPAM": {"Driver": "default", "Options": {"a": "b"}, "Config": [config]},
        })),
        201,
    );
    let ipam = service.get("/networks/ranged")["IPAM"].clone();
    assert_eq!(ipam["Config"], serde_json::json!([config]));
    assert_eq!(ipam["Options"], serde_json::json!({"a": "b"}));
    service.expect(
        "POST",
        "/networks/create",
        Some(serde_json::json!({
            "Name": "wrong", "IPAM": {"Config": [{"Subnet": "10.90.0.0/16", "IPRange": "bad"}]},
        })),
        400,
    );

    service.expect(
        "POST",
        "/networks/ranged/connect",
        Some(serde_json::json!({"Container": "web", "EndpointConfig": {"GwPriority": 7}})),
        200,
    );
    let endpoint =
        service.get("/containers/web/json")["NetworkSettings"]["Networks"]["ranged"].clone();
    assert_eq!(endpoint["GwPriority"], 7, "{endpoint}");
    assert_eq!(endpoint["IPAddress"], "10.89.7.1", "{endpoint}");
}

#[test]
fn creates_connects_and_removes_networks() {
    let service = Service::start();
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    let web = service.run(&["ps", "-aq", "--no-trunc"]);

    let created = service.expect(
        "POST",
        "/networks/create",
        Some(serde_json::json!({
            "Name": "back",
            "Driver": "bridge",
            "Labels": {"tier": "db"},
            "Internal": true,
            "Attachable": true,
            "IPAM": {"Driver": "default", "Config": [{"Subnet": "10.89.7.0/24", "Gateway": "10.89.7.1"}]},
        })),
        201,
    );
    let id = created["Id"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 64, "{created}");
    let inspect: Value =
        serde_json::from_str(&service.run(&["network", "inspect", "back"])).unwrap();
    assert_eq!(inspect[0]["Id"], id.as_str());
    assert_eq!(inspect[0]["Labels"]["tier"], "db");
    assert_eq!(inspect[0]["Internal"], true);
    assert_eq!(inspect[0]["IPAM"]["Config"][0]["Subnet"], "10.89.7.0/24");
    service.conflict(
        "POST",
        "/networks/create",
        Some(serde_json::json!({"Name": "back"})),
        "network with name back already exists",
    );
    service.conflict(
        "POST",
        "/networks/create",
        Some(serde_json::json!({"Name": "host"})),
        "network with name host already exists",
    );
    service.expect("POST", "/networks/create", Some(serde_json::json!({})), 400);
    service.expect(
        "POST",
        "/networks/create",
        Some(serde_json::json!({"Name": "x", "Driver": "overlay"})),
        400,
    );

    service.expect(
        "POST",
        "/networks/back/connect",
        Some(serde_json::json!({
            "Container": "web",
            "EndpointConfig": {"Aliases": ["db"], "IPAMConfig": {"IPv4Address": "10.89.7.9"}},
        })),
        200,
    );
    let members = service.get("/networks/back")["Containers"].clone();
    assert_eq!(members[&web]["IPv4Address"], "10.89.7.9/24", "{members}");
    let endpoint =
        service.get("/containers/web/json")["NetworkSettings"]["Networks"]["back"].clone();
    assert_eq!(endpoint["Aliases"], serde_json::json!(["db"]), "{endpoint}");
    let again = service.expect(
        "POST",
        "/networks/back/connect",
        Some(serde_json::json!({"Container": "web"})),
        403,
    );
    assert!(
        again["message"]
            .as_str()
            .unwrap()
            .contains("already exists"),
        "{again}"
    );
    let nobody = service.expect(
        "POST",
        "/networks/back/connect",
        Some(serde_json::json!({"Container": "nope"})),
        404,
    );
    assert_eq!(nobody["message"], "No such container: nope");
    let nowhere = service.expect(
        "POST",
        "/networks/nope/connect",
        Some(serde_json::json!({"Container": "web"})),
        404,
    );
    assert_eq!(nowhere["message"], "network nope not found");

    let busy = service.expect("DELETE", "/networks/back", None, 403);
    assert!(
        busy["message"]
            .as_str()
            .unwrap()
            .contains("has active endpoints"),
        "{busy}"
    );
    let predefined = service.expect("DELETE", "/networks/host", None, 403);
    assert_eq!(
        predefined["message"],
        "host is a pre-defined network and cannot be removed"
    );
    service.expect(
        "POST",
        "/networks/back/disconnect",
        Some(serde_json::json!({"Container": "web"})),
        200,
    );
    assert_eq!(
        service.get("/networks/back")["Containers"],
        serde_json::json!({})
    );
    service.expect(
        "POST",
        "/networks/back/disconnect",
        Some(serde_json::json!({"Container": "web"})),
        403,
    );
    service.expect(
        "POST",
        "/networks/back/disconnect",
        Some(serde_json::json!({"Container": "web", "Force": true})),
        200,
    );
    service.expect("DELETE", &format!("/networks/{}", &id[..12]), None, 204);
    service.missing("/networks/back", "network back not found");
    let gone = service.expect("DELETE", "/networks/back", None, 404);
    assert_eq!(gone["message"], "network back not found");

    for name in ["one", "two"] {
        service.run(&[
            "network",
            "create",
            "--label",
            &format!("name={name}"),
            name,
        ]);
    }
    let kept = service.expect(
        "POST",
        &format!(
            "/networks/prune?filters={}",
            query(r#"{"label!":["name=two"]}"#)
        ),
        None,
        200,
    );
    assert_eq!(kept["NetworksDeleted"], serde_json::json!(["one"]));
    let rest = service.expect("POST", "/networks/prune", None, 200);
    assert_eq!(rest["NetworksDeleted"], serde_json::json!(["two"]));
    let bad = service.expect(
        "POST",
        &format!("/networks/prune?filters={}", query(r#"{"name":["x"]}"#)),
        None,
        400,
    );
    assert_eq!(bad["message"], "invalid filter 'name'");
}

#[test]
fn creates_and_removes_volumes() {
    let service = Service::start();
    service.sample_image();
    let created = service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "data", "Driver": "local", "Labels": {"keep": "yes"}})),
        201,
    );
    assert_eq!(created["Name"], "data");
    assert_eq!(created["Labels"]["keep"], "yes");
    assert_eq!(created, service.get("/volumes/data"));
    // Creating a volume that exists returns it, as in Docker.
    let again = service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "data"})),
        201,
    );
    assert_eq!(again["Labels"]["keep"], "yes");
    let anonymous = service.expect("POST", "/volumes/create", Some(serde_json::json!({})), 201);
    let anonymous = anonymous["Name"].as_str().unwrap().to_owned();
    assert_eq!(anonymous.len(), 64, "{anonymous}");
    service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "x", "Driver": "nfs"})),
        400,
    );
    service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "x", "DriverOpts": {"type": "tmpfs"}})),
        400,
    );
    // A host folder, as Docker's local driver binds it.
    let folder = service.temp.path().join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let device = folder.display().to_string();
    let bound = service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "hostdir", "DriverOpts": {"type": "none", "o": "bind", "device": device}})),
        201,
    );
    assert_eq!(
        bound["Options"],
        serde_json::json!({"type": "none", "o": "bind", "device": device})
    );
    assert_eq!(
        service.get("/volumes/hostdir")["Options"]["device"],
        device.as_str()
    );
    let refused = service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "bad", "DriverOpts": {"type": "none", "o": "bind", "device": "rel"}})),
        400,
    );
    assert_eq!(
        refused["message"],
        "volume device must be an absolute path, not \"rel\""
    );
    let refused = service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "bad", "DriverOpts": {"size": "1g"}})),
        400,
    );
    assert_eq!(refused["message"], "invalid option key: \"size\"");
    service.expect("DELETE", "/volumes/hostdir", None, 204);
    assert!(folder.is_dir(), "removing the volume keeps the folder");

    service.run(&[
        "create",
        "--name",
        "user",
        "-v",
        "data:/data",
        "sample:local",
        "/hello.txt",
    ]);
    let user = service.run(&["ps", "-aq"]);
    service.conflict(
        "DELETE",
        "/volumes/data",
        None,
        &format!("remove data: volume is in use - [{user}]"),
    );
    let missing = service.expect("DELETE", "/volumes/nope", None, 404);
    assert_eq!(missing["message"], "get nope: no such volume");
    service.expect("DELETE", "/volumes/nope?force=1", None, 204);

    // Prune removes only anonymous volumes, which only containers make,
    // unless all=true. An unnamed volume from the API is not anonymous.
    let pruned = service.expect("POST", "/volumes/prune", None, 200);
    assert_eq!(pruned["VolumesDeleted"], serde_json::json!([]));
    assert!(pruned["SpaceReclaimed"].is_u64(), "{pruned}");
    let labelled = service.expect(
        "POST",
        &format!(
            "/volumes/prune?filters={}",
            query(r#"{"all":["true"],"label":["keep=no"]}"#)
        ),
        None,
        200,
    );
    assert_eq!(labelled["VolumesDeleted"], serde_json::json!([]));
    let all = format!("/volumes/prune?filters={}", query(r#"{"all":["true"]}"#));
    let unused = service.expect("POST", &all, None, 200);
    assert_eq!(unused["VolumesDeleted"], serde_json::json!([anonymous]));
    service.run(&["rm", "user"]);
    let freed = service.expect("POST", &all, None, 200);
    assert_eq!(freed["VolumesDeleted"], serde_json::json!(["data"]));
    service.expect(
        "POST",
        "/volumes/create",
        Some(serde_json::json!({"Name": "data"})),
        201,
    );
    service.expect("DELETE", "/volumes/data", None, 204);
    service.missing("/volumes/data", "get data: no such volume");
}

#[test]
fn the_docker_cli_manages_networks_and_volumes() {
    let service = Service::start();
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    let Some(id) = service.docker_output(&["network", "create", "--label", "tier=db", "back"])
    else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    assert_eq!(id.len(), 64, "{id}");
    service.docker_output(&["network", "connect", "--alias", "db", "back", "web"]);
    let inspect: Value =
        serde_json::from_str(&service.run(&["network", "inspect", "back"])).unwrap();
    assert_eq!(
        inspect[0]["Containers"].as_object().unwrap().len(),
        1,
        "{inspect}"
    );
    service.docker_output(&["network", "disconnect", "back", "web"]);
    assert_eq!(
        service.docker_output(&["network", "rm", "back"]).as_deref(),
        Some("back")
    );
    service.docker_output(&["network", "create", "spare"]);
    let pruned = service.docker_output(&["network", "prune", "-f"]).unwrap();
    assert!(pruned.contains("spare"), "{pruned}");

    assert_eq!(
        service
            .docker_output(&["volume", "create", "data"])
            .as_deref(),
        Some("data")
    );
    assert!(service.run(&["volume", "ls"]).contains("data"));
    assert_eq!(
        service.docker_output(&["volume", "rm", "data"]).as_deref(),
        Some("data")
    );
    service.docker_output(&["volume", "create", "extra"]);
    let pruned = service.docker_output(&["volume", "prune", "-af"]).unwrap();
    assert!(pruned.contains("extra"), "{pruned}");
    assert!(!service.run(&["volume", "ls", "-q"]).contains("extra"));
}

/// Splits Docker's multiplexed stream into (stdout, stderr).
fn demux(mut bytes: &[u8]) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    while !bytes.is_empty() {
        assert!(bytes.len() >= 8, "partial frame header: {bytes:?}");
        let length = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let payload = &bytes[8..8 + length];
        match bytes[0] {
            1 => out.extend_from_slice(payload),
            2 => err.extend_from_slice(payload),
            other => panic!("unexpected stream {other}"),
        }
        bytes = &bytes[8 + length..];
    }
    (text(&out), text(&err))
}

impl Service {
    /// Creates a container that runs a shell command on the host and returns its ID.
    fn shell(&self, name: &str, script: &str, extra: Value) -> String {
        let mut body = serde_json::json!({
            "Image": "sample:local",
            "Cmd": ["/bin/sh", "-c", script],
        });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let created = self.expect(
            "POST",
            &format!("/containers/create?name={name}"),
            Some(body),
            201,
        );
        created["Id"].as_str().unwrap().to_owned()
    }
}

#[test]
fn reads_container_logs() {
    let service = Service::start();
    service.sample_image();
    service.shell(
        "talk",
        "echo one; echo two >&2; sleep 0.1; echo three",
        serde_json::json!({}),
    );
    let never = service.request("GET", "/containers/talk/logs?stdout=1&stderr=1");
    assert_eq!(never.status, 200);
    assert!(never.body.is_empty(), "{}", text(&never.body));
    service.expect("POST", "/containers/talk/start", None, 204);
    assert_eq!(
        service.expect("POST", "/containers/talk/wait", None, 200)["StatusCode"],
        0
    );

    let both = service.request("GET", "/containers/talk/logs?stdout=1&stderr=1");
    assert_eq!(both.status, 200);
    assert_eq!(
        both.header("content-type"),
        Some("application/vnd.docker.multiplexed-stream")
    );
    assert_eq!(demux(&both.body), ("one\nthree\n".into(), "two\n".into()));
    let out = service.request("GET", "/v1.47/containers/talk/logs?stdout=true");
    assert_eq!(demux(&out.body), ("one\nthree\n".into(), String::new()));
    let err = service.request("GET", "/containers/talk/logs?stderr=1");
    assert_eq!(demux(&err.body), (String::new(), "two\n".into()));
    let tail = service.request("GET", "/containers/talk/logs?stdout=1&tail=1");
    assert_eq!(demux(&tail.body), ("three\n".into(), String::new()));
    let none = service.request("GET", "/containers/talk/logs?stdout=1&tail=0");
    assert!(none.body.is_empty());
    let neither = service.request("GET", "/containers/talk/logs");
    assert_eq!(neither.status, 400);
    assert_eq!(
        neither.json()["message"],
        "Bad parameters: you must choose at least one stream"
    );
    service.missing("/containers/nope/logs?stdout=1", "No such container: nope");

    // Follow streams until the container exits.
    service.shell(
        "slow",
        "echo start; sleep 1; echo end",
        serde_json::json!({}),
    );
    service.expect("POST", "/containers/slow/start", None, 204);
    let began = Instant::now();
    let followed = service.request("GET", "/containers/slow/logs?stdout=1&follow=1");
    assert!(
        began.elapsed() >= Duration::from_millis(500),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        demux(&followed.body),
        ("start\nend\n".into(), String::new())
    );

    // A terminal has one stream, sent without frame headers.
    service.shell(
        "tty",
        "echo on a terminal",
        serde_json::json!({"Tty": true}),
    );
    service.expect("POST", "/containers/tty/start", None, 204);
    service.expect("POST", "/containers/tty/wait", None, 200);
    let raw = service.request("GET", "/containers/tty/logs?stdout=1&stderr=1");
    assert_eq!(
        raw.header("content-type"),
        Some("application/vnd.docker.raw-stream")
    );
    assert_eq!(text(&raw.body), "on a terminal\n");

    let Some(mut docker) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let logs = docker.args(["logs", "talk"]).output().unwrap();
    assert!(logs.status.success(), "{}", text(&logs.stderr));
    assert_eq!(text(&logs.stdout), "one\nthree\n");
    assert_eq!(text(&logs.stderr), "two\n");
    assert_eq!(
        service
            .docker_output(&["logs", "--tail", "1", "-f", "slow"])
            .as_deref(),
        Some("end")
    );
}

impl Service {
    /// Sends a request that takes over the connection and returns the socket
    /// after the response head, with the status.
    fn hijack(&self, method: &str, path: &str, body: Option<&Value>) -> (UnixStream, u16) {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        let body = body.map_or_else(Vec::new, |b| serde_json::to_vec(b).unwrap());
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(&body).unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            assert_eq!(stream.read(&mut byte).unwrap(), 1, "{}", text(&head));
            head.push(byte[0]);
        }
        let status = text(&head).split(' ').nth(1).unwrap().parse().unwrap();
        (stream, status)
    }

    /// Sends a request on another thread, for calls that block.
    fn later(&self, method: &'static str, path: String) -> thread::JoinHandle<Response> {
        let socket = self.socket.clone();
        thread::spawn(move || {
            let mut stream = UnixStream::connect(&socket).unwrap();
            write!(
                stream,
                "{method} {path} HTTP/1.1\r\nHost: docker\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).unwrap();
            Response::parse(&raw)
        })
    }
}

fn read_all(mut stream: UnixStream) -> Vec<u8> {
    let mut out = Vec::new();
    stream.read_to_end(&mut out).unwrap();
    out
}

#[test]
fn attaches_to_containers_and_waits_for_exits() {
    let service = Service::start();
    service.sample_image();
    service.shell(
        "greet",
        "echo hello; echo oops >&2; exit 3",
        serde_json::json!({}),
    );
    let (attached, status) = service.hijack(
        "POST",
        "/containers/greet/attach?stream=1&stdout=1&stderr=1",
        None,
    );
    assert_eq!(status, 101);
    let waiting = service.later("POST", "/containers/greet/wait?condition=next-exit".into());
    thread::sleep(Duration::from_millis(200));
    service.expect("POST", "/containers/greet/start", None, 204);
    assert_eq!(
        demux(&read_all(attached)),
        ("hello\n".into(), "oops\n".into())
    );
    assert_eq!(waiting.join().unwrap().json()["StatusCode"], 3);

    // next-exit ignores the exit that already happened.
    let next = service.later("POST", "/containers/greet/wait?condition=next-exit".into());
    thread::sleep(Duration::from_millis(400));
    assert!(!next.is_finished());
    service.expect("POST", "/containers/greet/start", None, 204);
    assert_eq!(next.join().unwrap().json()["StatusCode"], 3);
    service.expect(
        "POST",
        "/containers/greet/wait?condition=sometime",
        None,
        400,
    );

    // logs=1 replays what the container wrote before.
    let (replay, _) = service.hijack("POST", "/containers/greet/attach?logs=1&stdout=1", None);
    assert_eq!(demux(&read_all(replay)).0, "hello\nhello\n");

    // Input reaches the container; with StdinOnce, closing it ends the input.
    service.shell(
        "echo",
        "cat; echo done",
        serde_json::json!({"OpenStdin": true, "StdinOnce": true, "AttachStdin": true}),
    );
    let (mut attached, _) = service.hijack(
        "POST",
        "/containers/echo/attach?stream=1&stdin=1&stdout=1&stderr=1",
        None,
    );
    service.expect("POST", "/containers/echo/start", None, 204);
    attached.write_all(b"ping\n").unwrap();
    attached.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(demux(&read_all(attached)).0, "ping\ndone\n");
    assert_eq!(
        service.expect("POST", "/containers/echo/wait", None, 200)["StatusCode"],
        0
    );

    let missing = service.expect(
        "POST",
        "/containers/nope/attach?stream=1&stdout=1",
        None,
        404,
    );
    assert_eq!(missing["message"], "No such container: nope");
}

#[test]
fn removes_containers_that_exit_when_asked() {
    let service = Service::start();
    service.sample_image();
    service.shell(
        "temp",
        "exit 4",
        serde_json::json!({"HostConfig": {"AutoRemove": true}}),
    );
    assert_eq!(
        service.get("/containers/temp/json")["HostConfig"]["AutoRemove"],
        true
    );
    let removed = service.later("POST", "/containers/temp/wait?condition=removed".into());
    thread::sleep(Duration::from_millis(200));
    service.expect("POST", "/containers/temp/start", None, 204);
    assert_eq!(removed.join().unwrap().json()["StatusCode"], 4);
    service.missing("/containers/temp/json", "No such container: temp");
    let conflict = service.expect(
        "POST",
        "/containers/create",
        Some(serde_json::json!({
            "Image": "sample:local",
            "HostConfig": {"AutoRemove": true, "RestartPolicy": {"Name": "always"}},
        })),
        400,
    );
    assert!(
        conflict["message"].as_str().unwrap().contains("restart"),
        "{conflict}"
    );
}

#[test]
fn resizes_container_terminals() {
    let service = Service::start();
    service.sample_image();
    service.shell("term", "sleep 2", serde_json::json!({"Tty": true}));
    service.conflict(
        "POST",
        "/containers/term/resize?h=24&w=80",
        None,
        "is not running",
    );
    service.expect("POST", "/containers/term/start", None, 204);
    service.expect("POST", "/containers/term/resize?h=24&w=80", None, 200);
    service.expect("POST", "/containers/term/resize?h=x&w=80", None, 400);
    let missing = service.expect("POST", "/containers/nope/resize?h=1&w=1", None, 404);
    assert_eq!(missing["message"], "No such container: nope");
}

#[test]
fn the_docker_cli_runs_in_the_foreground() {
    let service = Service::start();
    service.sample_image();
    let Some(mut docker) = service.docker() else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    let run = docker
        .args([
            "run",
            "--name",
            "fg",
            "sample:local",
            "/bin/sh",
            "-c",
            "echo out; echo err >&2; exit 7",
        ])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(7), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "out\n");
    assert_eq!(text(&run.stderr), "err\n");

    let again = service
        .docker()
        .unwrap()
        .args(["start", "-a", "fg"])
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(7), "{}", text(&again.stderr));
    assert_eq!(text(&again.stdout), "out\n");

    let mut piped = service
        .docker()
        .unwrap()
        .args([
            "run",
            "-i",
            "--rm",
            "sample:local",
            "/bin/sh",
            "-c",
            "cat; echo end",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    piped.stdin.take().unwrap().write_all(b"piped\n").unwrap();
    let piped = piped.wait_with_output().unwrap();
    assert!(piped.status.success(), "{}", text(&piped.stderr));
    assert_eq!(text(&piped.stdout), "piped\nend\n");
    // --rm removed it; only fg is left.
    assert_eq!(service.run(&["ps", "-aq"]).lines().count(), 1);
}

/// Creates an exec instance and returns its ID.
fn create_exec(service: &Service, container: &str, config: Value) -> String {
    service.expect(
        "POST",
        &format!("/containers/{container}/exec"),
        Some(config),
        201,
    )["Id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn an_exec_of_a_missing_program_has_dockers_status() {
    let service = Service::start();
    service.sample_image();
    service.shell("box", "sleep 5", serde_json::json!({}));
    service.expect("POST", "/containers/box/start", None, 204);
    for tty in [false, true] {
        let config = serde_json::json!({"AttachStderr": true, "Tty": tty, "Cmd": ["nosuch"]});
        let id = create_exec(&service, "box", config);
        let path = format!("/exec/{id}/start");
        let (stream, _) = service.hijack("POST", &path, Some(&serde_json::json!({})));
        let output = read_all(stream);
        let output = if tty { text(&output) } else { demux(&output).1 };
        assert_eq!(
            output,
            "exec failed: exec: \"nosuch\": executable file not found in $PATH\r\n"
        );
        assert_eq!(service.get(&format!("/exec/{id}/json"))["ExitCode"], 127);
    }
}

#[test]
fn runs_commands_in_containers() {
    let service = Service::start();
    service.sample_image();
    let container = service.shell("box", "sleep 5", serde_json::json!({}));
    let echo = serde_json::json!({"Cmd": ["/bin/sh", "-c", "true"]});
    service.conflict("POST", "/containers/box/exec", Some(echo), "is not running");
    service.expect("POST", "/containers/box/start", None, 204);
    service.expect(
        "POST",
        "/containers/box/exec",
        Some(serde_json::json!({"AttachStdout": true})),
        400,
    );

    let id = create_exec(
        &service,
        "box",
        serde_json::json!({
            "AttachStdout": true,
            "AttachStderr": true,
            "Cmd": ["/bin/sh", "-c", "echo $GREETING from $(pwd); echo bad >&2; exit 5"],
            "Env": ["GREETING=hi"],
            "WorkingDir": "/tmp",
            "Privileged": true,
        }),
    );
    let before = service.get(&format!("/exec/{id}/json"));
    assert_eq!(before["ID"], id.as_str());
    assert_eq!(before["Running"], false);
    assert_eq!(before["ContainerID"], container.as_str());
    assert_eq!(before["ProcessConfig"]["entrypoint"], "/bin/sh");
    assert_eq!(before["ProcessConfig"]["privileged"], true);
    let (stream, status) = service.hijack(
        "POST",
        &format!("/exec/{id}/start"),
        Some(&serde_json::json!({"Detach": false, "Tty": false})),
    );
    assert_eq!(status, 101);
    assert_eq!(
        demux(&read_all(stream)),
        ("hi from /tmp\n".into(), "bad\n".into())
    );
    let after = service.get(&format!("/exec/{id}/json"));
    assert_eq!(after["ExitCode"], 5);
    assert_eq!(after["Running"], false);
    service.conflict(
        "POST",
        &format!("/exec/{id}/resize?h=24&w=80"),
        None,
        "is not running",
    );

    // Input reaches the command and ends when the client closes it.
    let id = create_exec(
        &service,
        "box",
        serde_json::json!({
            "AttachStdin": true,
            "AttachStdout": true,
            "Cmd": ["/bin/sh", "-c", "cat; echo end"],
        }),
    );
    let (mut stream, _) = service.hijack(
        "POST",
        &format!("/exec/{id}/start"),
        Some(&serde_json::json!({})),
    );
    stream.write_all(b"ping\n").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(demux(&read_all(stream)).0, "ping\nend\n");

    // A terminal carries raw output.
    let id = create_exec(
        &service,
        "box",
        serde_json::json!({
            "AttachStdout": true,
            "Tty": true,
            "Cmd": ["/bin/sh", "-c", "tty >/dev/null && echo terminal"],
        }),
    );
    let (stream, _) = service.hijack(
        "POST",
        &format!("/exec/{id}/start"),
        Some(&serde_json::json!({"Tty": true})),
    );
    assert_eq!(text(&read_all(stream)).trim_end(), "terminal");

    // Detached commands run in the background.
    let id = create_exec(
        &service,
        "box",
        serde_json::json!({"Cmd": ["/bin/sh", "-c", "sleep 0.2; exit 2"]}),
    );
    service.expect(
        "POST",
        &format!("/exec/{id}/start"),
        Some(serde_json::json!({"Detach": true})),
        200,
    );
    let mut inspect = service.get(&format!("/exec/{id}/json"));
    for _ in 0..100 {
        if inspect["Running"] == false {
            break;
        }
        thread::sleep(Duration::from_millis(50));
        inspect = service.get(&format!("/exec/{id}/json"));
    }
    assert_eq!(inspect["ExitCode"], 2);
    service.expect("POST", &format!("/exec/{id}/resize?h=x&w=1"), None, 400);
    let missing = service.expect("POST", "/exec/nope/start", Some(serde_json::json!({})), 404);
    assert_eq!(missing["message"], "No such exec instance: nope");
    service.expect("GET", "/exec/nope/json", None, 404);
}

#[test]
fn the_docker_cli_runs_commands_in_containers() {
    let service = Service::start();
    service.sample_image();
    service.shell("box", "sleep 5", serde_json::json!({}));
    service.expect("POST", "/containers/box/start", None, 204);
    let Some(mut docker) = service.docker() else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    let run = docker
        .args([
            "exec",
            "-e",
            "WHO=cli",
            "box",
            "/bin/sh",
            "-c",
            "echo $WHO; exit 3",
        ])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(3), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "cli\n");

    let mut piped = service
        .docker()
        .unwrap()
        .args(["exec", "-i", "box", "/bin/sh", "-c", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    piped.stdin.take().unwrap().write_all(b"piped\n").unwrap();
    let piped = piped.wait_with_output().unwrap();
    assert!(piped.status.success(), "{}", text(&piped.stderr));
    assert_eq!(text(&piped.stdout), "piped\n");
}

/// The JSON lines of a streamed reply.
fn json_lines(body: &[u8]) -> Vec<Value> {
    text(body)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn pulls_images_and_reports_progress() {
    let source = Service::start();
    let registry = Registry::start(&source);
    registry.login(&source);
    let image = source.sample_image();
    let repository = format!("{}/sample", registry.authority);
    for tag in ["1", "2"] {
        let reference = format!("{repository}:{tag}");
        source.run(&["tag", "sample:local", &reference]);
        source.run(&["push", "--insecure-registry", &reference]);
    }
    let reference = format!("{repository}:1");

    let consumer = Service::start();
    registry.login(&consumer);
    // Docker treats registries on loopback addresses as insecure.
    let pull = |tag: &str| {
        consumer.send(
            "POST",
            &format!("/images/create?fromImage={repository}&tag={tag}"),
            None,
        )
    };
    let first = pull("1");
    assert_eq!(first.status, 200, "{}", text(&first.body));
    let lines = json_lines(&first.body);
    assert_eq!(lines[0]["status"], "Pulling from sample");
    assert_eq!(lines[0]["id"], "1");
    assert!(
        lines.iter().any(|l| l["status"]
            .as_str()
            .is_some_and(|s| s.starts_with("Digest: sha256:"))),
        "{lines:?}"
    );
    assert_eq!(
        lines.last().unwrap()["status"],
        format!("Status: Downloaded newer image for {reference}")
    );
    assert_eq!(
        consumer.get(&format!("/images/{reference}/json"))["Id"],
        image.as_str()
    );
    assert_eq!(
        json_lines(&pull("1").body).last().unwrap()["status"],
        format!("Status: Image is up to date for {reference}")
    );

    let missing = pull("nope");
    assert_eq!(missing.status, 404, "{}", text(&missing.body));
    assert!(
        missing.json()["message"]
            .as_str()
            .unwrap()
            .contains("not found"),
        "{}",
        text(&missing.body)
    );
    consumer.expect("POST", "/images/create?fromSrc=ftp://example", None, 400);

    let Some(mut docker) = consumer.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    consumer.run(&["rmi", &reference]);
    let pulled = docker.args(["pull", &reference]).output().unwrap();
    assert!(pulled.status.success(), "{}", text(&pulled.stderr));
    assert!(
        text(&pulled.stdout).contains("Downloaded newer image"),
        "{}",
        text(&pulled.stdout)
    );
    // run pulls an image it does not have.
    let run = consumer
        .docker()
        .unwrap()
        .args([
            "run",
            "--rm",
            &format!("{repository}:2"),
            "/bin/sh",
            "-c",
            "echo pulled",
        ])
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "pulled\n");
}

/// Percent-encodes a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Now as a Docker timestamp with nanoseconds.
fn now_precise() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    format!("{}.{:09}", now.as_secs(), now.subsec_nanos())
}

#[test]
fn streams_events() {
    let service = Service::start();
    let image = service.sample_image();
    // Docker replays history whenever since or until is given, so start
    // after the sample image's events.
    let since = now_precise();
    let until = now_seconds() + 4;
    let watch = |filters: Value| {
        service.later(
            "GET",
            format!(
                "/events?since={since}&until={until}&filters={}",
                encode(&filters.to_string())
            ),
        )
    };
    let containers = watch(serde_json::json!({"type": ["container"]}));
    let images = watch(serde_json::json!({"type": ["image"], "event": ["tag", "untag"]}));
    let named = watch(serde_json::json!({"container": ["other"]}));
    thread::sleep(Duration::from_millis(500));

    let id = service.shell("ev", "exit 3", serde_json::json!({"Labels": {"team": "a"}}));
    service.expect("POST", "/containers/ev/start", None, 204);
    service.expect("POST", "/containers/ev/wait", None, 200);
    thread::sleep(Duration::from_millis(300));
    service.expect("DELETE", "/containers/ev", None, 204);
    service.expect(
        "POST",
        "/images/sample:local/tag?repo=other&tag=1",
        None,
        201,
    );
    thread::sleep(Duration::from_millis(300));
    service.expect("DELETE", "/images/other:1", None, 200);

    let lines = json_lines(&containers.join().unwrap().body);
    let actions: Vec<&str> = lines
        .iter()
        .map(|e| e["Action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["create", "start", "die", "destroy"], "{lines:?}");
    for event in &lines {
        assert_eq!(event["Type"], "container");
        assert_eq!(event["Actor"]["ID"], id.as_str());
        assert_eq!(event["Actor"]["Attributes"]["name"], "ev");
        assert_eq!(event["Actor"]["Attributes"]["team"], "a");
        assert_eq!(event["Actor"]["Attributes"]["image"], "sample:local");
        assert!(event["timeNano"].as_u64().unwrap() > 0);
    }
    assert_eq!(lines[2]["Actor"]["Attributes"]["exitCode"], "3");

    let lines = json_lines(&images.join().unwrap().body);
    let actions: Vec<(&str, &str)> = lines
        .iter()
        .map(|e| {
            (
                e["Action"].as_str().unwrap(),
                e["Actor"]["Attributes"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        actions,
        [("tag", "other:1"), ("untag", "other:1")],
        "{lines:?}"
    );
    assert_eq!(lines[0]["Actor"]["ID"], image.as_str());
    // Docker compares the container filter with the names of all objects, so
    // it finds the image `other:1`, but not the container `ev`.
    let lines = json_lines(&named.join().unwrap().body);
    assert_eq!(actions_of(&lines, "container"), Vec::<String>::new());
    assert_eq!(actions_of(&lines, "image"), ["tag", "untag"]);

    // An until in the past ends the stream at once, after any history.
    let past = service.send(
        "GET",
        &format!(
            "/events?since={}&until={}",
            now_seconds() - 20,
            now_seconds() - 10
        ),
        None,
    );
    assert_eq!(past.status, 200);
    assert!(json_lines(&past.body).is_empty());
    service.expect(
        "GET",
        &format!("/events?filters={}", encode(r#"{"colour":["red"]}"#)),
        None,
        400,
    );

    let Some(mut docker) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let since = now_precise();
    let until = (now_seconds() + 3).to_string();
    let events = thread::spawn(move || {
        docker
            .args(["events", "--since", &since, "--until", &until])
            .args(["--filter", "event=start"])
            .output()
            .unwrap()
    });
    thread::sleep(Duration::from_millis(800));
    service.shell("cli", "exit 0", serde_json::json!({}));
    service.expect("POST", "/containers/cli/start", None, 204);
    let events = events.join().unwrap();
    assert!(events.status.success(), "{}", text(&events.stderr));
    let printed = text(&events.stdout);
    assert_eq!(printed.lines().count(), 1, "{printed}");
    assert!(printed.contains("container start"), "{printed}");
    assert!(printed.contains("name=cli"), "{printed}");
}

/// The actions of the events of one type, in order.
fn actions_of(lines: &[Value], kind: &str) -> Vec<String> {
    let lines: Vec<Value> = lines
        .iter()
        .filter(|e| e["Type"] == kind)
        .cloned()
        .collect();
    actions(&lines)
}

/// The actions of container events, in order.
fn actions(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|e| e["Action"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn events_keep_a_history() {
    let service = Service::start();
    let image = service.sample_image();
    let since = now_precise();
    // Created and removed faster than any poll.
    service.shell("brief", "exit 0", serde_json::json!({}));
    service.expect("DELETE", "/containers/brief", None, 204);
    let id = service.shell("hist", "exit 4", serde_json::json!({}));
    service.expect("POST", "/containers/hist/start", None, 204);
    service.expect("POST", "/containers/hist/wait", None, 200);
    service.expect("POST", "/containers/hist/rename?name=kept", None, 204);
    service.expect(
        "POST",
        "/images/sample:local/tag?repo=other&tag=1",
        None,
        201,
    );
    service.expect("DELETE", "/images/other:1", None, 200);
    service.expect("DELETE", "/containers/kept", None, 204);
    thread::sleep(Duration::from_millis(50));
    let until = now_precise();

    let history = |filters: &str| {
        let response = service.send(
            "GET",
            &format!(
                "/events?since={since}&until={until}&filters={}",
                encode(filters)
            ),
            None,
        );
        assert_eq!(response.status, 200, "{}", text(&response.body));
        json_lines(&response.body)
    };
    let containers = history(r#"{"type":["container"]}"#);
    assert_eq!(
        actions(&containers),
        [
            "create", "destroy", "create", "start", "die", "rename", "destroy"
        ],
        "{containers:?}"
    );
    assert_eq!(containers[0]["Actor"]["Attributes"]["name"], "brief");
    assert_eq!(containers[2]["Actor"]["ID"], id.as_str());
    assert_eq!(containers[4]["Actor"]["Attributes"]["exitCode"], "4");
    assert_eq!(containers[5]["Actor"]["Attributes"]["oldName"], "/hist");
    assert_eq!(containers[5]["Actor"]["Attributes"]["name"], "kept");
    assert_eq!(containers[6]["Actor"]["Attributes"]["name"], "kept");
    let stamps: Vec<u64> = containers
        .iter()
        .map(|e| e["timeNano"].as_u64().unwrap())
        .collect();
    assert!(stamps.windows(2).all(|w| w[0] <= w[1]), "{stamps:?}");

    let images = history(r#"{"type":["image"]}"#);
    let tags: Vec<(String, &str)> = images
        .iter()
        .map(|e| {
            (
                e["Action"].as_str().unwrap().to_owned(),
                e["Actor"]["Attributes"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        tags,
        [
            ("tag".to_owned(), "other:1"),
            ("untag".to_owned(), "other:1")
        ],
        "{images:?}"
    );
    assert_eq!(images[0]["Actor"]["ID"], image.as_str());

    // A window after the changes is empty.
    let later = service.send(
        "GET",
        &format!("/events?since={until}&until={}", now_precise()),
        None,
    );
    assert!(json_lines(&later.body).is_empty(), "{}", text(&later.body));
    // The sample image's import is in the history too: like Docker, the
    // tag comes first.
    let all = service.send("GET", &format!("/events?until={until}"), None);
    let all = json_lines(&all.body);
    let first: Vec<(&str, &str)> = all[..2]
        .iter()
        .map(|e| {
            (
                e["Action"].as_str().unwrap(),
                e["Actor"]["ID"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        first,
        [("tag", image.as_str()), ("import", image.as_str())],
        "{all:?}"
    );

    let Some(mut docker) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let output = docker
        .args(["events", "--since", &since, "--until", &until])
        .args(["--filter", "type=container", "--format", "{{.Action}}"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout).lines().collect::<Vec<_>>(),
        [
            "create", "destroy", "create", "start", "die", "rename", "destroy"
        ]
    );
}

#[test]
fn events_record_container_controls() {
    let service = Service::start();
    service.sample_image();
    let since = now_precise();
    service.expect(
        "POST",
        "/containers/create?name=web",
        Some(serde_json::json!({"Image": "sample:local", "Cmd": ["serve"]})),
        201,
    );
    service.expect("POST", "/containers/web/start", None, 204);
    service.expect("POST", "/containers/web/pause", None, 204);
    service.expect("POST", "/containers/web/unpause", None, 204);
    service.expect("POST", "/containers/web/stop?t=1", None, 204);
    service.expect("POST", "/containers/web/restart?t=1", None, 204);
    service.expect("POST", "/containers/web/kill?signal=SIGKILL", None, 204);
    service.expect(
        "POST",
        "/containers/web/update",
        Some(serde_json::json!({"RestartPolicy": {"Name": "no"}})),
        200,
    );
    thread::sleep(Duration::from_millis(300));
    let until = now_precise();
    let response = service.send(
        "GET",
        &format!(
            "/events?since={since}&until={until}&filters={}",
            encode(r#"{"container":["web"]}"#)
        ),
        None,
    );
    let lines = json_lines(&response.body);
    let actions = actions(&lines);
    let position = |action: &str| {
        actions
            .iter()
            .position(|a| a == action)
            .unwrap_or_else(|| panic!("no {action} in {actions:?}"))
    };
    assert_eq!(&actions[..4], ["create", "start", "pause", "unpause"]);
    for action in ["kill", "die", "stop", "restart", "update"] {
        position(action);
    }
    // Docker's order for stop and restart: kill, stop, die, then start, restart.
    assert_eq!(
        &actions[4..9],
        ["kill", "stop", "die", "start", "restart"],
        "{actions:?}"
    );
    let kills: Vec<&Value> = lines.iter().filter(|e| e["Action"] == "kill").collect();
    assert_eq!(kills[0]["Actor"]["Attributes"]["signal"], "15", "{kills:?}");
    assert_eq!(kills.last().unwrap()["Actor"]["Attributes"]["signal"], "9");
    // A kill returns before the exit is recorded, as in Docker.
    assert!(actions[9..].contains(&"update".to_owned()), "{actions:?}");
}

/// Every event since `since`, as `type action` with the exec command cut off.
fn event_kinds(service: &Service, since: &str) -> (Vec<String>, Vec<Value>) {
    let until = now_precise();
    let path = format!("/events?since={since}&until={until}");
    let lines = json_lines(&service.send("GET", &path, None).body);
    let kinds = lines
        .iter()
        .map(|e| {
            let action = e["Action"].as_str().unwrap();
            format!("{} {action}", e["Type"].as_str().unwrap())
        })
        .collect();
    (kinds, lines)
}

#[test]
fn events_record_networks_and_volumes() {
    let service = Service::start();
    service.sample_image();
    let since = now_precise();
    let network = service.run(&["network", "create", "ev-net"]);
    let network = network.trim();
    service.run(&["volume", "create", "data"]);
    // The volume exists already, so this creates nothing.
    service.run(&["volume", "create", "data"]);
    let host = service.temp.path().join("host");
    fs::create_dir(&host).unwrap();
    let bind = format!("{}:/host", host.display());
    service.run(&[
        "create",
        "--name",
        "app",
        "--network",
        "ev-net",
        "-v",
        "data:/data:ro",
        "-v",
        "made:/made",
        "-v",
        &bind,
        "sample:local",
        "/bin/sh",
        "-c",
        "exit 0",
    ]);
    // Changing the networks of a container that doesn't run connects nothing.
    service.run(&["network", "create", "spare"]);
    service.run(&["network", "connect", "spare", "app"]);
    service.run(&["network", "disconnect", "spare", "app"]);
    let run = [
        "network connect",
        "volume mount",
        "volume mount",
        "container start",
        "network disconnect",
        "volume unmount",
        "volume unmount",
        "container die",
    ];
    service.run(&["start", "-a", "app"]);
    service.run(&["start", "app"]);
    service.run(&["wait", "app"]);
    thread::sleep(Duration::from_millis(200));
    service.run(&["rm", "app"]);
    service.run(&["network", "rm", "ev-net"]);
    service.run(&["volume", "rm", "data"]);
    service.run(&["network", "prune", "-f"]);
    service.run(&["volume", "prune", "-a", "-f"]);
    let (kinds, lines) = event_kinds(&service, &since);
    let mut expected = vec![
        "network create",
        "volume create",
        "volume create",
        "container create",
        "network create",
    ];
    expected.extend(run);
    expected.extend(run);
    expected.extend([
        "container destroy",
        "network destroy",
        "volume destroy",
        "network destroy",
        "network prune",
        "volume destroy",
        "volume prune",
    ]);
    assert_eq!(kinds, expected);

    let id = lines[3]["Actor"]["ID"].as_str().unwrap();
    let actor = |position: usize| &lines[position]["Actor"];
    assert_eq!(
        *actor(0),
        serde_json::json!({"ID": network, "Attributes": {"name": "ev-net", "type": "bridge"}})
    );
    let joined = serde_json::json!({"ID": network,
        "Attributes": {"name": "ev-net", "type": "bridge", "container": id}});
    assert_eq!(*actor(5), joined);
    assert_eq!(*actor(9), joined);
    assert_eq!(
        *actor(1),
        serde_json::json!({"ID": "data", "Attributes": {"driver": "local"}})
    );
    assert_eq!(
        *actor(6),
        serde_json::json!({"ID": "data", "Attributes": {"driver": "local", "container": id,
            "destination": "/data", "propagation": "", "read/write": "false"}})
    );
    assert_eq!(actor(7)["ID"], "made");
    assert_eq!(actor(7)["Attributes"]["read/write"], "true");
    assert_eq!(
        *actor(10),
        serde_json::json!({"ID": "data", "Attributes": {"driver": "local", "container": id}})
    );
    // Docker's older container fields stay out of the other types.
    assert!(lines[0].get("status").is_none(), "{:?}", lines[0]);

    // The filters take a network by name or ID and a volume by name.
    let shown = |filter: &str| {
        let until = now_precise();
        let args = ["events", "--since", &since, "--until", &until];
        let args = [&args[..], &["--format", "{{.Action}}", "--filter", filter]].concat();
        service.run(&args).lines().count()
    };
    for filter in ["network=ev-net", &format!("network={}", &network[..12])] {
        assert_eq!(shown(filter), 6, "{filter}");
    }
    assert_eq!(shown("volume=data"), 6);
    assert_eq!(shown("type=volume"), 13);
}

#[test]
fn a_failed_start_leaves_no_connection_or_mount_open_in_the_events() {
    let service = Service::start();
    service.sample_image();
    service.run(&[
        "create",
        "--name",
        "app",
        "-v",
        "data:/data",
        "sample:local",
        "/bin/sh",
    ]);
    let runtime = service.bin.join("youki");
    fs::write(&runtime, "#!/bin/sh\nexit 1\n").unwrap();
    for args in [&["start", "app"][..], &["start", "-a", "app"]] {
        let since = now_precise();
        let output = service.bocker().args(args).output().unwrap();
        assert!(!output.status.success());
        thread::sleep(Duration::from_millis(200));
        let (kinds, _) = event_kinds(&service, &since);
        let count = |kind: &str| kinds.iter().filter(|k| *k == kind).count();
        for (open, close) in [
            ("network connect", "network disconnect"),
            ("volume mount", "volume unmount"),
        ] {
            assert_eq!((count(open), count(close)), (1, 1), "{args:?}: {kinds:?}");
        }
    }
}

#[test]
fn events_record_execs() {
    let service = Service::start();
    service.sample_image();
    service.run(&["run", "-d", "--name", "box", "sample:local", "serve"]);
    let since = now_precise();
    let id = create_exec(
        &service,
        "box",
        serde_json::json!({"Cmd": ["/bin/sh", "-c", "exit 3"], "AttachStdout": true}),
    );
    service.expect(
        "POST",
        &format!("/exec/{id}/start"),
        Some(serde_json::json!({"Detach": true})),
        200,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while service.get(&format!("/exec/{id}/json"))["Running"] == true {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    let status = service
        .bocker()
        .args(["exec", "box", "/bin/sh", "-c", "exit 4"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(4));
    let tty = create_exec(
        &service,
        "box",
        serde_json::json!({"Cmd": ["/bin/sh"], "Tty": true, "AttachStdout": true}),
    );
    service.run(&["rm", "-f", "box"]);
    // An exec of a container that is gone, or not running, records nothing.
    let stopped = service.send("POST", &format!("/exec/{tty}/start"), None);
    assert_ne!(stopped.status, 200);

    let (kinds, lines) = event_kinds(&service, &since);
    let execs: Vec<&str> = kinds
        .iter()
        .filter(|kind| kind.contains("exec_"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        execs,
        [
            "container exec_create: /bin/sh -c exit 3",
            "container exec_start: /bin/sh -c exit 3",
            "container exec_die",
            "container exec_create: /bin/sh -c exit 4",
            "container exec_start: /bin/sh -c exit 4",
            "container exec_die",
            // Docker joins the program and its arguments with a space, also
            // when there are none.
            "container exec_create: /bin/sh ",
        ]
    );
    for (position, code) in [(2, "3"), (5, "4")] {
        let attributes = &lines[position]["Actor"]["Attributes"];
        assert_eq!(attributes["exitCode"], code);
        assert_eq!(attributes["name"], "box");
        assert_eq!(attributes["image"], "sample:local");
        assert_eq!(
            attributes["execID"],
            lines[position - 1]["Actor"]["Attributes"]["execID"]
        );
    }
    assert_eq!(lines[0]["Actor"]["Attributes"]["execID"], id.as_str());
    assert_eq!(lines[0]["status"], "exec_create: /bin/sh -c exit 3");

    // Docker matches these actions without their command.
    let until = now_precise();
    let args = ["events", "--since", &since, "--until", &until];
    let shown = |filter: &str| {
        let args = [&args[..], &["--filter", filter]].concat();
        service.run(&args).lines().count()
    };
    assert_eq!(shown("event=exec_create"), 3);
    assert_eq!(shown("event=exec_start"), 2);
    assert_eq!(shown("event=exec_die"), 2);
    assert_eq!(shown("event=exec"), 0);
}

#[test]
fn bocker_events_reads_the_same_history() {
    let service = Service::start();
    service.sample_image();
    let since = now_precise();
    let id = service.shell(
        "cli",
        "exit 0",
        serde_json::json!({"Labels": {"team": "a"}}),
    );
    service.expect("POST", "/containers/cli/start", None, 204);
    service.expect("POST", "/containers/cli/wait", None, 200);
    let until = now_precise();

    let printed = service.run(&["events", "--since", &since, "--until", &until]);
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines.len(), 5, "{printed}");
    // Docker's format: time, type, action, ID, then sorted attributes.
    let first: Vec<&str> = lines[0].splitn(5, ' ').collect();
    assert!(
        first[0].ends_with('Z') && first[0].contains('T'),
        "{printed}"
    );
    assert_eq!(first[1..4], ["container", "create", id.as_str()]);
    assert_eq!(first[4], "(image=sample:local, name=cli, team=a)");
    // Docker connects a container to the network `none` too.
    assert!(lines[1].contains(" network connect "), "{printed}");
    assert!(lines[1].contains("name=none, type=null"), "{printed}");
    assert!(lines[3].contains(" network disconnect "), "{printed}");
    assert!(lines[4].contains(" container die "), "{printed}");
    assert!(lines[4].contains("exitCode=0"), "{printed}");

    let json = service.run(&[
        "events",
        "--since",
        &since,
        "--until",
        &until,
        "--filter",
        "event=start",
        "--format",
        "json",
    ]);
    let events = json_lines(json.as_bytes());
    assert_eq!(events.len(), 1, "{json}");
    assert_eq!(events[0]["Action"], "start");
    assert_eq!(events[0]["Actor"]["ID"], id.as_str());
    let template = service.run(&[
        "system",
        "events",
        "--since",
        &since,
        "--until",
        &until,
        "--format",
        "{{.Type}} {{.Action}} {{.Actor.Attributes.name}}",
    ]);
    assert_eq!(
        template.lines().collect::<Vec<_>>(),
        [
            "container create cli",
            "network connect none",
            "container start cli",
            "network disconnect none",
            "container die cli"
        ]
    );

    // Without until, it follows new events.
    let mut follow = service
        .bocker()
        .args([
            "events",
            "--filter",
            "container=later",
            "--format",
            "{{.Action}}",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(500));
    service.shell("later", "exit 0", serde_json::json!({}));
    let mut stdout = follow.stdout.take().unwrap();
    let mut line = Vec::new();
    let mut byte = [0];
    while !line.ends_with(b"\n") {
        assert_eq!(stdout.read(&mut byte).unwrap(), 1, "{}", text(&line));
        line.push(byte[0]);
    }
    follow.kill().unwrap();
    follow.wait().unwrap();
    assert_eq!(text(&line), "create\n");

    let bad = service
        .bocker()
        .args(["events", "--filter", "colour=red"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(
        text(&bad.stderr).contains("colour"),
        "{}",
        text(&bad.stderr)
    );
}

#[test]
fn detach_keys_end_attach_without_a_terminal() {
    let service = Service::start();
    service.sample_image();
    service.shell(
        "keep",
        "exec cat",
        serde_json::json!({"OpenStdin": true, "AttachStdin": true}),
    );
    service.expect("POST", "/containers/keep/start", None, 204);
    let (mut attached, status) = service.hijack(
        "POST",
        "/containers/keep/attach?stream=1&stdin=1&stdout=1",
        None,
    );
    assert_eq!(status, 101);
    attached.write_all(b"hi\n").unwrap();
    thread::sleep(Duration::from_millis(300));
    // Ctrl+P, Ctrl+Q: Docker's default detach keys, on any attached input.
    attached.write_all(&[0x10, 0x11]).unwrap();
    attached
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    assert_eq!(demux(&read_all(attached)).0, "hi\n");
    assert_eq!(service.container_status("keep"), "running");

    // Custom keys, and a lone first key that passes through.
    let (mut attached, _) = service.hijack(
        "POST",
        "/containers/keep/attach?stream=1&stdin=1&stdout=1&detachKeys=ctrl-a,x",
        None,
    );
    attached.write_all(b"\x01y\n").unwrap();
    thread::sleep(Duration::from_millis(300));
    attached.write_all(b"\x01x").unwrap();
    attached
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    assert_eq!(demux(&read_all(attached)).0, "\x01y\n");
    assert_eq!(service.container_status("keep"), "running");
    service.expect("POST", "/containers/keep/kill", None, 204);
    // Nothing of it is left: neither the workload nor its monitor.
    let ended = service.expect("POST", "/containers/keep/wait", None, 200);
    assert_eq!(ended["StatusCode"], 137);
    let store = service.home.to_str().unwrap().as_bytes();
    let left = || {
        fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name() != *service.child.id().to_string())
            .filter_map(|entry| fs::read(entry.path().join("environ")).ok())
            .any(|environment| environment.windows(store.len()).any(|part| part == store))
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while left() {
        assert!(Instant::now() < deadline, "the monitor still runs");
        thread::sleep(Duration::from_millis(20));
    }
}

impl Service {
    /// Sends raw bytes as a request body.
    fn send_bytes(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\
             Content-Type: application/x-tar\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        Response::parse(&raw)
    }
}

impl Service {
    /// Sends a body in chunks of `chunk` bytes.
    fn send_chunked(&self, method: &str, path: &str, body: &[u8], chunk: usize) -> Response {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\
             Content-Type: application/x-tar\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
        .unwrap();
        for part in body.chunks(chunk) {
            write!(stream, "{:x}\r\n", part.len()).unwrap();
            stream.write_all(part).unwrap();
            stream.write_all(b"\r\n").unwrap();
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        Response::parse(&raw)
    }
}

/// The names of the entries in a tar archive.
fn tar_entries(bytes: &[u8]) -> Vec<String> {
    tar::Archive::new(bytes)
        .entries()
        .unwrap()
        .map(|entry| entry.unwrap().path().unwrap().display().to_string())
        .collect()
}

/// The `manifest.json` of a Docker image archive.
fn archive_manifest(bytes: &[u8]) -> Value {
    let mut archive = tar::Archive::new(bytes);
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        if entry.path().unwrap().to_str() == Some("manifest.json") {
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            return serde_json::from_str(&text).unwrap();
        }
    }
    panic!("no manifest.json in {:?}", tar_entries(bytes));
}

#[test]
fn saves_and_loads_images() {
    let service = Service::start();
    let id = service.sample_image();
    let saved = service.request("GET", "/images/sample:local/get");
    assert_eq!(saved.status, 200, "{}", text(&saved.body));
    assert_eq!(saved.header("content-type"), Some("application/x-tar"));
    let manifest = archive_manifest(&saved.body);
    assert_eq!(manifest[0]["RepoTags"], serde_json::json!(["sample:local"]));
    let both = service.request("GET", "/images/get?names=sample:local&names=sample:local");
    assert_eq!(both.status, 200);
    assert_eq!(archive_manifest(&both.body).as_array().unwrap().len(), 1);
    service.missing("/images/missing:1/get", "No such image: missing:1");
    service.missing(
        "/images/get?names=sample:local&names=missing:1",
        "No such image: missing:1",
    );

    service.expect("DELETE", "/images/sample:local", None, 200);
    service.missing("/images/sample:local/json", "No such image: sample:local");
    let loaded = service.send_bytes("POST", "/images/load", &saved.body);
    assert_eq!(loaded.status, 200, "{}", text(&loaded.body));
    assert_eq!(loaded.header("content-type"), Some("application/json"));
    assert_eq!(
        json_lines(&loaded.body),
        [serde_json::json!({"stream": "Loaded image: sample:local\n"})]
    );
    assert_eq!(service.get("/images/sample:local/json")["Id"], id.as_str());
    let quiet = service.send_bytes("POST", "/images/load?quiet=1", &saved.body);
    assert_eq!(quiet.status, 200, "{}", text(&quiet.body));
    let bad = service.send_bytes("POST", "/images/load", b"not a tar");
    assert_eq!(bad.status, 400, "{}", text(&bad.body));

    let Some(docker) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    drop(docker);
    let archive = service.temp.path().join("saved.tar");
    let docker = |args: &[&str]| {
        let output = service.docker().unwrap().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "docker {args:?}: {}",
            text(&output.stderr)
        );
        text(&output.stdout)
    };
    docker(&["save", "-o", archive.to_str().unwrap(), "sample:local"]);
    assert_eq!(
        archive_manifest(&fs::read(&archive).unwrap())[0]["RepoTags"][0],
        "sample:local"
    );
    docker(&["rmi", "sample:local"]);
    let printed = docker(&["load", "-i", archive.to_str().unwrap()]);
    assert!(printed.contains("Loaded image: sample:local"), "{printed}");
    assert_eq!(service.get("/images/sample:local/json")["Id"], id.as_str());
}

#[test]
fn streams_large_request_bodies() {
    let service = Service::start();
    // Bodies read into memory are capped, as JSON bodies are small.
    let huge = serde_json::json!({
        "Image": "sample:local",
        "Labels": {"big": "x".repeat(17 << 20)},
    });
    let refused = service.send("POST", "/containers/create?name=huge", Some(&huge));
    assert_eq!(refused.status, 413, "{}", text(&refused.body));

    // An archive body is streamed: a layer larger than that cap still loads,
    // sent in chunks.
    let rootfs = service.temp.path().join("big.tar");
    let mut archive = tar::Builder::new(Vec::new());
    let mut state = 1_u32;
    let content: Vec<u8> = (0..(20 << 20))
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        })
        .collect();
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "big.bin", content.as_slice())
        .unwrap();
    fs::write(&rootfs, archive.into_inner().unwrap()).unwrap();
    let id = service.run(&["import", rootfs.to_str().unwrap(), "big:1"]);
    let saved = service.request("GET", "/images/big:1/get");
    assert_eq!(saved.status, 200);
    assert!(saved.body.len() > 20 << 20);
    service.expect("DELETE", "/images/big:1", None, 200);
    let loaded = service.send_chunked("POST", "/images/load", &saved.body, 1 << 20);
    assert_eq!(loaded.status, 200, "{}", text(&loaded.body));
    assert_eq!(service.get("/images/big:1/json")["Id"], id.as_str());
    // A streamed import takes chunks too.
    let tar = fs::read(&rootfs).unwrap();
    let imported = service.send_chunked("POST", "/images/create?fromSrc=-&repo=again", &tar, 65536);
    assert_eq!(imported.status, 200, "{}", text(&imported.body));
}

/// A build context as a tar archive: a Dockerfile, a program, an ignored
/// file, and a second Dockerfile in a subdirectory.
fn build_context() -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut add = |path: &str, body: &str| {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, path, body.as_bytes())
            .unwrap();
    };
    add(
        "Dockerfile",
        "FROM scratch\nWORKDIR /app\nCOPY . .\nENV EXAMPLE=one\nCMD [\"/app/program\"]\n",
    );
    add("build/Other.dockerfile", "FROM scratch\nLABEL kind=other\n");
    add(".dockerignore", "private\n");
    add("program", "executable fixture");
    add("private", "excluded");
    archive.into_inner().unwrap()
}

/// The file names in an image's layers, from its saved archive.
fn layer_files(archive: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut outer = tar::Archive::new(archive);
    for entry in outer.entries().unwrap() {
        let mut entry = entry.unwrap();
        if entry
            .path()
            .unwrap()
            .to_string_lossy()
            .ends_with("layer.tar")
        {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            names.extend(tar_entries(&bytes));
        }
    }
    names
}

fn streams(lines: &[Value]) -> String {
    lines.iter().filter_map(|l| l["stream"].as_str()).collect()
}

/// A streamed body the handler refuses before reading is still read and
/// discarded, so the client can finish sending and read the refusal.
#[test]
fn refuses_streamed_bodies_without_resetting() {
    let service = Service::start();
    let body = vec![0; 8 << 20];
    for path in [
        "/build?t=x&buildargs=not-json",
        "/build?t=x&dockerfile=../outside",
        "/images/load",
    ] {
        let refused = service.send_bytes("POST", path, &body);
        assert_eq!(refused.status, 400, "{path}");
    }
}

/// A build context holding only `dockerfile`.
fn dockerfile_context(dockerfile: &str) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(dockerfile.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "Dockerfile", dockerfile.as_bytes())
        .unwrap();
    archive.into_inner().unwrap()
}

/// `RUN` sees declared build arguments and the predefined proxy ones, as
/// in Docker, but not undeclared ones, and none of them stay in the image.
#[test]
fn builds_with_build_arguments() {
    let service = Service::start();
    let out = service.temp.path().join("run-output");
    let context = dockerfile_context(
        "FROM scratch\nARG OUT\nARG WHO=default\nENV FIXED=env\n\
         RUN echo \"$WHO $FIXED $HTTP_PROXY ${IGNORED:--}\" > \"$OUT\"\n",
    );
    let args = serde_json::json!({
        "OUT": out.to_str().unwrap(),
        "WHO": "api",
        "HTTP_PROXY": "http://proxy",
        "IGNORED": "x",
    });
    let built = service.send_bytes(
        "POST",
        &format!("/build?t=args:1&buildargs={}", encode(&args.to_string())),
        &context,
    );
    assert_eq!(built.status, 200, "{}", text(&built.body));
    let lines = json_lines(&built.body);
    assert!(
        lines.iter().all(|l| l["errorDetail"].is_null()),
        "{lines:?}"
    );
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        "api env http://proxy -\n"
    );
    let env = service.get("/images/args:1/json")["Config"]["Env"].clone();
    assert!(
        !env.to_string().contains("api") && !env.to_string().contains("proxy"),
        "{env}"
    );

    let Some(_) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let directory = service.temp.path().join("args-context");
    tar::Archive::new(context.as_slice())
        .unpack(&directory)
        .unwrap();
    let output = service
        .docker()
        .unwrap()
        .env("DOCKER_BUILDKIT", "0")
        .args([
            "build",
            "-t",
            "cli-args:1",
            "--build-arg",
            "WHO=cli",
            "--build-arg",
        ])
        .arg(format!("OUT={}", out.display()))
        .arg(&directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(fs::read_to_string(&out).unwrap(), "cli env  -\n");
}

/// What `docker build` sends for `--add-host`, `--shm-size`, `--ulimit` and
/// `--pull`.
#[test]
fn builds_check_hosts_limits_and_pull() {
    let service = Service::start();
    let context = dockerfile_context("FROM scratch\nLABEL a=b\n");
    let limits = encode(r#"[{"Name":"nofile","Soft":100,"Hard":200}]"#);
    let query = format!("/build?extrahosts=a:1.2.3.4&shmsize=1048576&pull=1&ulimits={limits}");
    let built = service.send_bytes("POST", &query, &context);
    assert_eq!(built.status, 200, "{}", text(&built.body));
    assert!(streams(&json_lines(&built.body)).contains("Successfully built"));
    let limits = encode(r#"[{"Name":"nofile","Soft":300,"Hard":200}]"#);
    for (query, expected) in [
        ("extrahosts=a:b", "invalid IP address in add-host"),
        ("shmsize=x", "invalid shm size"),
        ("ulimits=x", "invalid ulimits"),
        (&format!("ulimits={limits}"), "ulimit soft limit"),
    ] {
        let refused = service.send_bytes("POST", &format!("/build?{query}"), &context);
        assert_eq!(refused.status, 400, "{query}");
        assert!(text(&refused.body).contains(expected), "{query}");
    }
}

/// Labels, a target stage and builds without a tag, as in Docker.
#[test]
fn builds_with_labels_targets_and_no_tag() {
    let service = Service::start();
    let context =
        dockerfile_context("FROM scratch AS base\nLABEL stage=base\nFROM base\nLABEL stage=last\n");
    let labels = encode(r#"{"extra":"yes","stage":"api"}"#);
    let built = service.send_bytes(
        "POST",
        &format!("/build?t=labelled:1&labels={labels}"),
        &context,
    );
    assert_eq!(built.status, 200, "{}", text(&built.body));
    assert_eq!(
        service.get("/images/labelled:1/json")["Config"]["Labels"],
        serde_json::json!({"extra": "yes", "stage": "api"})
    );

    let before = service.get("/images/json").as_array().unwrap().len();
    let untagged = service.send_bytes("POST", "/build?target=base", &context);
    assert_eq!(untagged.status, 200, "{}", text(&untagged.body));
    let lines = json_lines(&untagged.body);
    let id = lines
        .iter()
        .find_map(|l| l["aux"]["ID"].as_str())
        .unwrap_or_else(|| panic!("no ID in {lines:?}"))
        .to_owned();
    let output = streams(&lines);
    assert!(output.contains("Successfully built"), "{output}");
    assert!(!output.contains("Successfully tagged"), "{output}");
    assert_eq!(
        service.get("/images/json").as_array().unwrap().len(),
        before + 1
    );
    let image = service.get(&format!("/images/{id}/json"));
    assert_eq!(
        image["Config"]["Labels"],
        serde_json::json!({"stage": "base"})
    );
    assert_eq!(image["RepoTags"], serde_json::json!([]));

    let missing = service.send_bytes("POST", "/build?t=x:1&target=missing", &context);
    let lines = json_lines(&missing.body);
    let message = lines.last().unwrap()["errorDetail"]["message"].to_string();
    assert!(
        message.contains("failed to reach build target missing"),
        "{message}"
    );

    let Some(_) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let directory = service.temp.path().join("targets-context");
    tar::Archive::new(context.as_slice())
        .unpack(&directory)
        .unwrap();
    let output = service
        .docker()
        .unwrap()
        .env("DOCKER_BUILDKIT", "0")
        .args(["build", "--target", "base", "--label", "via=cli", "-q"])
        .arg(&directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let id = text(&output.stdout).trim().to_owned();
    assert_eq!(
        service.get(&format!("/images/{id}/json"))["Config"]["Labels"],
        serde_json::json!({"stage": "base", "via": "cli"})
    );
}

#[test]
fn builds_images_from_a_context() {
    let service = Service::start();
    let context = build_context();
    let built = service.send_bytes("POST", "/build?t=built:1&t=built:latest", &context);
    assert_eq!(built.status, 200, "{}", text(&built.body));
    let lines = json_lines(&built.body);
    let output = streams(&lines);
    assert!(output.contains("Step 1/5 : FROM scratch\n"), "{output}");
    assert!(
        output.contains("Step 5/5 : CMD [\"/app/program\"]\n"),
        "{output}"
    );
    let id = lines
        .iter()
        .find_map(|l| l["aux"]["ID"].as_str())
        .unwrap_or_else(|| panic!("no aux ID in {lines:?}"))
        .to_owned();
    let short = &id.trim_start_matches("sha256:")[..12];
    assert!(
        output.contains(&format!("Successfully built {short}\n")),
        "{output}"
    );
    assert!(output.contains("Successfully tagged built:1\n"), "{output}");
    assert!(
        output.contains("Successfully tagged built:latest\n"),
        "{output}"
    );
    let image = service.get("/images/built:1/json");
    assert_eq!(image["Id"], id.as_str());
    assert_eq!(image["Config"]["Cmd"], serde_json::json!(["/app/program"]));
    assert_eq!(image["Config"]["WorkingDir"], "/app");
    assert_eq!(service.get("/images/built:latest/json")["Id"], id.as_str());
    let files = layer_files(&service.request("GET", "/images/built:1/get").body);
    assert!(
        files.iter().any(|f| f.ends_with("app/program")),
        "{files:?}"
    );
    assert!(
        !files.iter().any(|f| f.ends_with("app/private")),
        "{files:?}"
    );

    let other = service.send_bytes(
        "POST",
        "/build?t=other:1&dockerfile=build%2FOther.dockerfile",
        &context,
    );
    assert_eq!(other.status, 200, "{}", text(&other.body));
    assert_eq!(
        service.get("/images/other:1/json")["Config"]["Labels"]["kind"],
        "other"
    );

    // A failing step ends the stream with Docker's error line.
    let mut broken = tar::Builder::new(Vec::new());
    let dockerfile = b"FROM scratch\nBOGUS step\n";
    let mut header = tar::Header::new_gnu();
    header.set_size(dockerfile.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    broken
        .append_data(&mut header, "Dockerfile", &dockerfile[..])
        .unwrap();
    let failed = service.send_bytes("POST", "/build?t=broken:1", &broken.into_inner().unwrap());
    assert_eq!(failed.status, 200, "{}", text(&failed.body));
    let lines = json_lines(&failed.body);
    let message = lines.last().unwrap()["errorDetail"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("no error in {lines:?}"))
        .to_owned();
    assert!(message.contains("BOGUS"), "{message}");

    let Some(_) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let directory = service.temp.path().join("context");
    tar::Archive::new(context.as_slice())
        .unpack(&directory)
        .unwrap();
    let output = service
        .docker()
        .unwrap()
        .env("DOCKER_BUILDKIT", "0")
        .args(["build", "-t", "cli:1"])
        .arg(&directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        text(&output.stdout).contains("Successfully tagged cli:1"),
        "{}",
        text(&output.stdout)
    );
    assert_eq!(
        service.get("/images/cli:1/json")["Config"]["Cmd"],
        serde_json::json!(["/app/program"])
    );
}

#[test]
fn commits_containers() {
    let service = Service::start();
    service.sample_image();
    service.shell("c", "exit 0", serde_json::json!({}));
    let committed = service.expect(
        "POST",
        &format!(
            "/commit?container=c&repo=committed&tag=1&comment=saved&author=me&changes={}",
            encode("ENV MODE=x")
        ),
        None,
        201,
    );
    let id = committed["Id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("sha256:"), "{committed}");
    let image = service.get("/images/committed:1/json");
    assert_eq!(image["Id"], id.as_str());
    assert_eq!(image["Author"], "me");
    assert!(
        image["Config"]["Env"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("MODE=x")),
        "{image}"
    );
    assert_eq!(
        service.get("/images/committed:1/history")[0]["Comment"],
        "saved"
    );
    let missing = service.send("POST", "/commit?container=nope&repo=x", None);
    assert_eq!(missing.status, 404, "{}", text(&missing.body));
    assert_eq!(missing.json()["message"], "No such container: nope");

    let Some(output) = service.docker_output(&["commit", "c", "committed:2"]) else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    assert!(output.trim().starts_with("sha256:"), "{output}");
    service.get("/images/committed:2/json");
}

impl Service {
    /// Runs `docker compose` for a project, or None without the Docker CLI.
    fn compose(&self, file: &Path, args: &[&str]) -> Option<Output> {
        let mut docker = self.docker()?;
        Some(
            docker
                .args(["compose", "-p", "smoke", "-f"])
                .arg(file)
                .args(args)
                .output()
                .unwrap(),
        )
    }
}

fn compose_smoke(network: &str) {
    let service = Service::start();
    service.sample_image();
    let file = service.temp.path().join("compose.yaml");
    fs::write(
        &file,
        format!(
            "services:\n  web:\n    image: sample:local\n    command: [\"serve\"]\n    depends_on: [db]\n{network}  db:\n    image: sample:local\n    command: [\"/bin/sh\", \"-c\", \"echo db ready\"]\n{network}"
        ),
    )
    .unwrap();
    let Some(up) = service.compose(&file, &["up", "-d"]) else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    assert!(up.status.success(), "up: {}", text(&up.stderr));
    let containers = service.get("/containers/json?all=1");
    assert_eq!(containers.as_array().unwrap().len(), 2, "{containers}");
    for container in containers.as_array().unwrap() {
        assert_eq!(
            container["Labels"]["com.docker.compose.project"], "smoke",
            "{container}"
        );
    }
    eventually("web running", || {
        service.container_status("smoke-web-1") == "running"
    });

    let ps = service
        .compose(&file, &["ps", "-a", "--format", "json"])
        .unwrap();
    assert!(ps.status.success(), "ps: {}", text(&ps.stderr));
    let listed = text(&ps.stdout);
    let services: Vec<Value> = listed
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut names: Vec<&str> = services
        .iter()
        .map(|s| s["Service"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["db", "web"], "{listed}");
    let web = services.iter().find(|s| s["Service"] == "web").unwrap();
    assert_eq!(web["State"], "running", "{listed}");

    eventually("db logs", || {
        let logs = service.compose(&file, &["logs", "db"]).unwrap();
        text(&logs.stdout).contains("db ready")
    });

    let down = service.compose(&file, &["down"]).unwrap();
    assert!(down.status.success(), "down: {}", text(&down.stderr));
    let containers = service.get("/containers/json?all=1");
    assert!(containers.as_array().unwrap().is_empty(), "{containers}");
}

#[test]
fn compose_runs_a_project_without_networks() {
    compose_smoke("    network_mode: none\n");
}

#[test]
fn compose_runs_a_project_on_its_default_network() {
    compose_smoke("");
}

#[test]
fn imports_root_filesystems() {
    let service = Service::start();
    let archive = service.temp.path().join("import.tar");
    rootfs(&archive);
    let tar = std::fs::read(&archive).unwrap();
    let change = encode("CMD [\"/hello.txt\"]");
    let response = service.send_bytes(
        "POST",
        &format!(
            "/images/create?fromSrc=-&repo=imported&tag=1&message=from+api&changes={change}&changes={}",
            encode("ENV GREETING=hi")
        ),
        &tar,
    );
    assert_eq!(response.status, 200, "{}", text(&response.body));
    let lines = json_lines(&response.body);
    let id = lines.last().unwrap()["status"].as_str().unwrap().to_owned();
    assert!(id.starts_with("sha256:"), "{lines:?}");
    let image = service.get("/images/imported:1/json");
    assert_eq!(image["Id"], id.as_str());
    assert_eq!(image["Config"]["Cmd"], serde_json::json!(["/hello.txt"]));
    assert!(
        image["Config"]["Env"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("GREETING=hi")),
        "{image}"
    );
    assert_eq!(
        service.get("/images/imported:1/history")[0]["Comment"],
        "from api"
    );
    let bad = service.send_bytes("POST", "/images/create?fromSrc=-&repo=broken", b"not a tar");
    assert_eq!(bad.status, 400, "{}", text(&bad.body));

    let Some(mut docker) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let imported = docker
        .args(["import", "--change", "CMD [\"/hello.txt\"]"])
        .arg(&archive)
        .arg("cli:1")
        .output()
        .unwrap();
    assert!(imported.status.success(), "{}", text(&imported.stderr));
    assert!(text(&imported.stdout).trim().starts_with("sha256:"));
    assert_eq!(
        service.get("/images/cli:1/json")["Config"]["Cmd"],
        serde_json::json!(["/hello.txt"])
    );
}

impl Service {
    /// Sends a request with extra headers.
    fn send_with(&self, method: &str, path: &str, headers: &[(&str, String)]) -> Response {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n");
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("Content-Length: 0\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        Response::parse(&raw)
    }
}

#[test]
fn logs_in_and_pushes_images() {
    use base64::Engine;
    let service = Service::start();
    // The registry has a user, but this store has no Bocker login for it.
    let registry = Registry::start(&service);
    let id = service.sample_image();
    let auth = |password: &str| {
        serde_json::json!({
            "username": "builder",
            "password": password,
            "serveraddress": registry.authority,
        })
    };
    let ok = service.expect("POST", "/auth", Some(auth("secret-password")), 200);
    assert_eq!(ok["Status"], "Login Succeeded");
    let refused = service.send("POST", "/auth", Some(&auth("wrong")));
    assert_eq!(refused.status, 401, "{}", text(&refused.body));
    assert!(
        refused.json()["message"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("unauthorized"),
        "{}",
        text(&refused.body)
    );

    let repository = format!("{}/sample", registry.authority);
    service.expect(
        "POST",
        &format!("/images/sample:local/tag?repo={repository}&tag=1"),
        None,
        201,
    );
    let push = format!("/images/{repository}/push?tag=1");
    // Without the client's login the push fails, after Docker's first line.
    let anonymous = service.send_with("POST", &push, &[]);
    assert_eq!(anonymous.status, 200, "{}", text(&anonymous.body));
    let lines = json_lines(&anonymous.body);
    assert_eq!(
        lines[0]["status"],
        format!("The push refers to repository [{repository}]")
    );
    assert!(
        lines.last().unwrap()["errorDetail"]["message"].is_string(),
        "{lines:?}"
    );

    let header =
        base64::engine::general_purpose::URL_SAFE.encode(auth("secret-password").to_string());
    let pushed = service.send_with("POST", &push, &[("X-Registry-Auth", header.clone())]);
    assert_eq!(pushed.status, 200, "{}", text(&pushed.body));
    let lines = json_lines(&pushed.body);
    let statuses: Vec<&str> = lines.iter().filter_map(|l| l["status"].as_str()).collect();
    assert_eq!(
        statuses[0],
        format!("The push refers to repository [{repository}]")
    );
    let layer = lines
        .iter()
        .find(|l| l["status"] == "Pushed")
        .unwrap_or_else(|| panic!("no Pushed in {lines:?}"));
    assert_eq!(layer["id"].as_str().unwrap().len(), 12, "{layer}");
    assert!(statuses.contains(&"Preparing"), "{statuses:?}");
    let aux = &lines.last().unwrap()["aux"];
    let digest = aux["Digest"].as_str().unwrap().to_owned();
    assert!(digest.starts_with("sha256:"), "{lines:?}");
    assert_eq!(aux["Tag"], "1");
    assert!(aux["Size"].as_u64().unwrap() > 0);
    assert!(
        statuses.contains(&format!("1: digest: {digest} size: {}", aux["Size"]).as_str()),
        "{statuses:?}"
    );
    let image = service.get(&format!("/images/{repository}:1/json"));
    assert_eq!(image["Id"], id.as_str());
    assert!(
        image["RepoDigests"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(format!("{repository}@{digest}"))),
        "{image}"
    );
    let again = service.send_with("POST", &push, &[("X-Registry-Auth", header)]);
    let lines = json_lines(&again.body);
    assert!(
        lines.iter().any(|l| l["status"] == "Layer already exists"),
        "{lines:?}"
    );
    let missing = service.send_with(
        "POST",
        &format!("/images/{}/missing/push?tag=1", registry.authority),
        &[],
    );
    assert_eq!(missing.status, 404, "{}", text(&missing.body));
    assert_eq!(
        missing.json()["message"],
        format!(
            "An image does not exist locally with the tag: {}/missing",
            registry.authority
        )
    );

    let Some(_) = service.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    let docker = |args: &[&str], input: &str| {
        let mut child = service
            .docker()
            .unwrap()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let login = [
        "login",
        "-u",
        "builder",
        "--password-stdin",
        registry.authority.as_str(),
    ];
    let wrong = docker(&login, "wrong\n");
    assert!(!wrong.status.success(), "{}", text(&wrong.stdout));
    let login = docker(&login, "secret-password\n");
    assert!(login.status.success(), "{}", text(&login.stderr));
    assert!(
        text(&login.stdout).contains("Login Succeeded"),
        "{}",
        text(&login.stdout)
    );
    let second = format!("{repository}:2");
    let tagged = docker(&["tag", "sample:local", &second], "");
    assert!(tagged.status.success(), "{}", text(&tagged.stderr));
    let pushed = docker(&["push", &second], "");
    assert!(pushed.status.success(), "{}", text(&pushed.stderr));
    assert!(
        text(&pushed.stdout).contains("2: digest: sha256:"),
        "{}",
        text(&pushed.stdout)
    );

    // Without a tag (`docker push --all-tags`), every local tag of the
    // repository is pushed, in order, each with its own digest record.
    let third = format!("{repository}:3");
    assert!(
        docker(&["tag", "sample:local", &third], "")
            .status
            .success()
    );
    let header =
        base64::engine::general_purpose::URL_SAFE.encode(auth("secret-password").to_string());
    let all = service.send_with(
        "POST",
        &format!("/images/{repository}/push"),
        &[("X-Registry-Auth", header)],
    );
    assert_eq!(all.status, 200, "{}", text(&all.body));
    let lines = json_lines(&all.body);
    let tags: Vec<&str> = lines
        .iter()
        .filter_map(|l| l["aux"]["Tag"].as_str())
        .collect();
    assert_eq!(tags, ["1", "2", "3"], "{lines:?}");
    let pushed = docker(&["push", "--all-tags", &repository], "");
    assert!(pushed.status.success(), "{}", text(&pushed.stderr));
    for tag in ["1", "2", "3"] {
        assert!(
            text(&pushed.stdout).contains(&format!("{tag}: digest: sha256:")),
            "{}",
            text(&pushed.stdout)
        );
    }
}

#[test]
fn pulls_report_layers_and_use_the_clients_credentials() {
    use base64::Engine;
    let source = Service::start();
    let registry = Registry::start(&source);
    registry.login(&source);
    source.sample_image();
    let repository = format!("{}/sample", registry.authority);
    let reference = format!("{repository}:1");
    source.run(&["tag", "sample:local", &reference]);
    source.run(&["push", "--insecure-registry", &reference]);

    // The consumer has no Bocker login for the registry.
    let consumer = Service::start();
    let path = format!("/images/create?fromImage={repository}&tag=1");
    let refused = consumer.send_with("POST", &path, &[]);
    assert!(refused.status >= 400, "{}", text(&refused.body));

    let auth = serde_json::json!({
        "username": "builder",
        "password": "secret-password",
        "serveraddress": registry.authority,
    });
    let header = base64::engine::general_purpose::URL_SAFE.encode(auth.to_string());
    let pulled = consumer.send_with("POST", &path, &[("X-Registry-Auth", header)]);
    assert_eq!(pulled.status, 200, "{}", text(&pulled.body));
    let lines = json_lines(&pulled.body);
    let position = |status: &str| {
        lines
            .iter()
            .position(|l| l["status"] == status)
            .unwrap_or_else(|| panic!("no {status:?} in {lines:?}"))
    };
    let layer = lines[position("Pulling fs layer")]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(layer.len(), 12, "{layer}");
    let downloading = &lines[position("Downloading")];
    assert_eq!(downloading["id"], layer.as_str());
    assert!(downloading["progressDetail"]["total"].as_u64().unwrap() > 0);
    assert!(downloading["progressDetail"]["current"].as_u64().unwrap() > 0);
    assert!(position("Pulling from sample") < position("Pulling fs layer"));
    assert!(position("Pulling fs layer") < position("Download complete"));
    assert!(position("Download complete") < position("Pull complete"));
    assert_eq!(lines[position("Pull complete")]["id"], layer.as_str());
    assert!(position("Pull complete") < lines.len() - 2);
    assert_eq!(
        lines.last().unwrap()["status"],
        format!("Status: Downloaded newer image for {reference}")
    );

    // The Docker CLI sends the login from its own configuration.
    let Some(mut docker) = consumer.docker() else {
        eprintln!("skipping the docker CLI: not installed");
        return;
    };
    consumer.run(&["rmi", &reference]);
    let config = consumer.temp.path().join("docker-config");
    std::fs::create_dir_all(&config).unwrap();
    let basic = base64::engine::general_purpose::STANDARD.encode("builder:secret-password");
    std::fs::write(
        config.join("config.json"),
        serde_json::json!({"auths": {registry.authority.clone(): {"auth": basic}}}).to_string(),
    )
    .unwrap();
    let pulled = docker.args(["pull", &reference]).output().unwrap();
    assert!(pulled.status.success(), "{}", text(&pulled.stderr));
    assert!(
        text(&pulled.stdout).contains("Pull complete"),
        "{}",
        text(&pulled.stdout)
    );
}

/// Cache mounts show in `/system/df` and go with `/build/prune`, which
/// `docker system df` and `docker system prune` use.
#[test]
fn builds_reuse_cached_steps_unless_nocache() {
    let service = Service::start();
    let context = dockerfile_context("FROM scratch\nCOPY Dockerfile /d\nWORKDIR /w\n");
    let build = |query: &str| {
        let built = service.send_bytes("POST", &format!("/build?t=again:1{query}"), &context);
        assert_eq!(built.status, 200, "{}", text(&built.body));
        text(&built.body)
    };
    let first = build("");
    assert!(!first.contains("Using cache"), "{first}");
    let again = build("");
    assert_eq!(
        again.matches(r#"{"stream":" ---> Using cache\n"}"#).count(),
        2,
        "{again}"
    );
    let id = |output: &str| {
        let start = output.find("sha256:").unwrap();
        output[start..start + 71].to_owned()
    };
    assert_eq!(id(&first), id(&again));
    let fresh = build("&nocache=1");
    assert!(!fresh.contains("Using cache"), "{fresh}");
}

#[test]
fn reports_and_prunes_the_build_cache() {
    let service = Service::start();
    let context = dockerfile_context(
        "FROM scratch\nRUN --mount=type=cache,target=/cache true\n\
         RUN --mount=type=cache,id=second,target=/cache true\n",
    );
    let built = service.send_bytes("POST", "/build?t=cached:1", &context);
    assert_eq!(built.status, 200, "{}", text(&built.body));
    let df = service.get("/system/df");
    let (caches, layers): (Vec<&Value>, Vec<&Value>) = df["BuildCache"]
        .as_array()
        .unwrap()
        .iter()
        .partition(|cache| cache["Type"] == "exec.cachemount");
    // Each cache mount, and the files each step changed.
    assert_eq!((caches.len(), layers.len()), (2, 2), "{df}");
    for layer in layers {
        assert_eq!(layer["Type"], "regular");
        assert!(
            layer["Description"]
                .as_str()
                .unwrap()
                .starts_with("RUN --mount=type=cache"),
            "{layer}"
        );
        assert!(layer["ID"].as_str().unwrap().len() == 25, "{layer}");
        assert!(layer["Size"].is_u64(), "{layer}");
    }
    for cache in caches {
        assert_eq!(cache["InUse"], false);
        assert_eq!(cache["Shared"], false);
        assert_eq!(cache["UsageCount"], 1);
        assert!(cache["ID"].as_str().unwrap().len() == 25, "{cache}");
        assert!(
            cache["CreatedAt"].as_str().unwrap().ends_with('Z'),
            "{cache}"
        );
        assert!(cache["LastUsedAt"].as_str().is_some(), "{cache}");
        assert!(cache["Size"].is_u64(), "{cache}");
        assert!(
            cache["Description"]
                .as_str()
                .unwrap()
                .starts_with("cached mount /cache"),
            "{cache}"
        );
    }
    if let Some(summary) = service.docker_output(&["system", "df"]) {
        let row = summary
            .lines()
            .find(|l| l.starts_with("Build Cache"))
            .unwrap();
        assert!(row.split_whitespace().nth(2) == Some("4"), "{summary}");
    }
    let refused = service.request("POST", "/build/prune?reserved-space=1000");
    assert_eq!(refused.status, 400, "{}", text(&refused.body));
    let filters = encode(r#"{"until":{"1h":true}}"#);
    let none: Value = serde_json::from_slice(
        &service
            .request("POST", &format!("/build/prune?filters={filters}"))
            .body,
    )
    .unwrap();
    assert_eq!(none["CachesDeleted"], serde_json::json!([]), "{none}");
    assert_eq!(none["SpaceReclaimed"], 0);
    match service.docker() {
        Some(mut docker) => {
            let output = docker.args(["system", "prune", "-f"]).output().unwrap();
            assert!(output.status.success(), "{}", text(&output.stderr));
            assert!(
                text(&output.stdout).contains("Deleted build cache objects"),
                "{}",
                text(&output.stdout)
            );
        }
        None => {
            let pruned = service.request("POST", "/build/prune?all=1");
            assert_eq!(pruned.status, 200);
            let pruned: Value = serde_json::from_slice(&pruned.body).unwrap();
            assert_eq!(
                pruned["CachesDeleted"].as_array().unwrap().len(),
                4,
                "{pruned}"
            );
        }
    }
    assert_eq!(
        service.get("/system/df")["BuildCache"],
        serde_json::json!([])
    );
}

#[test]
fn container_create_makes_volumes_with_driver_options() {
    let service = Service::start();
    service.sample_image();
    let folder = service.temp.path().join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    let device = folder.display().to_string();
    let mount = |source: &str, options: serde_json::Value| {
        serde_json::json!({
            "Image": "sample:local",
            "Cmd": ["/hello.txt"],
            "HostConfig": {"Mounts": [{
                "Type": "volume", "Source": source, "Target": "/data",
                "VolumeOptions": {"NoCopy": true, "DriverConfig": {"Name": "local", "Options": options}}
            }]}
        })
    };
    service.expect(
        "POST",
        "/containers/create?name=withopts",
        Some(mount(
            "fromapi",
            serde_json::json!({"type": "none", "o": "bind", "device": device}),
        )),
        201,
    );
    let volume = service.get("/volumes/fromapi");
    assert_eq!(
        volume["Options"],
        serde_json::json!({"type": "none", "o": "bind", "device": device})
    );
    let container = service.get("/containers/withopts/json");
    assert_eq!(container["Mounts"][0]["Source"], device.as_str());
    let refused = service.expect(
        "POST",
        "/containers/create",
        Some(mount("other", serde_json::json!({"type": "nfs"}))),
        400,
    );
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("only host-folder volumes are supported"),
        "{refused}"
    );
    let refused = service.expect(
        "POST",
        "/containers/create",
        Some(mount(
            "other",
            serde_json::json!({"type": "none", "o": "bind,rbind", "device": device}),
        )),
        400,
    );
    assert_eq!(
        refused["message"],
        "volume option o=\"bind,rbind\" has a comma, which a --mount field can't carry"
    );
}

// `bocker version`, `info`, `system df` and `system prune`, which print what
// the docker CLI prints for the same store.

impl Service {
    /// Runs bocker and returns its exit status, stdout and stderr.
    fn outcome(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.bocker().args(args).output().unwrap();
        (
            output.status.code().unwrap(),
            text(&output.stdout),
            text(&output.stderr),
        )
    }

    /// Runs bocker with an answer for its prompt and returns its stdout.
    fn answered(&self, args: &[&str], answer: &[u8]) -> String {
        let mut child = self
            .bocker()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(answer).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        text(&output.stdout)
    }

    /// Two images that share a layer (one of them unused and one untagged
    /// copy), a running and two created containers, volumes, a network and a
    /// build cache mount.
    fn busy_store(&self) {
        self.sample_image();
        self.run(&[
            "create",
            "--name",
            "web",
            "sample:local",
            "/hello.txt",
            "now",
        ]);
        self.run(&[
            "create",
            "--name",
            "idle",
            "-v",
            "data:/data",
            "sample:local",
            "/x",
        ]);
        self.run(&["start", "web"]);
        fs::write(self.home.join("volumes/data/_data/file"), [0; 1_234_567]).unwrap();
        fs::write(self.home.join("containers/idle/rootfs/new"), [0; 2000]).unwrap();
        self.run(&["commit", "idle", "derived:1"]);
        self.run(&[
            "create",
            "--name",
            "anonymous",
            "-v",
            "/scratch",
            "sample:local",
            "/x",
        ]);
        self.run(&["volume", "create", "kept"]);
        self.run(&["network", "create", "unused"]);
        let caches = self.home.join("build-cache");
        let name = "ab".repeat(32);
        fs::create_dir_all(caches.join(&name)).unwrap();
        fs::write(caches.join(&name).join("file"), "cached").unwrap();
        fs::write(caches.join(format!("{name}.lock")), "").unwrap();
        fs::write(
            caches.join(format!("{name}.json")),
            r#"{"id":"one","target":"/cache","created_at":"2026-01-01T00:00:00Z",
                "last_used_at":"2026-01-02T00:00:00Z","usage_count":3}"#,
        )
        .unwrap();
    }
}

#[test]
fn version_shows_the_client_and_the_engine() {
    let service = Service::start();
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    assert_eq!(
        service.run(&["version"]),
        format!(
            "Client: Bocker {VERSION}\n Version:           {VERSION}\n OS/Arch:           linux/{arch}\n\n\
             Server: Bocker {VERSION}\n Engine:\n  Version:          {VERSION}\n  \
             API version:      1.50 (minimum version 1.24)\n  OS/Arch:          linux/{arch}\n  \
             Experimental:     false"
        )
    );
    assert_eq!(
        service.run(&[
            "version",
            "-f",
            "{{.Client.Version}} {{.Server.Version}} {{.Server.APIVersion}} {{.Server.Os}}"
        ]),
        format!("{VERSION} {VERSION} 1.50 linux")
    );
    for format in ["json", "{{json .}}"] {
        let document: Value =
            serde_json::from_str(&service.run(&["version", "--format", format])).unwrap();
        assert_eq!(document["Server"], service.get("/version"));
        assert_eq!(document["Client"]["Version"], VERSION);
    }
    // A command that came over the bridge carries the client's version.
    let bridged = service
        .bocker()
        .env("BOCKER_CLIENT_VERSION", "0.1.2 darwin arm64")
        .args([
            "version",
            "-f",
            "{{.Client.Version}} {{.Client.Os}}/{{.Client.Arch}} {{.Server.Version}}",
        ])
        .output()
        .unwrap();
    assert_eq!(
        text(&bridged.stdout).trim(),
        format!("0.1.2 darwin/arm64 {VERSION}")
    );
}

#[test]
fn info_describes_the_engine_and_its_store() {
    let service = Service::start();
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    service.run(&["start", "web"]);
    let (code, info, warnings) = service.outcome(&["info"]);
    assert_eq!(code, 0, "{warnings}");
    for line in [
        "Client: Bocker",
        "Server:",
        " Containers: 1",
        "  Running: 1",
        " Images: 1",
        " Storage Driver: bocker",
        "  Network: bridge host none",
        " Default Runtime: youki",
        "   Profile: builtin",
    ] {
        assert!(info.lines().any(|l| l.starts_with(line)), "{line}: {info}");
    }
    assert!(info.contains(&format!("\n Server Version: {VERSION}\n")));
    let document: Value = serde_json::from_str(&service.run(&["info", "-f", "json"])).unwrap();
    assert_eq!(document["ContainersRunning"], 1);
    assert_eq!(document["ClientInfo"]["Version"], VERSION);
    assert_eq!(
        service.run(&["system", "info", "-f", "{{.Images}} {{.ServerVersion}}"]),
        format!("1 {VERSION}")
    );
    for warning in document["Warnings"].as_array().unwrap() {
        assert!(!info.contains(warning.as_str().unwrap()));
        assert!(warnings.contains(warning.as_str().unwrap()), "{warnings}");
    }
}

#[test]
fn version_and_info_report_bad_templates_as_docker_does() {
    let service = Service::start();
    for command in [&["version"][..], &["info"], &["system", "df"]] {
        let run = |format| service.outcome(&[command, &["--format", format]].concat());
        let (code, out, error) = run("{{.Nope}}");
        assert_eq!((code, out.as_str()), (1, ""), "{command:?}");
        assert!(error.contains("Nope"), "{error}");
        let (code, out, error) = run("{{.Nope");
        assert_eq!((code, out.as_str()), (64, ""), "{command:?}");
        assert!(error.contains("template parsing error"), "{error}");
    }
}

#[test]
fn system_df_counts_used_and_reclaimable_space() {
    let service = Service::start();
    service.busy_store();
    // The derived image shares the used image's 5-byte layer, so only its
    // own 2000 bytes can be reclaimed.
    assert_eq!(
        service.run(&["system", "df"]),
        "TYPE            TOTAL     ACTIVE    SIZE      RECLAIMABLE\n\
         Images          2         1         2.005kB   2kB (99%)\n\
         Containers      3         1         2kB       2kB (100%)\n\
         Local Volumes   3         2         1.235MB   0B (0%)\n\
         Build Cache     1         0         6B        6B"
    );
    assert_eq!(
        service.run(&["system", "df", "--format", "{{.Type}}={{.TotalCount}}"]),
        "Images=2\nContainers=3\nLocal Volumes=3\nBuild Cache=1"
    );
    assert_eq!(
        service.run(&["system", "df", "--format", r"table {{.Type}}\t{{.Active}}"]),
        "TYPE            ACTIVE\nImages          1\nContainers      1\nLocal Volumes   2\nBuild Cache     0"
    );
    let rows: Vec<Value> = service
        .run(&["system", "df", "--format", "json"])
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows[3],
        serde_json::json!({
            "Type": "Build Cache", "TotalCount": "1", "Active": "0",
            "Size": "6B", "Reclaimable": "6B",
        })
    );

    let verbose = service.run(&["system", "df", "-v"]);
    let row = |start: &str| -> Vec<&str> {
        let line = verbose.lines().find(|l| l.starts_with(start));
        line.unwrap_or_else(|| panic!("{start}: {verbose}"))
            .split("  ")
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .collect()
    };
    let derived = row("derived");
    assert_eq!(derived[4..], ["2kB", "5B", "2kB", "0"], "{verbose}");
    let web = service.run(&["ps", "-q"]);
    let web = row(&web);
    assert_eq!(web[1..5], ["sample:local", "\"/hello.txt now\"", "0", "0B"]);
    assert_eq!(web.last(), Some(&"web"));
    assert_eq!(row("data"), ["data", "1", "1.235MB"]);
    assert_eq!(row("kept"), ["kept", "0", "0B"]);
    assert!(verbose.contains("\nBuild cache usage: 6B\n"), "{verbose}");
    assert_eq!(row("abababababab")[1..3], ["exec.cachemount", "6B"]);
    let document: Value =
        serde_json::from_str(&service.run(&["system", "df", "-v", "--format", "json"])).unwrap();
    for (section, count) in [
        ("Images", 2),
        ("Containers", 3),
        ("Volumes", 3),
        ("BuildCache", 1),
    ] {
        assert_eq!(document[section].as_array().unwrap().len(), count);
    }
    assert_eq!(
        service.run(&[
            "system",
            "df",
            "-v",
            "--format",
            "{{range .Volumes}}{{.Links}}{{end}}"
        ]),
        "110"
    );
}

#[test]
fn system_df_matches_the_docker_cli() {
    let service = Service::start();
    if service.docker().is_none() {
        eprintln!("skipped: no docker CLI");
        return;
    }
    let same = |args: &[&str]| {
        let docker = service.docker_output(args).unwrap();
        assert_eq!(service.run(args), docker.trim(), "{args:?}");
    };
    // An empty store, and one where no image shares a layer.
    same(&["system", "df"]);
    service.sample_image();
    service.run(&["create", "--name", "web", "sample:local", "/hello.txt"]);
    service.run(&["volume", "create", "data"]);
    fs::write(service.home.join("volumes/data/_data/file"), [0; 1_234_567]).unwrap();
    same(&["system", "df"]);
    same(&["system", "df", "--format", "json"]);
    same(&["system", "df", "--format", r"table {{.Type}}\t{{.Size}}"]);
    same(&[
        "system",
        "df",
        "-v",
        "--format",
        "{{range .Volumes}}{{.Name}} {{.Size}}{{end}}",
    ]);
}

#[test]
fn system_prune_asks_and_then_removes_unused_data() {
    let service = Service::start();
    service.busy_store();
    let warning = "WARNING! This will remove:\n  - all stopped containers\n  \
        - all networks not used by at least one container\n  - all dangling images\n  \
        - unused build cache\n\nAre you sure you want to continue? [y/N] ";
    for answer in [&b"n\n"[..], b"", b"yes please\n"] {
        assert_eq!(
            service.answered(&["system", "prune"], answer).trim_end(),
            warning.trim_end()
        );
    }
    assert_eq!(service.run(&["ps", "-aq"]).lines().count(), 3);
    let everything = service.answered(
        &["system", "prune", "-a", "--volumes", "--filter", "label=x"],
        b"n\n",
    );
    for line in [
        "  - all anonymous volumes not used by at least one container\n",
        "  - all images without at least one container associated to them\n",
        "  - all build cache\n",
        "  Items to be pruned will be filtered with:\n  - label=x\n",
    ] {
        assert!(everything.contains(line), "{everything}");
    }

    let ids: Vec<String> = ["anonymous", "idle"]
        .iter()
        .map(|name| {
            service.run(&[
                "ps",
                "-aq",
                "--no-trunc",
                "--filter",
                &format!("name={name}"),
            ])
        })
        .collect();
    let pruned = service.answered(&["system", "prune"], b"y\n");
    let (_, pruned) = pruned.split_once("[y/N] ").unwrap();
    assert_eq!(
        pruned,
        format!(
            "Deleted Containers:\n{}\n{}\n\nDeleted Networks:\nunused\n\n\
             Deleted build cache objects:\n{}\n\nTotal reclaimed space: 2.006kB\n",
            ids[0],
            ids[1],
            &"ab".repeat(32)[..25]
        )
    );
    // The tagged image and every volume stay.
    assert_eq!(service.run(&["images", "-q"]).lines().count(), 2);
    assert_eq!(service.run(&["volume", "ls", "-q"]).lines().count(), 3);

    let rest = service.run(&["system", "prune", "-af", "--volumes"]);
    assert!(rest.starts_with("Deleted Volumes:\n"), "{rest}");
    assert!(
        rest.contains("Deleted Images:\nuntagged: derived:1\ndeleted: sha256:"),
        "{rest}"
    );
    // Pruning counts the files it deletes: the layer's tar and records too.
    let (_, total) = rest.split_once("\n\nTotal reclaimed space: ").unwrap();
    assert!(total.ends_with("kB"), "{rest}");
    // Named volumes and what the running container uses stay.
    assert_eq!(service.run(&["volume", "ls", "-q"]), "data\nkept");
    assert_eq!(service.run(&["ps", "--format", "{{.Names}}"]), "web");
    assert_eq!(
        service.run(&["system", "prune", "-af", "--volumes"]),
        "Total reclaimed space: 0B"
    );
}

#[test]
fn system_prune_filters_and_unknown_sizes() {
    let service = Service::start();
    service.busy_store();
    let (code, out, error) =
        service.outcome(&["system", "prune", "-f", "--volumes", "--filter", "until=1h"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        error.contains(r#"the "until" filter is not supported with "--volumes""#),
        "{error}"
    );
    for bad in ["nope=1", "bad", "until=soon"] {
        let (code, out, _) = service.outcome(&["system", "prune", "--filter", bad]);
        assert_eq!((code, out.as_str()), (1, ""), "{bad}");
    }
    // Cache mounts have no labels, so a label filter keeps them.
    service.run(&[
        "create",
        "--name",
        "marked",
        "-l",
        "x=1",
        "sample:local",
        "/x",
    ]);
    let marked = service.run(&["ps", "-aq", "--no-trunc", "--filter", "name=marked"]);
    let pruned = service.run(&["system", "prune", "-af", "--filter", "label=x"]);
    assert_eq!(
        pruned,
        format!("Deleted Containers:\n{marked}\n\nTotal reclaimed space: 0B")
    );
    let old = service.run(&["system", "prune", "-f", "--filter", "until=24h"]);
    assert!(old.starts_with("Deleted build cache objects:"), "{old}");
    assert_eq!(service.run(&["ps", "-aq"]).lines().count(), 3);
    if let Some(docker) = service.docker_output(&["system", "prune", "-f", "--filter", "label=x"]) {
        assert_eq!(docker.trim(), "Total reclaimed space: 0B");
    }

    // Without its image, a container's own size can't be told.
    let index = service.home.join("images.json");
    let mut stored: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    stored["images"] = serde_json::json!({});
    stored["tags"] = serde_json::json!({});
    fs::write(&index, serde_json::to_vec(&stored).unwrap()).unwrap();
    let pruned = service.run(&["system", "prune", "-f"]);
    assert!(
        pruned.ends_with("Total reclaimed space: unknown"),
        "{pruned}"
    );
}

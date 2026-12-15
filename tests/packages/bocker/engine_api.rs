//! The Docker Engine API served by `bocker system service`. Requests go over
//! the Unix socket as raw HTTP, and through the real `docker` CLI when one is
//! installed. No Docker daemon is used.

use std::{
    fs,
    io::{Cursor, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Service {
    child: Child,
    socket: PathBuf,
    home: PathBuf,
    temp: tempfile::TempDir,
}

impl Service {
    fn start() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("store");
        let socket = temp.path().join("run/docker.sock");
        let child = Command::new(BOCKER)
            .args(["system", "service", "--host"])
            .arg(format!("unix://{}", socket.display()))
            .env("BOCKER_HOME", &home)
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
            socket,
            home,
            temp,
        }
    }

    fn bocker(&self) -> Command {
        let mut command = Command::new(BOCKER);
        command
            .env("BOCKER_HOME", &self.home)
            .env_remove("BOCKER_HOST");
        command
    }

    fn request(&self, method: &str, path: &str) -> Response {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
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
    assert_eq!(ping.header("api-version"), Some("1.47"));
    assert_eq!(ping.header("ostype"), Some("linux"));
    assert_eq!(ping.header("docker-experimental"), Some("false"));
    assert_eq!(
        ping.header("server"),
        Some(format!("Bocker/{VERSION} (linux)").as_str())
    );
    let head = service.request("HEAD", "/_ping");
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.header("api-version"), Some("1.47"));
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
        assert_eq!(version["ApiVersion"], "1.47");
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
        "client version 1.99 is too new. Maximum supported API version is 1.47"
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
    assert_eq!(info["CgroupVersion"], "2");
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
        format!("{VERSION}|1.47|linux")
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

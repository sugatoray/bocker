//! `bocker machine`: the managed Linux VM that Bocker on macOS (vfkit) and
//! Windows (WSL2) runs containers in. These tests run the Linux build with
//! `BOCKER_MACHINE_DRIVER` naming a driver, and serve the VM image from a
//! loopback HTTP server.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex},
    thread,
};

use sha2::{Digest, Sha256};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

/// The `bocker` that runs on the user's computer: the client-only build
/// (as on macOS and Windows) when `BOCKER_CLIENT_BINARY` names one, else this
/// one. The stand-in guests always run this full build.
fn client_bocker() -> String {
    std::env::var("BOCKER_CLIENT_BINARY").unwrap_or_else(|_| BOCKER.to_owned())
}
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_arch = "x86_64")]
const ARCH: (&str, &str, &str) = ("x64", "linux/amd64", "vmlinuz");
#[cfg(target_arch = "aarch64")]
const ARCH: (&str, &str, &str) = ("arm64", "linux/arm64", "Image");

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Release assets by name, served over loopback HTTP; records each request.
struct Release {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Release {
    fn serve(assets: BTreeMap<String, Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/releases/", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let target = line.split(' ').nth(1).unwrap_or("").to_owned();
                let name = target.strip_prefix("/releases/").unwrap_or("").to_owned();
                log.lock().unwrap().push(name.clone());
                match assets.get(&name) {
                    Some(body) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(body);
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

/// A small stand-in VM image for this machine's architecture.
struct Guest {
    files: BTreeMap<&'static str, Vec<u8>>,
    manifest: Vec<u8>,
}

impl Guest {
    fn new(version: &str, platform: &str) -> Self {
        let files: BTreeMap<&'static str, Vec<u8>> = [
            (ARCH.2, b"kernel bytes".to_vec()),
            ("initramfs.gz", b"initramfs bytes".to_vec()),
            ("rootfs.tar.gz", b"rootfs bytes".to_vec()),
        ]
        .into_iter()
        .collect();
        let listed: serde_json::Map<String, serde_json::Value> = files
            .iter()
            .map(|(name, body)| {
                (
                    name.to_string(),
                    serde_json::json!({"sha256": sha256(body), "size": body.len()}),
                )
            })
            .collect();
        let manifest = serde_json::to_vec_pretty(&serde_json::json!({
            "bocker": version,
            "platform": platform,
            "kernel": "6.12.121-0-virt",
            "alpine": "3.22",
            "files": listed,
        }))
        .unwrap();
        Self { files, manifest }
    }

    fn current() -> Self {
        Self::new(VERSION, ARCH.1)
    }

    fn pin(&self) -> String {
        sha256(&self.manifest)
    }

    fn assets(&self) -> BTreeMap<String, Vec<u8>> {
        let mut assets: BTreeMap<String, Vec<u8>> = self
            .files
            .iter()
            .map(|(name, body)| (asset(name), body.clone()))
            .collect();
        assets.insert(asset("manifest.json"), self.manifest.clone());
        assets
    }
}

fn asset(name: &str) -> String {
    format!("bocker-vm-linux-{}-{name}", ARCH.0)
}

fn cache(home: &Path) -> PathBuf {
    home.join("machine/guest")
        .join(format!("{VERSION}-linux-{}", ARCH.0))
}

fn machine(home: &Path, driver: Option<&str>, release: &Release, pin: Option<&str>) -> Command {
    let mut command = bocker(home, driver, release, pin);
    command.arg("machine");
    command
}

/// `bocker` with no arguments yet, set up for the machine at `home`.
fn bocker(home: &Path, driver: Option<&str>, release: &Release, pin: Option<&str>) -> Command {
    let mut command = Command::new(client_bocker());
    command
        .env_remove("BOCKER_HOST")
        .env_remove("BOCKER_SHARES")
        .env_remove("BOCKER_VM_IMAGE_SHA256")
        .env_remove("BOCKER_MACHINE_DRIVER")
        .env_remove("BOCKER_VM_IMAGE_SOURCE_TYPE")
        .env_remove("BOCKER_VM_IMAGE_PACKAGE_PATH")
        .env("BOCKER_HOME", home)
        .env("BOCKER_VM_IMAGE_URL", &release.url)
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    if let Some(driver) = driver {
        command.env("BOCKER_MACHINE_DRIVER", driver);
    }
    if let Some(pin) = pin {
        command.env("BOCKER_VM_IMAGE_SHA256", pin);
    }
    command
}

fn fails_with(output: &Output, message: &str) {
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains(message),
        "expected {message:?} in {}",
        text(&output.stderr)
    );
}

#[test]
fn fetch_downloads_and_checks_the_vfkit_files() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let directory = cache(temp.path());
    assert!(
        text(&output.stdout).contains(&format!("{}", directory.display())),
        "{}",
        text(&output.stdout)
    );
    assert_eq!(fs::read(directory.join(ARCH.2)).unwrap(), b"kernel bytes");
    assert_eq!(
        fs::read(directory.join("initramfs.gz")).unwrap(),
        b"initramfs bytes"
    );
    assert_eq!(
        fs::read(directory.join("manifest.json")).unwrap(),
        guest.manifest
    );
    // vfkit boots the kernel and initramfs; the WSL root filesystem isn't needed.
    assert!(!directory.join("rootfs.tar.gz").exists());
    let mut requests = release.requests();
    requests.sort();
    let mut expected = vec![asset("initramfs.gz"), asset("manifest.json"), asset(ARCH.2)];
    expected.sort();
    assert_eq!(requests, expected);

    // A second fetch checks the cached files and downloads nothing.
    let again = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(release.requests().len(), 3);

    // A damaged cached file is downloaded again.
    fs::write(directory.join("initramfs.gz"), b"damaged").unwrap();
    let repaired = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    assert!(repaired.status.success(), "{}", text(&repaired.stderr));
    assert_eq!(
        fs::read(directory.join("initramfs.gz")).unwrap(),
        b"initramfs bytes"
    );
    assert_eq!(release.requests().last().unwrap(), &asset("initramfs.gz"));
}

#[test]
fn fetch_for_wsl_downloads_the_root_filesystem() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let output = machine(temp.path(), Some("wsl"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let directory = cache(temp.path());
    assert_eq!(
        fs::read(directory.join("rootfs.tar.gz")).unwrap(),
        b"rootfs bytes"
    );
    assert!(!directory.join(ARCH.2).exists());
    assert!(!directory.join("initramfs.gz").exists());
}

/// An installed @bocker/vm-<platform> package holding the
/// guest's manifest and the files a driver boots from.
fn vm_package(parent: &Path, guest: &Guest, files: &[&str]) -> PathBuf {
    let os = if files.contains(&"rootfs.tar.gz") {
        "win32"
    } else {
        "darwin"
    };
    let package = parent.join(format!("node_modules/@bocker/vm-{os}-{}", ARCH.0));
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("manifest.json"), &guest.manifest).unwrap();
    for file in files {
        fs::write(package.join(file), &guest.files[file]).unwrap();
    }
    package
}

fn from_npm(command: &mut Command, package: Option<&Path>) {
    command.env("BOCKER_VM_IMAGE_SOURCE_TYPE", "npm");
    if let Some(package) = package {
        command.env("BOCKER_VM_IMAGE_PACKAGE_PATH", package);
    }
}

#[test]
fn fetch_from_npm_copies_the_installed_vm_package_without_downloading() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let package = vm_package(temp.path(), &guest, &[ARCH.2, "initramfs.gz"]);
    let home = temp.path().join("bocker");
    let mut command = machine(&home, Some("vfkit"), &release, Some(&guest.pin()));
    from_npm(&mut command, Some(&package));
    let output = command.arg("fetch").output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let directory = cache(&home);
    assert_eq!(fs::read(directory.join(ARCH.2)).unwrap(), b"kernel bytes");
    assert_eq!(
        fs::read(directory.join("initramfs.gz")).unwrap(),
        b"initramfs bytes"
    );
    assert_eq!(
        fs::read(directory.join("manifest.json")).unwrap(),
        guest.manifest
    );
    assert!(release.requests().is_empty(), "{:?}", release.requests());

    // WSL takes the root filesystem from its own package.
    let wsl_package = temp.path().join("wsl");
    fs::create_dir(&wsl_package).unwrap();
    let wsl_package = vm_package(&wsl_package, &guest, &["rootfs.tar.gz"]);
    let wsl_home = temp.path().join("wsl-bocker");
    let mut command = machine(&wsl_home, Some("wsl"), &release, Some(&guest.pin()));
    from_npm(&mut command, Some(&wsl_package));
    let output = command.arg("fetch").output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        fs::read(cache(&wsl_home).join("rootfs.tar.gz")).unwrap(),
        b"rootfs bytes"
    );
    assert!(!cache(&wsl_home).join("initramfs.gz").exists());
    assert!(release.requests().is_empty(), "{:?}", release.requests());
}

#[test]
fn fetch_from_npm_without_the_vm_package_names_the_one_to_install() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    for (driver, platform) in [("vfkit", "darwin"), ("wsl", "win32")] {
        let mut command = machine(temp.path(), Some(driver), &release, Some(&guest.pin()));
        from_npm(&mut command, None);
        let output = command.arg("fetch").output().unwrap();
        fails_with(
            &output,
            &format!(
                "BOCKER_VM_IMAGE_SOURCE_TYPE is npm, but @bocker/vm-{platform}-{arch} isn't installed. Install it beside Bocker: npm install --global @bocker/vm-{platform}-{arch}@{VERSION}",
                arch = ARCH.0
            ),
        );
        // An empty package folder is no package either.
        let empty = temp.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let mut command = machine(temp.path(), Some(driver), &release, Some(&guest.pin()));
        from_npm(&mut command, Some(&empty));
        let output = command.arg("fetch").output().unwrap();
        fails_with(
            &output,
            &format!("@bocker/vm-{platform}-{} isn't installed", ARCH.0),
        );
    }
    assert!(release.requests().is_empty(), "{:?}", release.requests());
}

#[test]
fn fetch_from_npm_checks_the_package_against_the_pin_and_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let package = vm_package(temp.path(), &guest, &[ARCH.2, "initramfs.gz"]);
    let home = temp.path().join("bocker");

    let wrong = sha256(b"another manifest");
    let mut command = machine(&home, Some("vfkit"), &release, Some(&wrong));
    from_npm(&mut command, Some(&package));
    let output = command.arg("fetch").output().unwrap();
    fails_with(
        &output,
        &format!(
            "the VM image manifest has SHA-256 {}, but this Bocker expects {wrong}",
            guest.pin()
        ),
    );

    fs::write(package.join("initramfs.gz"), b"tampered bytes!").unwrap();
    let mut command = machine(&home, Some("vfkit"), &release, Some(&guest.pin()));
    from_npm(&mut command, Some(&package));
    let output = command.arg("fetch").output().unwrap();
    fails_with(&output, "initramfs.gz has SHA-256 ");
    fails_with(&output, " as the VM image manifest says");
    assert!(!cache(&home).join("initramfs.gz").exists());
    assert!(release.requests().is_empty(), "{:?}", release.requests());
}

#[test]
fn desktop_auto_selects_installed_packages_and_rejects_incompatible_versions() {
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    for (driver, files) in [
        ("vfkit", &[ARCH.2, "initramfs.gz"][..]),
        ("wsl", &["rootfs.tar.gz"][..]),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let package = vm_package(temp.path(), &guest, files);
        let mut fetch = machine(temp.path(), Some(driver), &release, Some(&guest.pin()));
        fetch
            .env("BOCKER_VM_IMAGE_PACKAGE_PATH", &package)
            .arg("fetch");
        let output = fetch.output().unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert!(release.requests().is_empty());
        let old = Guest::new("0.0.1", ARCH.1);
        fs::write(package.join("manifest.json"), old.manifest).unwrap();
        let refused = fetch.output().unwrap();
        fails_with(&refused, "0.0.1");
        // It says how to update the package, and how to do without it.
        fails_with(&refused, &format!("@{VERSION}"));
        fails_with(&refused, "BOCKER_VM_IMAGE_SOURCE_TYPE=download");
        assert!(release.requests().is_empty());
    }
}

#[test]
fn desktop_force_refresh_rechecks_source_and_preserves_valid_cache_on_failure() {
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let temp = tempfile::tempdir().unwrap();
    let package = vm_package(temp.path(), &guest, &["rootfs.tar.gz"]);
    let mut fetch = machine(temp.path(), Some("wsl"), &release, Some(&guest.pin()));
    from_npm(&mut fetch, Some(&package));
    fetch.arg("fetch");
    assert!(fetch.status().unwrap().success());
    fs::write(package.join("rootfs.tar.gz"), b"broken").unwrap();
    assert!(fetch.status().unwrap().success());
    fails_with(&fetch.arg("--force").output().unwrap(), "rootfs.tar.gz");
    assert_eq!(
        fs::read(cache(temp.path()).join("rootfs.tar.gz")).unwrap(),
        b"rootfs bytes"
    );
    assert!(release.requests().is_empty());
    assert!(
        fetch
            .env("BOCKER_VM_IMAGE_SOURCE_TYPE", "default")
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(release.requests().len(), 2);
}

#[test]
fn fetch_downloads_for_the_default_and_download_source_types() {
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    for source in ["default", "download"] {
        let temp = tempfile::tempdir().unwrap();
        let output = machine(temp.path(), Some("wsl"), &release, Some(&guest.pin()))
            .env("BOCKER_VM_IMAGE_SOURCE_TYPE", source)
            .env("BOCKER_VM_IMAGE_PACKAGE_PATH", temp.path())
            .arg("fetch")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{source}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            fs::read(cache(temp.path()).join("rootfs.tar.gz")).unwrap(),
            b"rootfs bytes"
        );
    }
    assert_eq!(release.requests().len(), 4);
}

#[test]
fn fetch_refuses_an_unknown_source_type() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .env("BOCKER_VM_IMAGE_SOURCE_TYPE", "github")
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        "unknown BOCKER_VM_IMAGE_SOURCE_TYPE \"github\": use default, download or npm",
    );
    assert!(release.requests().is_empty());
}

#[test]
fn fetch_refuses_a_manifest_other_than_the_pinned_one() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let wrong = sha256(b"another manifest");
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&wrong))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!(
            "the VM image manifest has SHA-256 {}, but this Bocker expects {wrong}",
            guest.pin()
        ),
    );
    assert!(!cache(temp.path()).join("manifest.json").exists());
    assert_eq!(release.requests(), vec![asset("manifest.json")]);
}

#[test]
fn fetch_refuses_a_file_that_does_not_match_the_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let mut assets = guest.assets();
    assets.insert(asset("initramfs.gz"), b"initramfs BYTES".to_vec());
    let release = Release::serve(assets);
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!(
            "{} has SHA-256 {}, not {} as the VM image manifest says",
            asset("initramfs.gz"),
            sha256(b"initramfs BYTES"),
            sha256(b"initramfs bytes")
        ),
    );
    // Nothing unchecked is left in the cache.
    let directory = cache(temp.path());
    assert!(!directory.join("initramfs.gz").exists());
    let leftovers: Vec<_> = fs::read_dir(&directory)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|name| name != ARCH.2 && name != "manifest.json")
                .collect()
        })
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn fetch_refuses_a_manifest_for_another_version_or_platform() {
    let temp = tempfile::tempdir().unwrap();
    let other = Guest::new("0.0.1", ARCH.1);
    let release = Release::serve(other.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&other.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!("the VM image is for Bocker 0.0.1, not {VERSION}"),
    );

    let foreign = Guest::new(VERSION, "linux/riscv64");
    let release = Release::serve(foreign.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&foreign.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!("the VM image is for linux/riscv64, not {}", ARCH.1),
    );
}

#[test]
fn fetch_without_a_pin_says_how_to_give_one() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(guest.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, None)
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        "this Bocker build has no pinned VM image; set BOCKER_VM_IMAGE_SHA256 to the SHA-256 of its manifest.json",
    );
    assert!(release.requests().is_empty());
}

#[test]
fn fetch_reports_a_missing_asset() {
    let temp = tempfile::tempdir().unwrap();
    let guest = Guest::current();
    let release = Release::serve(BTreeMap::new());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&guest.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!(
            "download {}{}: HTTP 404",
            release.url,
            asset("manifest.json")
        ),
    );
}

#[test]
fn machine_on_linux_needs_no_driver() {
    let temp = tempfile::tempdir().unwrap();
    let release = Release::serve(BTreeMap::new());
    let output = machine(temp.path(), None, &release, None)
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        "Bocker runs containers directly on Linux, so it has no machine to manage",
    );
    let unknown = machine(temp.path(), Some("hyperkit"), &release, None)
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &unknown,
        "unknown BOCKER_MACHINE_DRIVER \"hyperkit\": use vfkit or wsl",
    );
}

/// A stand-in for vfkit: records its arguments, serves the agent socket from
/// its `virtio-vsock,port=1024` device with a real `bocker guest-agent`, and
/// answers `POST /vm/state` on its `--restful-uri` socket. Its guest powers off
/// when the agent asks it to, and ignores vfkit's `Stop` (a power button), as
/// the VM image does.
const STAND_IN_VFKIT: &str = r#"#!/usr/bin/env python3
import json, os, signal, socket, subprocess, sys, urllib.parse
args = sys.argv[1:]
with open(os.environ['STANDIN_LOG'], 'a') as log:
    log.write(json.dumps(args) + '\n')
if os.environ.get('STANDIN_FAIL'):
    sys.stderr.write(os.environ['STANDIN_FAIL'] + '\n')
    sys.exit(3)
agent_socket = engine_socket = rest = None
for i, arg in enumerate(args):
    if arg == '--device' and args[i + 1].startswith('virtio-vsock,'):
        fields = dict(f.split('=', 1) if '=' in f else (f, '') for f in args[i + 1].split(',')[1:])
        # Only connect mode creates a Unix socket for the Mac client.
        if 'connect' not in fields:
            sys.exit('expected host-to-guest vsock forwarding')
        # vfkit 0.6.4 listens at the path as a URL has it: é becomes %C3%A9.
        fields['socketURL'] = urllib.parse.quote(fields['socketURL'], safe="/!$&'()*+,:;=@[]%")
        if fields.get('port') == '1024':
            agent_socket = fields['socketURL']
        if fields.get('port') == '2375':
            engine_socket = fields['socketURL']
    if arg == '--restful-uri':
        rest = args[i + 1][len('unix://'):]
def guest_network():
    # Like a VM, the guest has its own network: its own loopback, so a port
    # it listens on is not the host's.
    import fcntl, struct
    uid, gid = os.getuid(), os.getgid()
    os.unshare(os.CLONE_NEWUSER | os.CLONE_NEWNET)
    open('/proc/self/uid_map', 'w').write(f'{uid} {uid} 1')
    open('/proc/self/setgroups', 'w').write('deny')
    open('/proc/self/gid_map', 'w').write(f'{gid} {gid} 1')
    with socket.socket() as s:
        flags = struct.unpack('16sh', fcntl.ioctl(s, 0x8913, struct.pack('16sh', b'lo', 0))[:18])[1]
        fcntl.ioctl(s, 0x8914, struct.pack('16sh', b'lo', flags | 1))
def agent_guest():
    guest_network()
    tcp_server()
    # STANDIN_UDP_ECHO=PORT: a UDP echo server on the guest's loopback, in
    # the agent's network, with its PID in STANDIN_UDP_PID.
    port = os.environ.get('STANDIN_UDP_ECHO')
    if port and os.fork() == 0:
        try:
            os.closerange(3, 65536)
            s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            s.bind(('127.0.0.1', int(port)))
            open(os.environ['STANDIN_UDP_PID'], 'w').write(str(os.getpid()))
            while True:
                data, peer = s.recvfrom(65536)
                s.sendto(b'echo:' + data, peer)
        finally:
            os._exit(0)
def engine_guest():
    # The network that the agent made: the VM has only one.
    import ctypes
    libc = ctypes.CDLL(None, use_errno=True)
    spaces = [os.open(f'/proc/{agent.pid}/ns/{kind}', os.O_RDONLY) for kind in ('user', 'net')]
    for space in spaces:
        if libc.setns(space, 0) != 0:
            raise OSError(ctypes.get_errno(), 'join the network of the guest')
        os.close(space)
leaving = False
def proxy(path, guest):
    # As vfkit 0.6.4 does in connect mode: bytes both ways, but neither
    # side's end of input is passed on. Both sockets close once both
    # directions have ended.
    import threading, time
    ready = time.time() + float(os.environ.get('STANDIN_BOOT', '0'))
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(path)
    listener.listen(128)
    # STANDIN_ACCEPTS=N: after N connections, no one accepts any more, while
    # the process and the socket stay. vfkit's accept loop ends like that
    # after one error, for good.
    left = int(os.environ.get('STANDIN_ACCEPTS', '-1'))
    # STANDIN_LOSES_REPLY: the VM is gone before its answer to a power-off
    # (a PowerOff frame, also inside the shared connection) gets out.
    loses = os.environ.get('STANDIN_LOSES_REPLY')
    def copy(source, target):
        global leaving
        try:
            while data := source.recv(65536):
                if loses and b'\x1a\0\0\0\0' in data:
                    leaving = True
                if not leaving or target.getpeername() == guest:
                    target.sendall(data)
        except OSError:
            pass
    def serve(client):
        upstream = socket.socket(socket.AF_UNIX)
        time.sleep(float(os.environ.get('STANDIN_DELAY', '0')))
        try:
            if time.time() < ready:
                raise OSError('the guest is still booting')
            upstream.connect(guest)
            back = threading.Thread(target=copy, args=(upstream, client), daemon=True)
            back.start()
            copy(client, upstream)
            back.join()
        except OSError:
            pass
        client.close()
        upstream.close()
    def accept():
        nonlocal left
        while left != 0:
            left -= 1
            client, _ = listener.accept()
            threading.Thread(target=serve, args=(client,), daemon=True).start()
    threading.Thread(target=accept, daemon=True).start()
def tcp_server():
    # STANDIN_TCP_COUNT=PORT: a TCP server on the guest's loopback that
    # answers only at the end of its input, with the number of bytes.
    port = os.environ.get('STANDIN_TCP_COUNT')
    if port and os.fork() == 0:
        try:
            os.closerange(3, 65536)
            s = socket.create_server(('127.0.0.1', int(port)))
            open(os.environ['STANDIN_UDP_PID'], 'w').write(str(os.getpid()))
            while True:
                client, _ = s.accept()
                total = 0
                while data := client.recv(65536):
                    total += len(data)
                client.sendall(b'%d bytes' % total)
                client.close()
        finally:
            os._exit(0)
agent = engine = None
if not os.environ.get('STANDIN_NO_AGENT'):
    # The guest is its own system: none of the host's Bocker settings.
    env = {k: v for k, v in os.environ.items() if not k.startswith('BOCKER_')}
    env['BOCKER_HOME'] = os.environ['STANDIN_GUEST_HOME']
    guest = os.environ['STANDIN_GUEST_HOME'] + '-'
    # STANDIN_NO_POWER: a VM image whose agent can't power the guest off.
    power = []
    if not os.environ.get('STANDIN_NO_POWER'):
        power = ['--power', guest + 'power']
        if os.path.exists(power[1]):
            os.unlink(power[1])
        os.mkfifo(power[1])
    agent = subprocess.Popen([os.environ['STANDIN_BOCKER'], 'guest-agent', '--listen', 'unix:' + guest + 'agent', '--service', '2375=unix://' + guest + 'engine', *power], env=env, stdin=subprocess.DEVNULL, preexec_fn=agent_guest)
    engine = subprocess.Popen([os.environ['STANDIN_BOCKER'], 'system', 'service', '--host', 'unix://' + guest + 'engine'], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=engine_guest)
    proxy(agent_socket, guest + 'agent')
    proxy(engine_socket, guest + 'engine')
def finish(*_):
    for child in (agent, engine):
        if child:
            child.kill()
    sys.exit(0)
signal.signal(signal.SIGTERM, finish)
def wait_for_power_off():
    with open(power[1]) as fifo:
        fifo.readline()
    with open(os.environ['STANDIN_LOG'], 'a') as log:
        log.write(json.dumps(['state', 'guest powered off']) + '\n')
    # STANDIN_HANGS: a guest that is asked, but never gets there.
    if not os.environ.get('STANDIN_HANGS'):
        os.kill(os.getpid(), signal.SIGTERM)
if agent and power:
    import threading
    threading.Thread(target=wait_for_power_off, daemon=True).start()
def become_another_program(*_):
    # The PID lives on, but not as vfkit: all its sockets close.
    for child in (agent, engine):
        if child:
            child.kill()
    os.execvp('sleep', ['sleep', '600'])
signal.signal(signal.SIGUSR1, become_another_program)
server = socket.socket(socket.AF_UNIX)
server.bind(rest)
server.listen(4)
while True:
    connection, _ = server.accept()
    request = b''
    while b'\r\n\r\n' not in request:
        chunk = connection.recv(65536)
        if not chunk:
            break
        request += chunk
    if not request:
        # Only a check that vfkit is alive.
        connection.close()
        continue
    head, _, body = request.decode().partition('\r\n\r\n')
    length = int(([l.split(':', 1)[1] for l in head.split('\r\n') if l.lower().startswith('content-length:')] or ['0'])[0])
    while len(body.encode()) < length:
        body += connection.recv(65536).decode()
    line = head.split('\r\n')[0]
    if line.startswith('POST /vm/state'):
        state = json.loads(body)['state']
        with open(os.environ['STANDIN_LOG'], 'a') as log:
            log.write(json.dumps(['state', state]) + '\n')
        connection.sendall(b'HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n')
        connection.close()
        if state == 'HardStop':
            finish()
        continue
    reply = json.dumps({'state': 'VirtualMachineStateRunning'}).encode()
    connection.sendall(b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n' % len(reply) + reply)
    connection.close()
"#;

struct Vfkit {
    temp: tempfile::TempDir,
    guest: Guest,
    release: Release,
}

impl Vfkit {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("vfkit");
        fs::write(&script, STAND_IN_VFKIT).unwrap();
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::create_dir(temp.path().join("user-home")).unwrap();
        let guest = Guest::current();
        let release = Release::serve(guest.assets());
        Self {
            temp,
            guest,
            release,
        }
    }

    fn home(&self) -> PathBuf {
        self.temp.path().join("bocker")
    }

    fn machine_dir(&self) -> PathBuf {
        self.home().join("machine")
    }

    fn user_home(&self) -> PathBuf {
        self.temp.path().join("user-home")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = machine(
            &self.home(),
            Some("vfkit"),
            &self.release,
            Some(&self.guest.pin()),
        );
        command
            .args(args)
            .env("HOME", self.user_home())
            .env("BOCKER_VFKIT_PATH", self.temp.path().join("vfkit"))
            .env("BOCKER_MACHINE_START_TIMEOUT", "20")
            .env("STANDIN_LOG", self.temp.path().join("vfkit.log"))
            .env("STANDIN_BOCKER", BOCKER)
            .env("STANDIN_GUEST_HOME", self.temp.path().join("guest"))
            .env_remove("STANDIN_FAIL")
            .env_remove("STANDIN_NO_AGENT");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// An ordinary `bocker` command, as a user on macOS would type it.
    fn bare(&self, args: &[&str]) -> Command {
        let mut command = bocker(
            &self.home(),
            Some("vfkit"),
            &self.release,
            Some(&self.guest.pin()),
        );
        command
            .args(args)
            .current_dir(self.user_home())
            .env("HOME", self.user_home())
            .env("BOCKER_VFKIT_PATH", self.temp.path().join("vfkit"))
            .env("BOCKER_MACHINE_START_TIMEOUT", "20")
            .env("STANDIN_LOG", self.temp.path().join("vfkit.log"))
            .env("STANDIN_BOCKER", BOCKER)
            .env("STANDIN_GUEST_HOME", self.temp.path().join("guest"))
            .env_remove("STANDIN_FAIL")
            .env_remove("STANDIN_NO_AGENT");
        command
    }

    /// Each line the stand-in logged: its arguments, then state requests.
    fn log(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.temp.path().join("vfkit.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn launches(&self) -> Vec<Vec<String>> {
        self.log()
            .into_iter()
            .filter(|line| line.first().map(String::as_str) != Some("state"))
            .collect()
    }

    /// How the VM was stopped: the requests to vfkit, and the guest's own
    /// power-off.
    fn states(&self) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|line| line.first().map(String::as_str) == Some("state"))
            .map(|line| line[1].clone())
            .collect()
    }

    /// The port forwarder's PID, from `ports.pid`.
    fn forwarder(&self) -> Option<i32> {
        fs::read_to_string(self.machine_dir().join("ports.pid"))
            .ok()
            .and_then(|pid| pid.trim().parse().ok())
    }

    fn pid(&self) -> Option<i32> {
        fs::read_to_string(self.machine_dir().join("vfkit.pid"))
            .ok()
            .and_then(|pid| pid.trim().parse().ok())
    }
}

impl Drop for Vfkit {
    fn drop(&mut self) {
        let _ = Command::new(client_bocker())
            .args(["machine", "stop"])
            .env("BOCKER_HOME", self.home())
            .env("BOCKER_MACHINE_DRIVER", "vfkit")
            .env("BOCKER_MACHINE_STOP_TIMEOUT", "1")
            .output();
        for pid in [self.pid(), self.forwarder()].into_iter().flatten() {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        }
        // A guest UDP server a test started (STANDIN_UDP_ECHO).
        if let Ok(pid) = fs::read_to_string(self.temp.path().join("udp.pid")) {
            let _ = Command::new("kill").args(["-9", pid.trim()]).status();
        }
    }
}

fn alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && !fs::read_to_string(format!("/proc/{pid}/stat"))
            .unwrap_or_default()
            .contains(") Z ")
}

fn wait_gone(pid: i32) {
    for _ in 0..200 {
        if !alive(pid) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("process {pid} is still running");
}

/// Waits until `machine status` shows `expected`: a forwarded port answers a
/// moment before the forwarder records it.
fn status_shows(vm: &Vfkit, expected: &str) {
    let mut shown = String::new();
    for _ in 0..50 {
        shown = text(&vm.run(&["status"]).stdout);
        if shown.contains(expected) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("no {expected} in {shown}");
}

fn flag<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.windows(2)
        .filter(|pair| pair[0] == name)
        .map(|pair| pair[1].as_str())
        .collect()
}

#[test]
fn vfkit_start_boots_the_guest_and_the_agent_answers() {
    let vm = Vfkit::new();
    let output = vm.run(&[
        "start",
        "--cpus",
        "2",
        "--memory",
        "2048",
        "--disk-size",
        "8",
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        text(&output.stdout).contains("Bocker VM is running"),
        "{}",
        text(&output.stdout)
    );

    let launches = vm.launches();
    assert_eq!(launches.len(), 1);
    let args = &launches[0];
    let images = cache(&vm.home());
    let dir = vm.machine_dir();
    let home = vm.user_home();
    assert_eq!(flag(args, "--cpus"), ["2"]);
    assert_eq!(flag(args, "--memory"), ["2048"]);
    let bootloader = flag(args, "--bootloader");
    assert_eq!(bootloader.len(), 1);
    assert!(
        bootloader[0].starts_with(&format!(
            "linux,kernel={},initrd={},cmdline=",
            images.join(ARCH.2).display(),
            images.join("initramfs.gz").display()
        )),
        "{bootloader:?}"
    );
    assert!(bootloader[0].contains("console=hvc0"), "{bootloader:?}");
    assert!(
        bootloader[0].contains(&format!("bocker.share=home:{}", home.display())),
        "{bootloader:?}"
    );
    let devices = flag(args, "--device");
    for expected in [
        format!("virtio-blk,path={}", dir.join("data.img").display()),
        format!("virtio-fs,sharedDir={},mountTag=home", home.display()),
        "virtio-net,nat".to_string(),
        "virtio-rng".to_string(),
        format!(
            "virtio-serial,logFilePath={}",
            dir.join("console.log").display()
        ),
        format!(
            "virtio-vsock,port=1024,socketURL={},connect",
            dir.join("agent.sock").display()
        ),
        format!(
            "virtio-vsock,port=2375,socketURL={},connect",
            dir.join("docker.sock").display()
        ),
        format!(
            "virtio-vsock,port=2376,socketURL={},connect",
            dir.join("buildkit.sock").display()
        ),
    ] {
        assert!(
            devices.contains(&expected.as_str()),
            "{expected} not in {devices:?}"
        );
    }
    assert_eq!(
        flag(args, "--restful-uri"),
        [format!("unix://{}", dir.join("vfkit.sock").display())]
    );
    // The data disk is sparse, at the size asked for.
    assert_eq!(fs::metadata(dir.join("data.img")).unwrap().len(), 8 << 30);

    // The agent answers through the socket vfkit exposes.
    let client = Command::new(client_bocker())
        .args(["images", "-q"])
        .env(
            "BOCKER_HOST",
            format!("unix://{}", dir.join("agent.sock").display()),
        )
        .env_remove("BOCKER_SHARES")
        .output()
        .unwrap();
    assert!(client.status.success(), "{}", text(&client.stderr));

    let status = vm.run(&["status"]);
    assert!(status.status.success(), "{}", text(&status.stderr));
    let shown = text(&status.stdout);
    for line in [
        "State: running",
        "Driver: vfkit",
        "CPUs: 2",
        "Memory: 2048 MiB",
        "Disk: 8 GiB",
    ] {
        assert!(shown.contains(line), "{line:?} not in {shown}");
    }

    // Starting again leaves the running VM alone.
    let again = vm.run(&["start"]);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(text(&again.stdout).contains("Bocker VM is already running"));
    assert_eq!(vm.launches().len(), 1);

    let pid = vm.pid().expect("vfkit.pid");
    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert!(text(&stop.stdout).contains("Bocker VM stopped"));
    assert_eq!(vm.states(), ["guest powered off"]);
    assert_eq!(text(&stop.stderr), "");
    wait_gone(pid);
    assert!(text(&vm.run(&["status"]).stdout).contains("State: stopped"));
    let stopped_again = vm.run(&["stop"]);
    assert!(stopped_again.status.success());
    assert!(text(&stopped_again.stdout).contains("Bocker VM is not running"));

    // The next start keeps the recorded settings.
    let restart = vm.run(&["start"]);
    assert!(restart.status.success(), "{}", text(&restart.stderr));
    let launches = vm.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(flag(&launches[1], "--cpus"), ["2"]);
    assert_eq!(flag(&launches[1], "--memory"), ["2048"]);

    // A different disk size can't apply to the existing disk.
    fails_with(
        &vm.run(&["start", "--disk-size", "16"]),
        "the Bocker VM's disk has 8 GiB; remove the machine (bocker machine rm) to create it with 16 GiB",
    );

    fails_with(
        &vm.run(&["rm"]),
        "the Bocker VM is running; stop it first (bocker machine stop) or use --force",
    );
    let removed = vm.run(&["rm", "--force"]);
    assert!(removed.status.success(), "{}", text(&removed.stderr));
    assert!(!dir.join("data.img").exists());
    assert!(!dir.join("machine.json").exists());
    // The downloaded VM image stays for the next machine.
    assert!(images.join("initramfs.gz").exists());
    assert!(text(&vm.run(&["status"]).stdout).contains("State: not created"));
}

/// Starts a VM with `setting`, and stops it with a wait of one second.
fn forced_stop(setting: &str) -> Vec<String> {
    let vm = Vfkit::new();
    let start = vm.command(&["start"]).env(setting, "1").output().unwrap();
    assert!(start.status.success(), "{}", text(&start.stderr));
    let pid = vm.pid().expect("vfkit.pid");
    let stop = vm
        .command(&["stop"])
        .env("BOCKER_MACHINE_STOP_TIMEOUT", "1")
        .output()
        .unwrap();
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert!(text(&stop.stdout).contains("Bocker VM stopped"));
    assert_eq!(
        text(&stop.stderr),
        "bocker: the Bocker VM didn't shut down within 1s, so its power was cut. Containers had no chance to stop cleanly, and their last writes may be lost.\n"
    );
    wait_gone(pid);
    vm.states()
}

#[test]
fn vfkit_stop_says_when_it_cuts_the_power() {
    assert_eq!(
        forced_stop("STANDIN_HANGS"),
        ["guest powered off", "HardStop"]
    );
}

#[test]
fn vfkit_stop_presses_the_power_button_of_an_older_image() {
    assert_eq!(forced_stop("STANDIN_NO_POWER"), ["Stop", "HardStop"]);
}

#[test]
fn vfkit_stop_believes_a_guest_that_leaves_without_an_answer() {
    let vm = Vfkit::new();
    let start = vm
        .command(&["start"])
        .env("STANDIN_LOSES_REPLY", "1")
        .output()
        .unwrap();
    assert!(start.status.success(), "{}", text(&start.stderr));
    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert_eq!(text(&stop.stderr), "");
    assert_eq!(vm.states(), ["guest powered off"]);
}

#[test]
fn vfkit_stop_reaches_the_guest_when_the_agent_socket_is_dead() {
    // vfkit can stop accepting connections for good. The forwarder's
    // connection still reaches the guest then.
    let vm = Vfkit::new();
    let start = vm
        .command(&["start"])
        .env("STANDIN_ACCEPTS", "12")
        .output()
        .unwrap();
    assert!(start.status.success(), "{}", text(&start.stderr));
    let relay = vm.machine_dir().join("relay.sock");
    for _ in 0..100 {
        if relay.exists() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    for _ in 0..12 {
        drop(std::os::unix::net::UnixStream::connect(vm.machine_dir().join("agent.sock")).unwrap());
    }
    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert_eq!(vm.states(), ["guest powered off"]);
}

#[test]
fn vfkit_start_stops_a_guest_that_never_answers() {
    let vm = Vfkit::new();
    let output = vm
        .command(&["start"])
        .env("STANDIN_NO_AGENT", "1")
        .env("BOCKER_MACHINE_START_TIMEOUT", "2")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!(
            "the Bocker VM didn't answer within 2s; its console log is {}",
            vm.machine_dir().join("console.log").display()
        ),
    );
    assert!(
        vm.log()
            .contains(&vec!["state".to_string(), "HardStop".to_string()]),
        "{:?}",
        vm.log()
    );
    assert!(text(&vm.run(&["status"]).stdout).contains("State: stopped"));
}

#[test]
fn vfkit_start_reports_vfkit_failing() {
    let vm = Vfkit::new();
    let output = vm
        .command(&["start"])
        .env(
            "STANDIN_FAIL",
            "vfkit: the virtualization entitlement is missing",
        )
        .output()
        .unwrap();
    fails_with(
        &output,
        "vfkit exited with status 3: vfkit: the virtualization entitlement is missing",
    );
}

#[test]
fn vfkit_start_needs_vfkit() {
    let vm = Vfkit::new();
    let output = vm
        .command(&["start"])
        .env_remove("BOCKER_VFKIT_PATH")
        .env("PATH", vm.temp.path().join("empty"))
        .output()
        .unwrap();
    fails_with(
        &output,
        "vfkit not found beside bocker or on PATH; reinstall @sugatoray-ai/bocker without --omit=optional, or set BOCKER_VFKIT_PATH",
    );
}

#[test]
fn vfkit_start_refuses_a_home_folder_the_kernel_command_line_cannot_carry() {
    let vm = Vfkit::new();
    let spaced = vm.temp.path().join("Jane Doe");
    fs::create_dir(&spaced).unwrap();
    let output = vm
        .command(&["start"])
        .env("HOME", &spaced)
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!(
            "the Bocker VM can't share {} yet: its path has a space or comma",
            spaced.display()
        ),
    );
    assert!(vm.launches().is_empty());
}

/// vfkit percent-encodes the paths of its sockets, so nothing would answer
/// where Bocker looks for the agent.
#[test]
fn vfkit_start_refuses_a_data_folder_that_vfkit_would_rename() {
    let vm = Vfkit::new();
    for name in [
        "José",
        "Jose\u{301}",
        "日本",
        "Jane Doe",
        "a,b",
        "50%",
        "a#b",
    ] {
        let data = vm.temp.path().join(name);
        let message = format!(
            "the Bocker VM can't keep its files in {}: the path has a character that vfkit, which runs the VM, can't use for its sockets",
            data.join("machine").display()
        );
        for mut command in [vm.command(&["start"]), vm.bare(&["images"])] {
            let output = command
                .env("BOCKER_HOME", &data)
                .env("BOCKER_MACHINE_START_TIMEOUT", "2")
                .output()
                .unwrap();
            fails_with(&output, &message);
            fails_with(&output, "Set BOCKER_HOME to another folder");
        }
    }
    assert!(vm.launches().is_empty());
    // It says so before it downloads anything.
    assert!(vm.release.requests().is_empty());
}

#[test]
fn vfkit_start_takes_a_data_folder_with_signs_that_vfkit_keeps() {
    let vm = Vfkit::new();
    let data = vm.temp.path().join("a-b_c.d~e!$&'()*+:;=@[f]");
    let start = vm
        .command(&["start"])
        .env("BOCKER_HOME", &data)
        .output()
        .unwrap();
    let stop = vm
        .command(&["stop"])
        .env("BOCKER_HOME", &data)
        .output()
        .unwrap();
    assert!(start.status.success(), "{}", text(&start.stderr));
    assert!(text(&stop.stdout).contains("Bocker VM stopped"));
}

const WAITING: &str = "Waiting for another bocker command, which is starting or stopping the Bocker VM or downloading its image...\n";

#[test]
fn vfkit_stop_says_when_it_waits_for_a_start() {
    let vm = Vfkit::new();
    let mut start = vm
        .command(&["start"])
        .env("STANDIN_BOOT", "4")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if vm.pid().is_some() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    let stop = vm.run(&["stop"]);
    assert!(start.wait().unwrap().success());
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert_eq!(text(&stop.stderr), WAITING);
    assert_eq!(text(&stop.stdout), "Bocker VM stopped\n");
}

#[test]
fn vfkit_stop_says_when_it_waits_for_a_download() {
    let vm = Vfkit::new();
    // A release server that takes the request and says nothing until the test
    // closes the connection.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    let mut start = vm
        .command(&["start"])
        .env("BOCKER_VM_IMAGE_URL", url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    server.set_nonblocking(true).unwrap();
    let download = (0..500)
        .find_map(|_| {
            thread::sleep(std::time::Duration::from_millis(20));
            server.accept().ok()
        })
        .expect("the start never asked for the image");
    drop(server);
    let mut stop = vm
        .command(&["stop"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The message comes while the download still runs. If it never comes, the
    // download ends after a while, and the test fails in place of hanging.
    let ends = thread::spawn(move || {
        thread::sleep(std::time::Duration::from_secs(5));
        drop(download);
    });
    let mut said = String::new();
    BufReader::new(stop.stderr.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let still_waiting = !ends.is_finished();
    ends.join().unwrap();
    assert!(!start.wait().unwrap().success());
    let output = stop.wait_with_output().unwrap();
    assert_eq!(said, WAITING);
    assert!(still_waiting);
    assert!(output.status.success());
    assert_eq!(text(&output.stdout), "Bocker VM is not running\n");
}

/// A stand-in for wsl.exe: keeps its distributions in a state file, prints
/// lists in UTF-16LE with CRLF as wsl.exe does, checks imports, and runs
/// the guest's `wsl-agent` as a real `bocker guest-agent --stdio`.
const STAND_IN_WSL: &str = r#"#!/usr/bin/env python3
import json, os, shutil, sys
state_path = os.path.join(os.environ['STANDIN_WSL_STATE'], 'state.json')
try:
    state = json.load(open(state_path))
except FileNotFoundError:
    state = {'distros': {}, 'running': []}
def save():
    json.dump(state, open(state_path, 'w'))
args = sys.argv[1:]
with open(os.environ['STANDIN_LOG'], 'a') as log:
    log.write(json.dumps(args) + '\n')
def names(items):
    sys.stdout.buffer.write(''.join(n + '\r\n' for n in items).encode('utf-16-le'))
    sys.exit(0)
if args == ['--list', '--quiet']:
    names(state['distros'])
if args == ['--list', '--running', '--quiet']:
    names(state['running'])
if args[:1] == ['--import']:
    name, directory, archive, *rest = args[1:]
    assert rest == ['--version', '2'], rest
    if open(archive, 'rb').read() != b'rootfs bytes':
        sys.stderr.write('not the root filesystem\n')
        sys.exit(1)
    os.makedirs(directory, exist_ok=True)
    open(os.path.join(directory, 'ext4.vhdx'), 'w').write('disk')
    state['distros'][name] = directory
    save()
    sys.exit(0)
if args[:1] in (['--terminate'], ['--unregister']):
    name = args[1]
    if name in state['running']:
        state['running'].remove(name)
    if args[0] == '--unregister':
        shutil.rmtree(state['distros'].pop(name))
    save()
    sys.exit(0)
if args[:1] == ['-d']:
    name = args[1]
    if name not in state['distros']:
        sys.stderr.buffer.write('There is no distribution with the supplied name.\r\n'.encode('utf-16-le'))
        sys.exit(1)
    command = args[args.index('--exec') + 1:] if '--exec' in args else args[args.index('--') + 1:]
    if name not in state['running']:
        state['running'].append(name)
        save()
    if command == ['/usr/local/lib/bocker-guest/wsl-setup']:
        if os.environ.get('STANDIN_SETUP_FAIL'):
            sys.stderr.write(os.environ['STANDIN_SETUP_FAIL'] + '\n')
            sys.exit(1)
        sys.exit(0)
    if command == ['/usr/local/lib/bocker-guest/wsl-agent']:
        env = {k: v for k, v in os.environ.items() if not k.startswith('BOCKER_')}
        env['BOCKER_HOME'] = os.environ['STANDIN_GUEST_HOME']
        os.execvpe(os.environ['STANDIN_BOCKER'], [os.environ['STANDIN_BOCKER'], 'guest-agent', '--stdio'], env)
    # wsl-relay PORT SHARES: what the guest script does after its set-up,
    # with the guest's /run/bocker in the test's folder.
    if command[:1] == ['/usr/local/lib/bocker-guest/wsl-relay'] and len(command) == 3:
        service = {'2375': 'engine', '2376': 'buildkit'}[command[1]]
        run = os.environ['STANDIN_GUEST_RUN']
        env = {k: v for k, v in os.environ.items() if not k.startswith('BOCKER_')}
        env['BOCKER_HOME'] = os.environ['STANDIN_GUEST_HOME']
        env['BOCKER_SHARES'] = command[2]
        env['BOCKER_VM_DOCKER_SOCKET'] = os.path.join(run, 'docker.sock')
        env['BOCKER_VM_BUILDKIT_SOCKET'] = os.path.join(run, 'buildkit.sock')
        env['XDG_RUNTIME_DIR'] = run
        os.execvpe(os.environ['STANDIN_BOCKER'], [os.environ['STANDIN_BOCKER'], 'internal-relay', service], env)
sys.stderr.write('stand-in wsl: unexpected arguments\n')
sys.exit(2)
"#;

struct Wsl {
    temp: tempfile::TempDir,
    guest: Guest,
    release: Release,
}

impl Wsl {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("wsl");
        fs::write(&script, STAND_IN_WSL).unwrap();
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::create_dir(temp.path().join("state")).unwrap();
        fs::create_dir(temp.path().join("run")).unwrap();
        let guest = Guest::current();
        let release = Release::serve(guest.assets());
        Self {
            temp,
            guest,
            release,
        }
    }

    fn home(&self) -> PathBuf {
        self.temp.path().join("bocker")
    }

    fn env(&self, command: &mut Command) {
        command
            .env("BOCKER_WSL_PATH", self.temp.path().join("wsl"))
            .env("STANDIN_WSL_STATE", self.temp.path().join("state"))
            .env("STANDIN_LOG", self.temp.path().join("wsl.log"))
            .env("STANDIN_BOCKER", BOCKER)
            .env("STANDIN_GUEST_HOME", self.temp.path().join("guest"))
            .env("STANDIN_GUEST_RUN", self.temp.path().join("run"))
            .env_remove("STANDIN_SETUP_FAIL");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = machine(
            &self.home(),
            Some("wsl"),
            &self.release,
            Some(&self.guest.pin()),
        );
        command.args(args);
        self.env(&mut command);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// An ordinary `bocker` command, as a user on Windows would type it.
    fn bare(&self, args: &[&str]) -> Command {
        let mut command = bocker(
            &self.home(),
            Some("wsl"),
            &self.release,
            Some(&self.guest.pin()),
        );
        command.args(args);
        self.env(&mut command);
        command
    }

    /// A client of the distribution, as Bocker on Windows will be.
    fn client(&self, args: &[&str]) -> Output {
        let mut command = Command::new(client_bocker());
        command
            .args(args)
            .env("BOCKER_HOST", "wsl://bocker")
            .env_remove("BOCKER_SHARES");
        self.env(&mut command);
        command.output().unwrap()
    }

    fn log(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.temp.path().join("wsl.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn count(&self, first: &str) -> usize {
        self.log()
            .iter()
            .filter(|line| line.first().map(String::as_str) == Some(first))
            .count()
    }
}

/// The guest services the relay started stop with the test.
impl Drop for Wsl {
    fn drop(&mut self) {
        for name in ["engine.pid", "buildkit.pid"] {
            if let Ok(pid) = fs::read_to_string(self.temp.path().join("run").join(name)) {
                let _ = Command::new("kill").arg(pid.trim()).status();
            }
        }
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn wsl_start_imports_once_and_the_agent_answers() {
    let vm = Wsl::new();
    let output = vm.run(&["start"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        text(&output.stdout).contains("Bocker VM is running"),
        "{}",
        text(&output.stdout)
    );
    let log = vm.log();
    let distro = vm.home().join("machine/wsl");
    let rootfs = cache(&vm.home()).join("rootfs.tar.gz");
    assert!(
        log.contains(&strings(&[
            "--import",
            "bocker",
            &distro.to_string_lossy(),
            &rootfs.to_string_lossy(),
            "--version",
            "2"
        ])),
        "{log:?}"
    );
    assert!(
        log.contains(&strings(&[
            "-d",
            "bocker",
            "-u",
            "root",
            "--",
            "/usr/local/lib/bocker-guest/wsl-setup"
        ])),
        "{log:?}"
    );
    assert!(
        log.contains(&strings(&[
            "-d",
            "bocker",
            "-u",
            "root",
            "--",
            "/usr/local/lib/bocker-guest/wsl-agent"
        ])),
        "{log:?}"
    );

    // Commands reach the distribution's agent over wsl.exe's standard input
    // and output, with their output and exit status.
    let images = vm.client(&["images", "-q"]);
    assert!(images.status.success(), "{}", text(&images.stderr));
    let missing = vm.client(&["inspect", "no-such-thing"]);
    // `inspect` exits 1 for a missing object, as in Docker; the status comes back.
    assert_eq!(missing.status.code(), Some(1), "{}", text(&missing.stderr));
    assert!(
        text(&missing.stderr).contains("no-such-thing"),
        "{}",
        text(&missing.stderr)
    );
    let input = {
        let mut child = Command::new(client_bocker());
        child
            .arg("load")
            .env("BOCKER_HOST", "wsl://bocker")
            .env_remove("BOCKER_SHARES")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        vm.env(&mut child);
        let mut child = child.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"not an archive")
            .unwrap();
        child.wait_with_output().unwrap()
    };
    // The bytes reached the guest: `load` read them and refused them.
    assert_eq!(input.status.code(), Some(1), "{}", text(&input.stderr));

    let status = vm.run(&["status"]);
    assert!(status.status.success(), "{}", text(&status.stderr));
    for line in ["State: running", "Driver: wsl", "Distribution: bocker"] {
        assert!(
            text(&status.stdout).contains(line),
            "{line:?} in {}",
            text(&status.stdout)
        );
    }

    // Starting again sets up again (WSL may have restarted) but imports once.
    let again = vm.run(&["start"]);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(vm.count("--import"), 1);

    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    assert!(text(&stop.stdout).contains("Bocker VM stopped"));
    assert!(vm.log().contains(&strings(&["--terminate", "bocker"])));
    assert!(text(&vm.run(&["status"]).stdout).contains("State: stopped"));
    assert!(text(&vm.run(&["stop"]).stdout).contains("Bocker VM is not running"));

    vm.run(&["start"]);
    fails_with(
        &vm.run(&["rm"]),
        "the Bocker VM is running; stop it first (bocker machine stop) or use --force",
    );
    let removed = vm.run(&["rm", "--force"]);
    assert!(removed.status.success(), "{}", text(&removed.stderr));
    assert!(vm.log().contains(&strings(&["--unregister", "bocker"])));
    assert!(text(&vm.run(&["status"]).stdout).contains("State: not created"));
    assert!(rootfs.exists(), "the downloaded image stays");
}

#[test]
fn wsl_start_refuses_resources_wsl_sets_for_every_distribution() {
    let vm = Wsl::new();
    fails_with(
        &vm.run(&["start", "--cpus", "2"]),
        "WSL sets CPUs, memory and disk size for all its distributions in %UserProfile%\\.wslconfig; leave out --cpus, --memory and --disk-size",
    );
    assert!(vm.log().is_empty());
}

#[test]
fn wsl_start_reports_set_up_failing() {
    let vm = Wsl::new();
    let output = vm
        .command(&["start"])
        .env(
            "STANDIN_SETUP_FAIL",
            "bocker-guest: cgroup v2 isn't mounted",
        )
        .output()
        .unwrap();
    fails_with(
        &output,
        "setting up the bocker WSL distribution failed: bocker-guest: cgroup v2 isn't mounted",
    );
}

#[test]
fn wsl_start_needs_wsl() {
    let vm = Wsl::new();
    let output = vm
        .command(&["start"])
        .env_remove("BOCKER_WSL_PATH")
        .env("PATH", vm.temp.path().join("empty"))
        .output()
        .unwrap();
    fails_with(
        &output,
        "wsl.exe not found; turn on WSL (wsl --install, as an administrator) and try again, or set BOCKER_WSL_PATH",
    );
}

#[test]
fn vfkit_commands_start_the_vm_and_run_in_it() {
    let vm = Vfkit::new();
    // Help and the version need no VM.
    for args in [&["--version"][..], &["--help"][..]] {
        let output = vm.bare(args).output().unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    assert!(vm.launches().is_empty());

    // The first command starts the VM, saying so on standard error only.
    let created = vm.bare(&["volume", "create", "demo"]).output().unwrap();
    assert!(created.status.success(), "{}", text(&created.stderr));
    assert_eq!(text(&created.stdout), "demo\n");
    assert!(
        text(&created.stderr).contains("Starting the Bocker VM"),
        "{}",
        text(&created.stderr)
    );
    assert_eq!(vm.launches().len(), 1);

    // Later commands use the running VM, and the volume is there.
    let listed = vm.bare(&["volume", "ls", "-q"]).output().unwrap();
    assert!(listed.status.success(), "{}", text(&listed.stderr));
    assert_eq!(text(&listed.stdout), "demo\n");
    assert!(text(&listed.stderr).is_empty(), "{}", text(&listed.stderr));
    assert_eq!(vm.launches().len(), 1);
    assert!(
        vm.temp.path().join("guest/volumes").exists(),
        "the command ran in the stand-in guest's store"
    );
    assert!(
        !vm.home().join("volumes").exists(),
        "not in the host's store"
    );

    // The home folder is shared, and nothing else is.
    let outside = vm.temp.path().join("outside.tar");
    fs::write(&outside, b"not an archive").unwrap();
    let refused = vm
        .bare(&["load", "-i", &outside.to_string_lossy()])
        .output()
        .unwrap();
    fails_with(
        &refused,
        &format!(
            "{} is not in a folder shared with the Bocker VM ({})",
            outside.display(),
            vm.user_home().display()
        ),
    );
    // BOCKER_SHARES still says otherwise when set.
    let shared = vm
        .bare(&["load", "-i", &outside.to_string_lossy()])
        .env(
            "BOCKER_SHARES",
            format!("{0}={0}", vm.temp.path().display()),
        )
        .output()
        .unwrap();
    assert_eq!(shared.status.code(), Some(1));
    assert!(
        !text(&shared.stderr).contains("not in a folder shared"),
        "{}",
        text(&shared.stderr)
    );
}

#[test]
fn desktop_existing_vm_needs_a_responsive_agent() {
    let vm = Vfkit::new();
    assert!(vm.run(&["start"]).status.success());
    let pid = vm.pid();
    // One command first, so that the forwarder has its connection.
    assert!(vm.bare(&["images"]).output().unwrap().status.success());
    fs::remove_file(vm.machine_dir().join("agent.sock")).unwrap();
    // The forwarder's connection still reaches the agent.
    let output = vm.bare(&["images"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let forwarder = vm.forwarder().unwrap();
    let _ = Command::new("kill")
        .args(["-9", &forwarder.to_string()])
        .status();
    wait_gone(forwarder);
    fails_with(&vm.run(&["start"]), "bocker machine stop");
    fails_with(
        &vm.bare(&["images"]).output().unwrap(),
        "bocker machine stop",
    );
    assert_eq!(vm.pid(), pid);
    assert!(alive(pid.unwrap()));
    assert_eq!(vm.launches().len(), 1);
}

/// After a reboot or a crash, `vfkit.pid` can name any other process.
#[test]
fn desktop_stale_vfkit_pid_is_not_the_vm() {
    let vm = Vfkit::new();
    let mut other = Command::new("sleep").arg("600").spawn().unwrap();
    let record = vm.machine_dir().join("vfkit.pid");
    let steps: [&[&str]; 3] = [&["stop"], &["rm", "--force"], &["start"]];
    let outputs = steps.map(|args| {
        fs::create_dir_all(vm.machine_dir()).unwrap();
        fs::write(&record, format!("{}\n", other.id())).unwrap();
        vm.run(args)
    });
    let survived = other.try_wait().unwrap().is_none();
    let _ = other.kill();
    let _ = other.wait();
    assert!(survived, "Bocker killed a process that isn't its VM");
    for output in &outputs {
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    assert_eq!(vm.launches().len(), 1);
    assert_ne!(vm.pid(), Some(other.id() as i32));
}

/// Ctrl+C on the first command leaves the VM booting.
#[test]
fn desktop_command_waits_for_a_vm_that_is_still_booting() {
    let vm = Vfkit::new();
    let mut first = vm
        .command(&["start"])
        .env("STANDIN_BOOT", "4")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let socket = vm.machine_dir().join("agent.sock");
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    first.kill().unwrap();
    first.wait().unwrap();
    let output = vm.bare(&["images"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(vm.launches().len(), 1);
}

#[test]
fn desktop_command_waits_for_a_busy_agent() {
    let vm = Vfkit::new();
    let started = vm
        .command(&["start"])
        .env("STANDIN_DELAY", "2.5")
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", text(&started.stderr));
    // As if the VM had started long ago.
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(vm.machine_dir().join("vfkit.pid"))
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    let output = vm.bare(&["images"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn desktop_forwarder_belongs_to_its_own_vm() {
    let first = Vfkit::new();
    let second = Vfkit::new();
    assert!(first.run(&["start"]).status.success());
    assert!(second.run(&["start"]).status.success());
    let original = first.forwarder().unwrap();
    let other = second.forwarder().unwrap();
    fs::write(second.machine_dir().join("ports.pid"), original.to_string()).unwrap();
    assert!(second.run(&["stop"]).status.success());
    wait_gone(other);
    assert!(alive(original));
    assert!(first.run(&["start"]).status.success());
    assert_eq!(first.forwarder(), Some(original));
}

/// After a crash of vfkit, its PID can go to another program. The forwarder
/// must not take that program for its VM and stay.
#[test]
fn desktop_forwarder_ends_when_another_program_has_the_vm_pid() {
    let vm = Vfkit::new();
    assert!(vm.run(&["start"]).status.success());
    let (vfkit, forwarder) = (vm.pid().unwrap(), vm.forwarder().unwrap());
    // The forwarder has checked its VM once it listens.
    for _ in 0..200 {
        if vm.machine_dir().join("relay.sock").exists() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = Command::new("kill")
        .args(["-USR1", &vfkit.to_string()])
        .status();
    let gone = (0..200).any(|_| {
        thread::sleep(std::time::Duration::from_millis(50));
        !alive(forwarder)
    });
    assert!(alive(vfkit));
    assert!(gone, "the forwarder outlived its VM");
}

#[test]
fn concurrent_commands_start_one_vm() {
    let vm = Vfkit::new();
    let children: Vec<_> = (0..4)
        .map(|_| {
            vm.bare(&["volume", "ls", "-q"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    assert_eq!(vm.launches().len(), 1, "{:?}", vm.launches());
    let forwarder = vm.forwarder().unwrap();
    let processes = Command::new("ps")
        .args(["-aww", "-x", "-o", "pid=,command="])
        .output()
        .unwrap();
    assert!(processes.status.success());
    let suffix = format!(" internal-port-forwarder {}", vm.machine_dir().display());
    let pids: Vec<i32> = text(&processes.stdout)
        .lines()
        .filter(|line| line.ends_with(&suffix))
        .map(|line| line.split_whitespace().next().unwrap().parse().unwrap())
        .collect();
    assert_eq!(pids, [forwarder]);
    assert!(vm.run(&["stop"]).status.success());
    wait_gone(forwarder);
    assert!(vm.run(&["start"]).status.success());
    assert_ne!(vm.forwarder().unwrap(), forwarder);
}

#[test]
fn vfkit_command_reports_a_vm_that_cannot_start() {
    let vm = Vfkit::new();
    let output = vm
        .bare(&["ps"])
        .env("STANDIN_FAIL", "vfkit: boom")
        .output()
        .unwrap();
    fails_with(
        &output,
        "bocker: can't start the Bocker VM: vfkit exited with status 3: vfkit: boom",
    );
}

#[test]
fn system_service_forwards_to_the_vfkit_vm_by_default() {
    let vm = Vfkit::new();
    let socket = vm.temp.path().join("docker.sock");
    let mut service = vm
        .bare(&[
            "system",
            "service",
            "--host",
            &format!("unix://{}", socket.display()),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut reply = String::new();
    let mut ended = false;
    for _ in 0..400 {
        if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&socket) {
            stream
                .write_all(b"GET /version HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n")
                .unwrap();
            std::io::Read::read_to_string(&mut stream, &mut reply).unwrap();
            // `docker run -i` ends its input by closing one direction. The
            // engine then closes this idle keep-alive connection.
            let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            stream
                .write_all(b"GET /version HTTP/1.1\r\nHost: docker\r\n\r\n")
                .unwrap();
            stream.shutdown(std::net::Shutdown::Write).unwrap();
            ended = std::io::Read::read_to_end(&mut stream, &mut Vec::new()).is_ok();
            break;
        }
        if let Ok(Some(status)) = service.try_wait() {
            let mut stderr = String::new();
            std::io::Read::read_to_string(&mut service.stderr.take().unwrap(), &mut stderr)
                .unwrap();
            panic!("system service exited with {status}: {stderr}");
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = service.kill();
    let _ = service.wait();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("Bocker"), "{reply}");
    assert!(ended, "the end of input didn't reach the engine");
    // The VM started for it.
    assert_eq!(vm.launches().len(), 1);
}

/// `bocker ui` from the client-only build, signed in.
struct Ui {
    child: std::process::Child,
    port: u16,
    key: String,
}

impl Ui {
    fn start(mut command: Command) -> Self {
        let mut child = command
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(child.stdout.as_mut().unwrap()),
            &mut line,
        )
        .unwrap();
        let (_, address) = line.trim().split_once("127.0.0.1:").expect(&line);
        let (port, code) = address.split_once("/#").unwrap();
        let mut ui = Self {
            child,
            port: port.parse().unwrap(),
            key: String::new(),
        };
        let (status, session) = ui.ask("POST", "/api/session", &format!("{{\"code\":\"{code}\"}}"));
        assert_eq!(status, 200, "{session}");
        ui.key = session["key"].as_str().unwrap().to_owned();
        ui
    }

    fn ask(&self, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let (port, key) = (self.port, &self.key);
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nX-Bocker-Key: {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        std::io::Read::read_to_string(&mut stream, &mut reply).unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").expect(&reply);
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).expect(body))
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `BOCKER_HOST` may name this computer's own VM, as `machine status` prints
/// it. The page then shows that VM, and can still start it.
#[test]
fn the_browser_interface_takes_a_bocker_host_that_names_the_vm_here() {
    let args = ["ui", "--no-open", "--port", "0"];
    let vfkit = Vfkit::new();
    let link = vfkit.temp.path().join("link");
    std::os::unix::fs::symlink(vfkit.home(), &link).unwrap();
    let socket = |home: &Path, name: &str| format!("unix://{}/machine/{name}", home.display());
    let start = |mut command: Command, host: &str| {
        command.env("BOCKER_HOST", host);
        Ui::start(command)
    };
    // Before there is a VM, and then while it runs.
    let ui = start(vfkit.bare(&args), &socket(&vfkit.home(), "agent.sock"));
    assert_eq!(ui.ask("GET", "/api/machine", "").1["state"], "not created");
    assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);
    drop(ui);
    for host in [
        socket(&vfkit.home(), "agent.sock"),
        socket(&vfkit.home(), "docker.sock"),
        socket(&link, "agent.sock"),
        String::new(),
    ] {
        let ui = start(vfkit.bare(&args), &host);
        assert_eq!(ui.ask("GET", "/api/machine", "").1["state"], "running");
        assert_eq!(ui.ask("GET", "/api/containers", "").0, 200, "{host}");
        // A command that the page runs reaches the VM too.
        let (status, answer) = ui.ask(
            "POST",
            "/api/registry-password",
            r#"{"username":"nobody","password":"long enough"}"#,
        );
        assert_eq!(status, 404, "{host}: {answer}");
    }

    let wsl = Wsl::new();
    let ui = start(wsl.bare(&args), "wsl://Bocker");
    assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);
    assert_eq!(ui.ask("GET", "/api/containers", "").0, 200);
}

/// The VM of another data folder has other containers.
#[test]
fn the_browser_interface_refuses_a_bocker_host_of_another_vm() {
    let (vm, other) = (Vfkit::new(), Vfkit::new());
    let host = format!("unix://{}/machine/agent.sock", other.home().display());
    let output = vm
        .bare(&["ui", "--no-open", "--port", "0"])
        .env("BOCKER_HOST", &host)
        .output()
        .unwrap();
    fails_with(&output, &host);
    fails_with(&output, "unset BOCKER_HOST");
}

/// The page looks at the VM again and again. Only the user starts it.
#[test]
fn the_browser_interface_starts_the_vfkit_vm_only_when_asked() {
    let vm = Vfkit::new();
    let ui = Ui::start(vm.bare(&["ui", "--no-open", "--port", "0"]));
    assert_eq!(ui.ask("GET", "/api/machine", "").1["state"], "not created");
    let (status, answer) = ui.ask("GET", "/api/containers", "");
    assert_eq!(status, 503);
    assert_eq!(answer["message"], "The Bocker VM is stopped");
    assert!(vm.launches().is_empty());

    let (status, started) = ui.ask("POST", "/api/machine/start", "{}");
    assert_eq!(
        (status, &started["state"]),
        (200, &"running".into()),
        "{started}"
    );
    assert_eq!(started["disk"], 64);
    assert_eq!(vm.launches().len(), 1);
    assert_eq!(
        ui.ask("GET", "/api/containers", ""),
        (200, serde_json::json!([]))
    );

    let (status, stopped) = ui.ask("POST", "/api/machine/stop", "{}");
    assert_eq!(
        (status, &stopped["state"]),
        (200, &"stopped".into()),
        "{stopped}"
    );
    assert_eq!(ui.ask("GET", "/api/containers", "").0, 503);
    assert_eq!(vm.launches().len(), 1);
}

/// The VM's Engine API can't reach the credential store of this computer, so
/// the interface gives it the login that a pull needs.
#[test]
fn the_browser_interface_pulls_with_a_login_from_the_hosts_store() {
    let vm = Vfkit::new();
    let bin = vm.temp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = bin.join("secret-tool");
    fs::write(
        &tool,
        format!(
            r#"#!/bin/sh
if [ "$BOCKER_HOME" = "$STANDIN_GUEST_HOME" ]; then
    echo 'secret-tool: Cannot autolaunch D-Bus' >&2
    exit 1
fi
case "$1" in
store) cat > '{0}/secret' ;;
lookup) [ -f '{0}/secret' ] && cat '{0}/secret' ;;
esac
"#,
            bin.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let here = |args: &[&str]| {
        let mut command = vm.bare(args);
        let path = std::env::var("PATH").unwrap();
        command
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("DOCKER_CONFIG", vm.temp.path().join("docker"))
            .env_remove("BOCKER_CREDENTIAL_STORE");
        command
    };
    let typed = |args: &[&str]| {
        let mut child = here(args).stdin(Stdio::piped()).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"passphrase")
            .unwrap();
        assert!(child.wait().unwrap().success(), "{args:?}");
    };
    // The local registry, in the guest, wants a login and has no images.
    typed(&["registry", "user", "add", "me", "--password-stdin"]);
    let port = free_port().to_string();
    let mut registry = here(&["registry", "serve", "--port", &port])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(registry.stdout.as_mut().unwrap()),
        &mut line,
    )
    .unwrap();
    assert!(line.contains("listening"), "{line:?}");

    let ui = Ui::start(here(&["ui", "--no-open", "--port", "0"]));
    let address = format!("127.0.0.1:{port}");
    let image = format!("{{\"image\":\"{address}/team/app\"}}");
    let pull = || ui.ask("POST", "/api/images/pull", &image);
    let before = pull();
    typed(&[
        "login",
        "--insecure-registry",
        "-u",
        "me",
        "--password-stdin",
        &address,
    ]);
    let after = pull();
    let _ = Command::new("kill")
        .args(["-TERM", &registry.id().to_string()])
        .status();
    let _ = registry.wait();
    assert_eq!((before.0, after.0), (401, 404), "{} {}", before.1, after.1);
}

#[test]
fn the_browser_interface_says_why_the_vfkit_vm_did_not_start() {
    let vm = Vfkit::new();
    let mut command = vm.bare(&["ui", "--no-open", "--port", "0"]);
    command.env("BOCKER_VFKIT_PATH", vm.temp.path().join("missing"));
    let ui = Ui::start(command);
    let (status, answer) = ui.ask("POST", "/api/machine/start", "{}");
    assert_eq!(status, 500);
    let message = answer["message"].as_str().unwrap();
    assert!(message.contains("missing"), "{message}");
    assert!(!message.starts_with("bocker:"), "{message}");
}

#[test]
fn the_browser_interface_imports_the_wsl_distribution_only_when_asked() {
    let vm = Wsl::new();
    let ui = Ui::start(vm.bare(&["ui", "--no-open", "--port", "0"]));
    assert_eq!(ui.ask("GET", "/api/machine", "").1["state"], "not created");
    assert_eq!(ui.ask("GET", "/api/containers", "").0, 503);
    assert_eq!(vm.count("--import"), 0);
    let (status, started) = ui.ask("POST", "/api/machine/start", "{}");
    assert_eq!(
        (status, &started["state"]),
        (200, &"running".into()),
        "{started}"
    );
    assert_eq!(vm.count("--import"), 1);
}

/// A shell in the VM: what it writes arrives on a stream that stays open.
struct Shell {
    stream: std::net::TcpStream,
    id: String,
    seen: String,
}

impl Shell {
    fn open(ui: &Ui) -> Self {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", ui.port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        let body = r#"{"rows":30,"cols":100,"shareHome":true}"#;
        let (port, key) = (ui.port, &ui.key);
        write!(
            stream,
            "POST /api/shell HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nX-Bocker-Key: {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut shell = Self {
            stream,
            id: String::new(),
            seen: String::new(),
        };
        shell.wait("\r\n\r\n");
        assert!(shell.seen.starts_with("HTTP/1.1 200"), "{}", shell.seen);
        let (_, id) = shell.seen.split_once("X-Bocker-Shell: ").unwrap();
        shell.id = id.lines().next().unwrap().to_owned();
        shell
    }

    /// Reads until `text` appears, and returns what follows it so far.
    fn wait(&mut self, text: &str) -> String {
        let mut buffer = [0; 4096];
        loop {
            if let Some((_, rest)) = self.seen.split_once(text) {
                return rest.to_owned();
            }
            let read = std::io::Read::read(&mut self.stream, &mut buffer).unwrap();
            assert_ne!(read, 0, "ended before {text:?}: {}", self.seen);
            self.seen += &text_lossy(&buffer[..read]);
        }
    }

    fn write(&self, ui: &Ui, text: &str) {
        let body = serde_json::json!({ "id": self.id, "data": text }).to_string();
        let (status, answer) = ui.ask("POST", "/api/shell/input", &body);
        assert_eq!(status, 200, "{answer}");
    }

    /// The shell's own process ID.
    fn pid(&mut self, ui: &Ui) -> u32 {
        self.write(ui, "echo pid=$$.\n");
        loop {
            // The echoed command line has `$$`, the answer a number.
            let found = self.seen.split("pid=").skip(1).find_map(|rest| {
                let (number, _) = rest.split_once('.')?;
                number.parse().ok()
            });
            if let Some(pid) = found {
                return pid;
            }
            let mut buffer = [0; 4096];
            let read = std::io::Read::read(&mut self.stream, &mut buffer).unwrap();
            assert_ne!(read, 0, "{}", self.seen);
            self.seen += &text_lossy(&buffer[..read]);
        }
    }
}

fn text_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn wait_until_gone(pid: u32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    // A finished process that its parent hasn't collected yet is gone too.
    while fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z ")) {
        assert!(
            std::time::Instant::now() < deadline,
            "process {pid} still runs"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn the_browser_interface_opens_a_shell_in_the_vfkit_vm() {
    let vm = Vfkit::new();
    let ui = Ui::start(vm.bare(&["ui", "--no-open", "--port", "0"]));
    // It doesn't start the VM by itself.
    let (status, answer) = ui.ask("POST", "/api/shell", r#"{"rows":30,"cols":100}"#);
    assert_eq!((status, vm.launches().len()), (503, 0), "{answer}");
    assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);

    // The shell reaches the home folder, so it needs the same yes.
    let (status, answer) = ui.ask("POST", "/api/shell", r#"{"rows":30,"cols":100}"#);
    assert_eq!((status, &answer["confirm"]), (409, &"home".into()));
    for size in [
        r#""rows":0,"cols":9"#,
        r#""rows":9"#,
        r#""rows":9,"cols":99999"#,
    ] {
        let body = format!("{{{size},\"shareHome\":true}}");
        assert_eq!(ui.ask("POST", "/api/shell", &body).0, 400, "{size}");
    }

    let mut shell = Shell::open(&ui);
    shell.write(
        &ui,
        "stty size; echo \"$TERM $((40+2))\"; [ \"$PWD\" = \"$HOME\" ] && echo at-ho''me\n",
    );
    shell.wait("30 100");
    shell.wait("xterm-256color 42");
    shell.wait("at-home");
    let size = format!(r#"{{"id":"{}","rows":40,"cols":120}}"#, shell.id);
    assert_eq!(ui.ask("POST", "/api/shell/size", &size).0, 200);
    shell.write(&ui, "stty size\n");
    shell.wait("40 120");

    // Only its own ID reaches it.
    let (status, _) = ui.ask("POST", "/api/shell/input", r#"{"id":"x","data":"exit\n"}"#);
    assert_eq!(status, 404);

    // Closing the page ends the shell and what it runs.
    let pid = shell.pid(&ui);
    shell.write(&ui, "sleep 1234 && echo\n");
    drop(shell);
    wait_until_gone(pid);

    // So does the end of `bocker ui`.
    let mut shell = Shell::open(&ui);
    let pid = shell.pid(&ui);
    drop(ui);
    wait_until_gone(pid);
}

#[test]
fn the_browser_interface_limits_the_shells_and_ends_their_streams() {
    let vm = Vfkit::new();
    let ui = Ui::start(vm.bare(&["ui", "--no-open", "--port", "0"]));
    assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);
    let mut shells: Vec<_> = (0..3).map(|_| Shell::open(&ui)).collect();
    let body = r#"{"rows":30,"cols":100,"shareHome":true}"#;
    let (status, answer) = ui.ask("POST", "/api/shell", body);
    assert_eq!(status, 429, "{answer}");
    let mut last = shells.pop().unwrap();
    // The place of a shell is free as soon as its page sees the end.
    for _ in 0..40 {
        last.write(&ui, "exit\n");
        let mut rest = Vec::new();
        let mut buffer = [0; 4096];
        while !rest.ends_with(b"0\r\n\r\n") {
            let read = std::io::Read::read(&mut last.stream, &mut buffer).unwrap();
            assert_ne!(read, 0, "{}", text_lossy(&rest));
            rest.extend_from_slice(&buffer[..read]);
        }
        last = Shell::open(&ui);
    }

    // Stopping the VM ends the ones that are open, and leaves the page.
    assert_eq!(ui.ask("POST", "/api/machine/stop", "{}").0, 200);
    std::io::Read::read_to_end(&mut last.stream, &mut Vec::new()).unwrap();
    let body = serde_json::json!({ "id": last.id, "data": "x" }).to_string();
    assert_eq!(ui.ask("POST", "/api/shell/input", &body).0, 404);
    assert_eq!(ui.ask("GET", "/api/machine", "").1["state"], "stopped");
}

#[test]
fn the_browser_interface_opens_a_shell_in_the_wsl_distribution() {
    let vm = Wsl::new();
    let ui = Ui::start(vm.bare(&["ui", "--no-open", "--port", "0"]));
    assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);
    let mut shell = Shell::open(&ui);
    let pid = shell.pid(&ui);
    drop(shell);
    wait_until_gone(pid);
}

/// A guest from before 0.35.0, whose Bocker has no `internal-shell`.
fn older_bocker(directory: &Path) -> PathBuf {
    let script = directory.join("older-bocker");
    let text = format!(
        r#"#!/bin/sh
case "$1" in
guest-agent)
    shift
    exec '{BOCKER}' guest-agent --exec "$0" "$@" ;;
internal-shell)
    echo "error: unrecognized subcommand 'internal-shell'" >&2
    exit 2 ;;
esac
exec '{BOCKER}' "$@"
"#
    );
    fs::write(&script, text).unwrap();
    fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    script
}

/// An update of Bocker leaves a running VM as it is, so the page says how to
/// update that too, before it asks anything.
#[test]
fn the_browser_interface_says_when_the_vm_is_too_old_for_a_shell() {
    let vfkit = Vfkit::new();
    let wsl = Wsl::new();
    let args = ["ui", "--no-open", "--port", "0"];
    for (mut command, directory, fix) in [
        (vfkit.bare(&args), vfkit.temp.path(), "bocker machine stop"),
        // Its stop keeps the old distribution.
        (wsl.bare(&args), wsl.temp.path(), "bocker machine rm"),
    ] {
        command.env("STANDIN_BOCKER", older_bocker(directory));
        let ui = Ui::start(command);
        assert_eq!(ui.ask("POST", "/api/machine/start", "{}").0, 200);
        for body in [
            r#"{"rows":30,"cols":100}"#,
            r#"{"rows":30,"cols":100,"shareHome":true}"#,
        ] {
            let (status, answer) = ui.ask("POST", "/api/shell", body);
            assert_eq!(status, 409, "{answer}");
            assert!(answer["confirm"].is_null(), "{answer}");
            let message = answer["message"].as_str().unwrap();
            assert!(message.contains("older Bocker"), "{message}");
            assert!(message.contains(fix), "{message}");
        }
    }
}

#[test]
fn the_browser_interface_needs_a_vm_or_an_address() {
    let home = tempfile::tempdir().unwrap();
    let ui = |args: &[&str], host: Option<&str>| {
        let mut command = Command::new(client_bocker());
        command
            .args(args)
            .env("BOCKER_HOME", home.path())
            .env_remove("BOCKER_MACHINE_DRIVER")
            .env_remove("BOCKER_HOST")
            .envs(host.map(|host| ("BOCKER_HOST", host)));
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        text(&output.stderr)
    };
    // The full build has an engine of its own.
    if client_bocker() != BOCKER {
        assert!(ui(&["ui"], None).contains("no Bocker VM here"));
    }
    for host in ["unix:///x", "vsock://3:1024", "wsl://other", "nonsense"] {
        let refusal = ui(&["ui"], Some(host));
        for part in [host, "unset BOCKER_HOST", "--forward unix:///PATH"] {
            assert!(refusal.contains(part), "{refusal}");
        }
    }
    assert!(ui(&["ui", "--forward", "tcp://x:1"], None).contains("unix:///PATH"));
}

#[test]
fn wsl_commands_import_the_distribution_and_run_in_it() {
    let vm = Wsl::new();
    let created = vm.bare(&["volume", "create", "demo"]).output().unwrap();
    assert!(created.status.success(), "{}", text(&created.stderr));
    assert_eq!(text(&created.stdout), "demo\n");
    assert!(
        text(&created.stderr).contains("Starting the Bocker VM"),
        "{}",
        text(&created.stderr)
    );
    let listed = vm.bare(&["volume", "ls", "-q"]).output().unwrap();
    assert!(listed.status.success(), "{}", text(&listed.stderr));
    assert_eq!(text(&listed.stdout), "demo\n");
    assert!(text(&listed.stderr).is_empty(), "{}", text(&listed.stderr));
    assert_eq!(vm.count("--import"), 1);
}

/// Starts `command` (a service on `socket`), sends each request on its own
/// connection once the socket answers, and stops the service.
fn ask_service(mut command: Command, socket: &Path, requests: &[&[u8]]) -> Vec<String> {
    let mut service = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..600 {
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            break;
        }
        if let Ok(Some(status)) = service.try_wait() {
            let mut stderr = String::new();
            std::io::Read::read_to_string(&mut service.stderr.take().unwrap(), &mut stderr)
                .unwrap();
            panic!("the service exited with {status}: {stderr}");
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut replies = Vec::new();
    for request in requests {
        let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(60)))
            .unwrap();
        stream.write_all(request).unwrap();
        let mut reply = String::new();
        let _ = std::io::Read::read_to_string(&mut stream, &mut reply);
        replies.push(reply);
    }
    let _ = service.kill();
    let _ = service.wait();
    replies
}

/// The wsl.exe calls that ran the guest's relay.
fn relays(vm: &Wsl) -> Vec<Vec<String>> {
    vm.log()
        .into_iter()
        .filter(|line| {
            line.iter()
                .any(|arg| arg == "/usr/local/lib/bocker-guest/wsl-relay")
        })
        .collect()
}

#[test]
fn system_service_forwards_to_the_wsl_distribution_by_default() {
    let vm = Wsl::new();
    let socket = vm.temp.path().join("docker.sock");
    let shares = format!("{}=/mnt/c", vm.temp.path().join("shared").display());
    let mut command = vm.bare(&[
        "system",
        "service",
        "--host",
        &format!("unix://{}", socket.display()),
    ]);
    command.env("BOCKER_SHARES", &shares);
    let body = format!(
        "{{\"Image\":\"alpine\",\"HostConfig\":{{\"Binds\":[\"{}:/data\"]}}}}",
        vm.temp.path().join("elsewhere").display()
    );
    let create = format!(
        "POST /containers/create HTTP/1.1\r\nHost: docker\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let version: &[u8] = b"GET /version HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n";
    let replies = ask_service(command, &socket, &[version, create.as_bytes(), version]);
    assert!(replies[0].starts_with("HTTP/1.1 200"), "{}", replies[0]);
    assert!(replies[0].contains("Bocker"), "{}", replies[0]);
    // The guest applies the shares: a folder outside them is refused there.
    assert!(replies[1].starts_with("HTTP/1.1 400"), "{}", replies[1]);
    assert!(replies[1].contains("Mounts denied"), "{}", replies[1]);
    assert!(replies[2].starts_with("HTTP/1.1 200"), "{}", replies[2]);
    // Each connection is one wsl.exe running the guest's relay for port
    // 2375 with the shares, and the guest's Engine API started once.
    let relays = relays(&vm);
    assert!(relays.len() >= 3, "{relays:?}");
    assert_eq!(
        relays[0],
        strings(&[
            "-d",
            "bocker",
            "-u",
            "root",
            "--exec",
            "/usr/local/lib/bocker-guest/wsl-relay",
            "2375",
            &shares,
        ])
    );
    let log = fs::read_to_string(vm.temp.path().join("run/engine.log")).unwrap();
    assert_eq!(
        log.matches("serving the Docker Engine API").count(),
        1,
        "{log}"
    );
    assert_eq!(vm.count("--import"), 1);
}

#[test]
fn buildkit_serve_forwards_to_the_wsl_distribution_by_default() {
    let vm = Wsl::new();
    let socket = vm.temp.path().join("buildkit.sock");
    let command = vm.bare(&[
        "buildkit",
        "serve",
        "--host",
        &format!("unix://{}", socket.display()),
    ]);
    ask_service(command, &socket, &[]);
    let relays = relays(&vm);
    assert!(!relays.is_empty(), "{:?}", vm.log());
    assert_eq!(relays[0][6], "2376", "{relays:?}");
    // The guest's BuildKit service listens, ready to start buildkitd for a
    // client that sends something.
    assert!(
        vm.temp.path().join("run/buildkit.sock").exists(),
        "{}",
        fs::read_to_string(vm.temp.path().join("run/buildkit.log")).unwrap_or_default()
    );
}

/// A port no one on the host listens on now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The reply to `GET /v2/` at 127.0.0.1:PORT on the host, if anything answers.
fn registry_reply(port: u16) -> Option<String> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"GET /v2/ HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut reply = String::new();
    std::io::Read::read_to_string(&mut stream, &mut reply).ok()?;
    (!reply.is_empty()).then_some(reply)
}

#[test]
fn vfkit_forwards_ports_the_guest_listens_on_to_the_host() {
    let vm = Vfkit::new();
    let port = free_port();
    // A real server in the guest: the local registry, on the guest's own
    // loopback, which the host can't reach by itself.
    let mut registry = vm
        .bare(&["registry", "serve", "--port", &port.to_string()])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(registry.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    assert!(line.contains("Bocker Registry listening"), "{line:?}");
    let mut reply = None;
    for _ in 0..100 {
        reply = registry_reply(port);
        if reply.is_some() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    let reply = reply.unwrap_or_else(|| {
        panic!(
            "nothing answers on host port {port}; forwarder log: {}",
            fs::read_to_string(vm.machine_dir().join("ports.log")).unwrap_or_default()
        )
    });
    assert!(
        reply
            .to_ascii_lowercase()
            .contains("docker-distribution-api-version"),
        "{reply}"
    );
    status_shows(&vm, &format!("127.0.0.1:{port}"));

    // When the guest stops listening, so does the host.
    let _ = Command::new("kill")
        .args(["-TERM", &registry.id().to_string()])
        .status();
    let _ = registry.wait();
    let mut closed = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            closed = true;
            break;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(closed, "host port {port} is still open");

    // The forwarder goes with the VM.
    let forwarder = vm.forwarder().expect("ports.pid");
    assert!(alive(forwarder));
    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
    wait_gone(forwarder);
}

#[test]
fn vfkit_port_forwarding_passes_on_the_end_of_input() {
    let vm = Vfkit::new();
    let port = free_port();
    let booted = vm
        .bare(&["volume", "ls"])
        .env("STANDIN_TCP_COUNT", port.to_string())
        .env("STANDIN_UDP_PID", vm.temp.path().join("udp.pid"))
        .output()
        .unwrap();
    assert!(booted.status.success(), "{}", text(&booted.stderr));
    let mut stream = (0..100)
        .find_map(|_| {
            thread::sleep(std::time::Duration::from_millis(100));
            std::net::TcpStream::connect(("127.0.0.1", port)).ok()
        })
        .expect("the port reaches the host");
    let sent = vec![7; 300_000];
    stream.write_all(&sent).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut reply = String::new();
    std::io::Read::read_to_string(&mut stream, &mut reply).expect("the server saw the end");
    assert_eq!(reply, "300000 bytes");
}

/// Each connection through vfkit can be its last: on a Mac, a burst of 400
/// connections to a published port ended vfkit's accept loop, and then no
/// command reached the VM. So the ports and the commands that follow share
/// the few connections of the start.
#[test]
fn vfkit_port_bursts_and_commands_share_one_vm_connection() {
    let vm = Vfkit::new();
    let port = free_port();
    let bare = |args: &[&str]| {
        let mut command = vm.bare(args);
        command
            .env("STANDIN_ACCEPTS", "12")
            .env("STANDIN_TCP_COUNT", port.to_string())
            .env("STANDIN_UDP_PID", vm.temp.path().join("udp.pid"));
        command
    };
    let booted = bare(&["volume", "ls"]).output().unwrap();
    assert!(booted.status.success(), "{}", text(&booted.stderr));
    let connect = || std::net::TcpStream::connect(("127.0.0.1", port));
    (0..100)
        .find_map(|_| {
            thread::sleep(std::time::Duration::from_millis(100));
            connect().ok()
        })
        .expect("the port reaches the host");
    for _ in 0..400 {
        drop(connect().unwrap());
    }
    // The port still works, also for many clients at once.
    let clients: Vec<_> = (0..50)
        .map(|_| {
            let mut stream = connect().unwrap();
            thread::spawn(move || {
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(20)))
                    .unwrap();
                stream.write_all(&vec![7; 300_000]).unwrap();
                stream.shutdown(std::net::Shutdown::Write).unwrap();
                let mut reply = String::new();
                std::io::Read::read_to_string(&mut stream, &mut reply).unwrap();
                reply
            })
        })
        .collect();
    for client in clients {
        assert_eq!(client.join().unwrap(), "300000 bytes");
    }
    for _ in 0..10 {
        let output = bare(&["volume", "ls"]).output().unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    let log = fs::read_to_string(vm.machine_dir().join("ports.log")).unwrap();
    assert!(!log.contains("can't"), "{log}");
}

/// A UDP port no one on the host uses now.
fn free_udp_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Sends `message` to host port `port` from `socket` until a reply comes.
fn udp_ask(socket: &std::net::UdpSocket, port: u16, message: &[u8]) -> Option<Vec<u8>> {
    socket
        .set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    for _ in 0..100 {
        let _ = socket.send_to(message, ("127.0.0.1", port));
        let mut buffer = [0u8; 2048];
        if let Ok((read, _)) = socket.recv_from(&mut buffer) {
            return Some(buffer[..read].to_vec());
        }
    }
    None
}

#[test]
fn vfkit_forwards_udp_ports_the_guest_listens_on_to_the_host() {
    let vm = Vfkit::new();
    let port = free_udp_port();
    let pid_file = vm.temp.path().join("udp.pid");
    // The command that boots the VM starts a UDP echo server in the guest.
    let booted = vm
        .bare(&["volume", "ls"])
        .env("STANDIN_UDP_ECHO", port.to_string())
        .env("STANDIN_UDP_PID", &pid_file)
        .output()
        .unwrap();
    assert!(booted.status.success(), "{}", text(&booted.stderr));
    let log = || fs::read_to_string(vm.machine_dir().join("ports.log")).unwrap_or_default();
    // Each client is its own flow: replies go back to the one that asked.
    let first = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let second = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    assert_eq!(
        udp_ask(&first, port, b"one").unwrap_or_else(|| panic!("no UDP reply; log: {}", log())),
        b"echo:one"
    );
    assert_eq!(udp_ask(&second, port, b"two").unwrap(), b"echo:two");
    assert_eq!(udp_ask(&first, port, b"three").unwrap(), b"echo:three");
    status_shows(&vm, &format!("127.0.0.1:{port}/udp"));

    // When the guest stops listening, the host lets the port go.
    let echo = fs::read_to_string(&pid_file).unwrap();
    let _ = Command::new("kill").arg(echo.trim()).status();
    let mut freed = false;
    for _ in 0..100 {
        if std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            freed = true;
            break;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(freed, "host UDP port {port} is still taken; log: {}", log());
    let stop = vm.run(&["stop"]);
    assert!(stop.status.success(), "{}", text(&stop.stderr));
}

#[test]
fn machine_start_forwards_ports_too() {
    let vm = Vfkit::new();
    let output = vm.run(&["start"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let forwarder = vm.forwarder().expect("ports.pid after start");
    assert!(alive(forwarder));
    // A forwarder that died is started again by the next command.
    let _ = Command::new("kill")
        .args(["-9", &forwarder.to_string()])
        .status();
    wait_gone(forwarder);
    let output = vm.bare(&["volume", "ls", "-q"]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let again = vm.forwarder().expect("ports.pid");
    assert_ne!(again, forwarder);
    assert!(alive(again));
}

#[test]
fn the_client_build_runs_containers_only_in_the_vm() {
    // Only for the client-only build (cargo build --no-default-features).
    if std::env::var_os("BOCKER_CLIENT_BINARY").is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let release = Release::serve(Guest::current().assets());
    let output = bocker(&temp.path().join("bocker"), None, &release, None)
        .args(["ps"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        "bocker: this Bocker runs containers in the Bocker VM, which runs only on macOS and Windows; set BOCKER_MACHINE_DRIVER to use one here\n"
    );
    let help = bocker(&temp.path().join("bocker"), None, &release, None)
        .args(["--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = text(&help.stdout);
    assert!(help.contains("machine"), "{help}");
    let (_, commands) = help
        .split_once("VM commands:")
        .expect("list VM commands offline");
    for name in [
        "run", "ps", "build", "compose", "images", "logs", "exec", "version", "info", "system",
    ] {
        assert!(
            commands.split_whitespace().any(|word| word == name),
            "{help}"
        );
    }
    assert!(!commands.contains("internal-") && !commands.contains("guest-agent"));
    let version = bocker(&temp.path().join("bocker"), None, &release, None)
        .args(["--version"])
        .output()
        .unwrap();
    assert_eq!(
        text(&version.stdout),
        format!("bocker {}\n", env!("CARGO_PKG_VERSION"))
    );
}

//! `bocker machine`: the managed Linux VM that Bocker on macOS (vfkit) and
//! Windows (WSL2) runs containers in. These tests run the Linux build with
//! `BOCKER_MACHINE_DRIVER` naming a driver, and serve the guest image from a
//! loopback HTTP server.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{Arc, Mutex},
    thread,
};

use sha2::{Digest, Sha256};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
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

/// A small stand-in guest image for this machine's architecture.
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
    format!("bocker-guest-linux-{}-{name}", ARCH.0)
}

fn cache(home: &Path) -> PathBuf {
    home.join("machine/guest")
        .join(format!("{VERSION}-linux-{}", ARCH.0))
}

fn machine(home: &Path, driver: Option<&str>, release: &Release, pin: Option<&str>) -> Command {
    let mut command = Command::new(BOCKER);
    command
        .arg("machine")
        .env_remove("BOCKER_HOST")
        .env_remove("BOCKER_GUEST_SHA256")
        .env_remove("BOCKER_MACHINE_DRIVER")
        .env("BOCKER_HOME", home)
        .env("BOCKER_GUEST_URL", &release.url)
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    if let Some(driver) = driver {
        command.env("BOCKER_MACHINE_DRIVER", driver);
    }
    if let Some(pin) = pin {
        command.env("BOCKER_GUEST_SHA256", pin);
    }
    command
}

fn fails_with(output: &Output, message: &str) {
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stderr));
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
            "the guest image manifest has SHA-256 {}, but this Bocker expects {wrong}",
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
            "{} has SHA-256 {}, not {} as the guest image manifest says",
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
        &format!("the guest image is for Bocker 0.0.1, not {VERSION}"),
    );

    let foreign = Guest::new(VERSION, "linux/riscv64");
    let release = Release::serve(foreign.assets());
    let output = machine(temp.path(), Some("vfkit"), &release, Some(&foreign.pin()))
        .arg("fetch")
        .output()
        .unwrap();
    fails_with(
        &output,
        &format!("the guest image is for linux/riscv64, not {}", ARCH.1),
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
        "this Bocker build has no pinned guest image; set BOCKER_GUEST_SHA256 to the SHA-256 of its manifest.json",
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

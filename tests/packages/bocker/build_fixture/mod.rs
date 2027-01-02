//! A store with a stand-in runtime and a base image, for tests that build
//! Dockerfiles with `RUN` steps.
//!
//! The real youki needs cgroups this host may not have, so a stand-in
//! runtime does what matters here: it enters new user and mount
//! namespaces, makes the spec's bind and tmpfs mounts inside the root
//! filesystem, as youki does, then runs the process chrooted there. The
//! image holds the host's `/bin/sh` and the libraries it needs, so the
//! tests use shell builtins only.
#![allow(dead_code)] // each suite uses a part
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

const RUNTIME: &str = r#"#!/usr/bin/python3
import ctypes, json, os, subprocess, sys

args = sys.argv[1:]
assert args[0] == "--root"
command, rest = args[2], args[3:]
if command == "state":
    print('{"status":"stopped"}')
if command != "run":
    sys.exit(0)
bundle = rest[rest.index("--bundle") + 1]
spec = json.load(open(os.path.join(bundle, "config.json")))
libc = ctypes.CDLL(None, use_errno=True)
users, groups = spec["linux"]["uidMappings"], spec["linux"]["gidMappings"]
if len(users) > 1:
    # Other users than root need the tools that map them.
    start, started = os.pipe()
    helper = os.fork()
    if not helper:
        os.read(start, 1)
        for tool, ranges in (("newuidmap", users), ("newgidmap", groups)):
            ids = [str(r[key]) for r in ranges for key in ("containerID", "hostID", "size")]
            subprocess.run([tool, str(os.getppid()), *ids], check=True)
        os._exit(0)
    CLONE_NEWNS, CLONE_NEWUSER = 0x20000, 0x10000000
    assert libc.unshare(CLONE_NEWUSER | CLONE_NEWNS) == 0
    os.write(started, b"u")
    assert os.waitpid(helper, 0)[1] == 0
elif not os.environ.get("FAKE_UNSHARED"):
    os.environ["FAKE_UNSHARED"] = "1"
    os.execvp("unshare", ["unshare", "-Urm", "--", sys.executable] + sys.argv)
if os.environ.get("FAKE_SPEC"):
    json.dump(spec, open(os.environ["FAKE_SPEC"], "w"))
MS_RDONLY, MS_REMOUNT, MS_BIND, MS_REC, MS_PRIVATE = 1, 32, 4096, 16384, 1 << 18

def mount(source, target, kind, flags, data):
    encode = lambda text: text.encode() if text else None
    if libc.mount(encode(source), encode(target), encode(kind), flags, encode(data)):
        error = ctypes.get_errno()
        sys.exit(f"mount {source} on {target}: {os.strerror(error)}")

mount("none", "/", None, MS_REC | MS_PRIVATE, None)
rootfs = os.path.join(bundle, spec["root"]["path"])
for entry in spec.get("mounts", []):
    destination = entry["destination"]
    if destination.split("/")[1] in ("proc", "sys", "dev") and destination != "/dev/pipes":
        continue
    target = os.path.join(rootfs, destination.lstrip("/"))
    options = entry.get("options", [])
    if entry.get("type") == "tmpfs":
        os.makedirs(target, exist_ok=True)
        data = ",".join(o for o in options if o.startswith(("size=", "mode=")))
        mount("tmpfs", target, "tmpfs", 0, data)
    elif "bind" in options or "rbind" in options:
        source = entry["source"]
        if os.path.isdir(source):
            os.makedirs(target, exist_ok=True)
        else:
            os.makedirs(os.path.dirname(target), exist_ok=True)
            if not os.path.exists(target):
                open(target, "a").close()
        mount(source, target, None, MS_BIND | MS_REC, None)
        if "ro" in options:
            mount("none", target, None, MS_BIND | MS_REMOUNT | MS_RDONLY, None)
process = spec["process"]
os.chroot(rootfs)
os.chdir(process.get("cwd") or "/")
env = dict(e.split("=", 1) for e in process.get("env", []))
os.execve(process["args"][0], process["args"], env)
"#;

pub struct Fixture {
    pub temp: tempfile::TempDir,
    pub bin: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // Bocker runs youki from its own directory.
        let source = Path::new(BOCKER);
        let bin = tempfile::tempdir_in(source.parent().unwrap())
            .unwrap()
            .keep();
        fs::hard_link(source, bin.join("bocker")).unwrap();
        fs::write(bin.join("youki"), RUNTIME).unwrap();
        fs::set_permissions(bin.join("youki"), fs::Permissions::from_mode(0o700)).unwrap();
        let fixture = Self { temp, bin };
        // A base image with the host's shell and the libraries it loads.
        let tools = fixture.path("tools");
        for file in shell_files() {
            let target = tools.join(file.strip_prefix("/").unwrap());
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(&file, &target).unwrap();
        }
        let mut dockerfile = String::from("FROM scratch\n");
        for top in fs::read_dir(&tools).unwrap() {
            let name = top.unwrap().file_name().into_string().unwrap();
            if name != "Dockerfile" {
                dockerfile.push_str(&format!("COPY {name} /{name}\n"));
            }
        }
        fs::write(tools.join("Dockerfile"), dockerfile).unwrap();
        fixture.ok(&["build", "-t", "tools:1", tools.to_str().unwrap()]);
        fixture
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    pub fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(self.bin.join("bocker"))
            .env("BOCKER_HOME", self.path("store"))
            .envs(env.iter().copied())
            .args(args)
            .output()
            .unwrap()
    }

    pub fn ok(&self, args: &[&str]) -> String {
        self.ok_with(args, &[])
    }

    pub fn ok_with(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let result = self.run(args, env);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8_lossy(&result.stdout).into_owned()
    }

    pub fn fails(&self, args: &[&str]) -> String {
        let result = self.run(args, &[]);
        assert!(!result.status.success(), "{args:?} succeeded");
        String::from_utf8_lossy(&result.stderr).into_owned()
    }

    /// The files in an image's last layer, by path, with their contents.
    pub fn layer(&self, image: &str) -> BTreeMap<String, Vec<u8>> {
        let saved = self.path(&format!("{}.tar", image.replace([':', '/'], "_")));
        self.ok(&["save", "-o", saved.to_str().unwrap(), image]);
        let files = entries(&fs::read(&saved).unwrap());
        let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        let layer = manifest[0]["Layers"].as_array().unwrap().last().unwrap();
        entries(&files[layer.as_str().unwrap()])
    }

    /// The mode, user and group of the files in an image's last layer.
    pub fn headers(&self, image: &str) -> BTreeMap<String, (u32, u64, u64)> {
        let saved = self.path("headers.tar");
        self.ok(&["save", "-o", saved.to_str().unwrap(), image]);
        let files = entries(&fs::read(&saved).unwrap());
        let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        let layer = manifest[0]["Layers"].as_array().unwrap().last().unwrap();
        let mut headers = BTreeMap::new();
        let mut archive = tar::Archive::new(files[layer.as_str().unwrap()].as_slice());
        for entry in archive.entries().unwrap() {
            let entry = entry.unwrap();
            let header = entry.header();
            headers.insert(
                entry
                    .path()
                    .unwrap()
                    .to_string_lossy()
                    .trim_start_matches("./")
                    .to_owned(),
                (
                    header.mode().unwrap() & 0o7777,
                    header.uid().unwrap(),
                    header.gid().unwrap(),
                ),
            );
        }
        headers
    }

    pub fn env(&self, image: &str) -> Vec<String> {
        let inspected: Value =
            serde_json::from_str(&self.ok(&["image", "inspect", image])).unwrap();
        serde_json::from_value(inspected[0]["Config"]["Env"].clone()).unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.bin);
    }
}

pub fn entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in tar::Archive::new(bytes).entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry
            .path()
            .unwrap()
            .to_string_lossy()
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned();
        let mut body = Vec::new();
        entry.read_to_end(&mut body).unwrap();
        files.insert(name, body);
    }
    files
}

pub fn shell_files() -> Vec<PathBuf> {
    program_files("/bin/sh")
}

/// A host program and the libraries `ldd` says it loads, at the paths it
/// loads them from (copying follows symlinks).
pub fn program_files(program: &str) -> Vec<PathBuf> {
    let listed = Command::new("ldd").arg(program).output().unwrap();
    let mut files = vec![PathBuf::from(program)];
    for word in String::from_utf8_lossy(&listed.stdout).split_whitespace() {
        if word.starts_with('/') {
            files.push(PathBuf::from(word));
        }
    }
    files
}

pub fn text(files: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8_lossy(
        files
            .get(name)
            .unwrap_or_else(|| panic!("{name} not in layer: {:?}", files.keys())),
    )
    .trim_end()
    .to_owned()
}

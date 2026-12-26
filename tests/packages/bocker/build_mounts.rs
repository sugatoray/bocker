//! `RUN --mount` and `RUN --network` in the builder.
//!
//! The real youki needs cgroups this host may not have, so a stand-in
//! runtime does what matters here: it enters new user and mount
//! namespaces, makes the spec's bind and tmpfs mounts inside the root
//! filesystem, as youki does, then runs the process chrooted there. The
//! image holds the host's `/bin/sh` and the libraries it needs, so the
//! tests use shell builtins only.
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");

const RUNTIME: &str = r#"#!/usr/bin/python3
import ctypes, json, os, sys

args = sys.argv[1:]
assert args[0] == "--root"
command, rest = args[2], args[3:]
if command == "state":
    print('{"status":"stopped"}')
if command != "run":
    sys.exit(0)
if not os.environ.get("FAKE_UNSHARED"):
    os.environ["FAKE_UNSHARED"] = "1"
    os.execvp("unshare", ["unshare", "-Urm", "--", sys.executable] + sys.argv)
bundle = rest[rest.index("--bundle") + 1]
spec = json.load(open(os.path.join(bundle, "config.json")))
libc = ctypes.CDLL(None, use_errno=True)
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
    if destination.split("/")[1] in ("proc", "sys", "dev"):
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

struct Fixture {
    temp: tempfile::TempDir,
    bin: PathBuf,
}

impl Fixture {
    fn new() -> Self {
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

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(self.bin.join("bocker"))
            .env("BOCKER_HOME", self.path("store"))
            .envs(env.iter().copied())
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        self.ok_with(args, &[])
    }

    fn ok_with(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let result = self.run(args, env);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8_lossy(&result.stdout).into_owned()
    }

    fn fails(&self, args: &[&str]) -> String {
        let result = self.run(args, &[]);
        assert!(!result.status.success(), "{args:?} succeeded");
        String::from_utf8_lossy(&result.stderr).into_owned()
    }

    /// The files in an image's last layer, by path, with their contents.
    fn layer(&self, image: &str) -> BTreeMap<String, Vec<u8>> {
        let saved = self.path(&format!("{}.tar", image.replace([':', '/'], "_")));
        self.ok(&["save", "-o", saved.to_str().unwrap(), image]);
        let files = entries(&fs::read(&saved).unwrap());
        let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        let layer = manifest[0]["Layers"].as_array().unwrap().last().unwrap();
        entries(&files[layer.as_str().unwrap()])
    }

    fn env(&self, image: &str) -> Vec<String> {
        let inspected: Value =
            serde_json::from_str(&self.ok(&["image", "inspect", image])).unwrap();
        let inspected = if inspected.is_array() {
            inspected[0].clone()
        } else {
            inspected
        };
        serde_json::from_value(inspected["config"]["config"]["Env"].clone()).unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.bin);
    }
}

fn entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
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

/// `/bin/sh` and the libraries `ldd` says it loads, at the paths it loads
/// them from (copying follows symlinks).
fn shell_files() -> Vec<PathBuf> {
    let listed = Command::new("ldd").arg("/bin/sh").output().unwrap();
    let mut files = vec![PathBuf::from("/bin/sh")];
    for word in String::from_utf8_lossy(&listed.stdout).split_whitespace() {
        if word.starts_with('/') {
            files.push(PathBuf::from(word));
        }
    }
    files
}

fn text(files: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8_lossy(
        files
            .get(name)
            .unwrap_or_else(|| panic!("{name} not in layer: {:?}", files.keys())),
    )
    .trim_end()
    .to_owned()
}

#[test]
fn run_mounts_bind_cache_tmpfs_secret_and_ssh() {
    let f = Fixture::new();
    let context = f.path("context");
    fs::create_dir_all(context.join("ctx")).unwrap();
    fs::write(context.join("ctx/in.txt"), "from-context\n").unwrap();
    fs::write(context.join("stage.txt"), "from-stage\n").unwrap();
    fs::write(f.path("token"), "s3cret\n").unwrap();
    let agent = f.path("agent.sock");
    let _listener = UnixListener::bind(&agent).unwrap();
    fs::write(
        context.join("Dockerfile"),
        r#"FROM tools:1 AS data
COPY stage.txt /data/stage.txt
FROM tools:1
RUN --mount=type=bind,source=ctx,target=/ctx read line < /ctx/in.txt; echo "bind:$line" > /result-bind
RUN --mount=source=ctx,target=/ctx if (echo x > /ctx/new) 2>/dev/null; then echo writable; else echo readonly; fi > /result-ro
RUN --mount=type=bind,source=ctx,target=/ctx,rw echo x > /ctx/new && echo ok > /result-rw
RUN --mount=type=bind,from=data,source=/data,target=/d read line < /d/stage.txt; echo "from:$line" > /result-from
RUN --mount=type=cache,target=/cache echo hit >> /cache/count
RUN --mount=type=cache,target=/cache echo hit >> /cache/count
RUN --mount=type=cache,id=/cache,target=/elsewhere,sharing=locked n=0; while read l; do n=$((n+1)); done < /elsewhere/count; echo $n > /result-cache
RUN --mount=type=tmpfs,target=/scratch,size=1m echo x > /scratch/f && echo ok > /result-tmpfs
RUN --mount=type=secret,id=token read s < /run/secrets/token; echo "secret:$s" > /result-secret
RUN --mount=type=secret,id=apikey,env=KEY echo "env:$KEY" > /result-env
RUN --mount=type=secret,id=missing if [ -e /run/secrets/missing ]; then echo present; else echo absent; fi > /result-missing
RUN --mount=type=ssh if [ -S "$SSH_AUTH_SOCK" ]; then echo "$SSH_AUTH_SOCK"; fi > /result-ssh
RUN --network=none --mount=type=tmpfs,target=/t echo ok > /result-net
"#,
    )
    .unwrap();
    let secret = format!("id=token,src={}", f.path("token").display());
    let ssh = format!("default={}", agent.display());
    let dir = context.to_str().unwrap();
    f.ok_with(
        &[
            "build",
            "-t",
            "mounts:1",
            "--secret",
            &secret,
            "--secret",
            "id=apikey,env=API_KEY",
            "--ssh",
            &ssh,
            dir,
        ],
        &[("API_KEY", "k3y")],
    );
    let layer = f.layer("mounts:1");
    assert_eq!(text(&layer, "result-bind"), "bind:from-context");
    assert_eq!(text(&layer, "result-ro"), "readonly");
    assert_eq!(text(&layer, "result-rw"), "ok");
    // Writes to a read-write bind are thrown away.
    assert!(!context.join("ctx/new").exists());
    assert_eq!(text(&layer, "result-from"), "from:from-stage");
    assert_eq!(text(&layer, "result-cache"), "2");
    assert_eq!(text(&layer, "result-tmpfs"), "ok");
    assert_eq!(text(&layer, "result-secret"), "secret:s3cret");
    assert_eq!(text(&layer, "result-env"), "env:k3y");
    assert_eq!(text(&layer, "result-missing"), "absent");
    assert_eq!(text(&layer, "result-ssh"), "/run/buildkit/ssh_agent.0");
    assert_eq!(text(&layer, "result-net"), "ok");
    // Mount points the RUN needed leave nothing in the image, and the
    // mounted content and secrets never reach it.
    for gone in [
        "ctx",
        "d",
        "cache",
        "elsewhere",
        "scratch",
        "t",
        "run/secrets",
        "run/buildkit",
    ] {
        assert!(!layer.contains_key(gone), "{gone} left in the layer");
    }
    assert!(!layer.values().any(|body| body.starts_with(b"s3cret")));
    let env = f.env("mounts:1");
    assert!(
        !env.iter()
            .any(|e| e.starts_with("KEY=") || e.starts_with("SSH_AUTH_SOCK=")),
        "{env:?}"
    );

    // The cache outlives the build.
    fs::write(
        context.join("Dockerfile"),
        "FROM tools:1\nRUN --mount=type=cache,target=/cache n=0; while read l; do n=$((n+1)); done < /cache/count; echo $n > /count\n",
    )
    .unwrap();
    f.ok(&["build", "-t", "again:1", dir]);
    assert_eq!(text(&f.layer("again:1"), "count"), "2");
}

#[test]
fn run_options_are_checked() {
    let f = Fixture::new();
    let context = f.path("context");
    fs::create_dir_all(&context).unwrap();
    let dir = context.to_str().unwrap();
    for (run, message) in [
        (
            "RUN --mount=type=secret,id=gone,required=true echo",
            "secret gone is required but was not given",
        ),
        (
            "RUN --mount=type=ssh,required=true echo",
            "ssh agent default is required but was not given",
        ),
        (
            "RUN --mount=type=bind,source=../outside,target=/x echo",
            "outside the build context",
        ),
        (
            "RUN --mount=type=nfs,target=/x echo",
            "unsupported mount type nfs",
        ),
        ("RUN --mount=type=bind,source=. echo", "requires a target"),
        (
            "RUN --mount=type=cache,target=/c,sharing=odd echo",
            "invalid sharing",
        ),
        (
            "RUN --network=bridge echo",
            "unsupported RUN --network bridge",
        ),
        (
            "RUN --security=insecure echo",
            "--security=insecure is not supported",
        ),
        ("RUN --bogus echo", "unsupported RUN option --bogus"),
    ] {
        fs::write(context.join("Dockerfile"), format!("FROM tools:1\n{run}\n")).unwrap();
        let stderr = f.fails(&["build", "-t", "fails:1", dir]);
        assert!(stderr.contains(message), "{run}: {stderr}");
    }
    let stderr = f.fails(&["build", "--secret", "src=/nowhere", "-t", "fails:1", dir]);
    assert!(stderr.contains("--secret requires id="), "{stderr}");
}

#[test]
fn builder_prune_clears_unused_cache_mounts() {
    let f = Fixture::new();
    let context = f.path("context");
    fs::create_dir_all(context.join("signal")).unwrap();
    let dir = context.to_str().unwrap();
    let probe = |tag: &str| -> String {
        fs::write(
            context.join("Dockerfile"),
            "FROM tools:1\nRUN --mount=type=cache,target=/cache \
             if [ -e /cache/data ]; then echo kept; else echo gone; fi > /state\n",
        )
        .unwrap();
        f.ok(&["build", "-t", tag, dir]);
        text(&f.layer(tag), "state")
    };
    fs::write(
        context.join("Dockerfile"),
        "FROM tools:1\nRUN --mount=type=cache,target=/cache echo x > /cache/data\n\
         RUN --mount=type=cache,id=other,target=/o echo y > /o/data\n",
    )
    .unwrap();
    f.ok(&["build", "-t", "fill:1", dir]);
    assert_eq!(probe("probe:1"), "kept");

    // Without -f it asks first; anything but y keeps the cache.
    let declined = Command::new(f.bin.join("bocker"))
        .env("BOCKER_HOME", f.path("store"))
        .args(["builder", "prune"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(declined.status.success());
    let prompt = String::from_utf8_lossy(&declined.stdout);
    assert!(
        prompt.contains("WARNING! This will remove all dangling build cache."),
        "{prompt}"
    );
    assert_eq!(probe("probe:2"), "kept");

    // An until filter keeps caches used more recently.
    let kept = f.ok(&["builder", "prune", "-f", "--filter", "until=1h"]);
    assert!(kept.contains("Total reclaimed space: 0B"), "{kept}");
    assert_eq!(probe("probe:3"), "kept");

    // A cache a running build uses is left alone.
    fs::write(
        context.join("Dockerfile"),
        "FROM tools:1\nRUN --mount=type=cache,id=busy,target=/b \
         --mount=type=bind,source=signal,target=/signal \
         echo on > /b/running; until [ -e /signal/go ]; do :; done\n",
    )
    .unwrap();
    let mut busy = Command::new(f.bin.join("bocker"))
        .env("BOCKER_HOME", f.path("store"))
        .args(["build", "-t", "busy:1", dir])
        .spawn()
        .unwrap();
    let caches = f.path("store/build-cache");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !fs::read_dir(&caches)
        .unwrap()
        .any(|entry| entry.unwrap().path().join("running").exists())
    {
        assert!(
            std::time::Instant::now() < deadline,
            "busy build never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let pruned = f.ok(&["builder", "prune", "-a", "-f"]);
    assert!(pruned.contains("Deleted build cache objects:"), "{pruned}");
    let deleted = pruned
        .lines()
        .filter(|l| l.len() == 25 && l.chars().all(|c| c.is_ascii_hexdigit()))
        .count();
    assert_eq!(deleted, 2, "{pruned}");
    assert!(
        fs::read_dir(&caches)
            .unwrap()
            .any(|entry| entry.unwrap().path().join("running").exists()),
        "the cache in use was removed"
    );
    fs::write(context.join("signal/go"), "").unwrap();
    assert!(busy.wait().unwrap().success());
    assert_eq!(probe("probe:4"), "gone");

    let all = f.ok(&["builder", "prune", "-f"]);
    assert!(all.contains("Deleted build cache objects:"), "{all}");
    assert!(!all.contains("Total reclaimed space: 0B"), "{all}");
    let stderr = f.fails(&["builder", "prune", "-f", "--filter", "bogus=1"]);
    assert!(stderr.contains("invalid filter"), "{stderr}");
}

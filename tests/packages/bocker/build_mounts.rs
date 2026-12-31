//! `RUN --mount`, `RUN --network` and the layer cache in the builder.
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
        serde_json::from_value(inspected[0]["Config"]["Env"].clone()).unwrap_or_default()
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

fn shell_files() -> Vec<PathBuf> {
    program_files("/bin/sh")
}

/// A host program and the libraries `ldd` says it loads, at the paths it
/// loads them from (copying follows symlinks).
fn program_files(program: &str) -> Vec<PathBuf> {
    let listed = Command::new("ldd").arg(program).output().unwrap();
    let mut files = vec![PathBuf::from(program)];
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
fn run_steps_on_the_host_network_get_its_resolver() {
    let f = Fixture::new();
    let context = f.path("app");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("mine.conf"), "nameserver 192.0.2.1\n").unwrap();
    // Steps can write to the file, as in Docker, but that isn't kept.
    let resolver = "while read -r line; do echo \"$line\"; done < /etc/resolv.conf";
    fs::write(
        context.join("Dockerfile"),
        format!(
            "FROM tools:1\n\
             RUN {resolver} > /host; echo changed > /etc/resolv.conf\n\
             RUN --mount=type=bind,source=mine.conf,target=/etc/resolv.conf {resolver} > /mine\n\
             RUN --network=none test ! -e /etc/resolv.conf\n"
        ),
    )
    .unwrap();
    let app = context.to_str().unwrap();
    f.ok(&["build", "--network", "host", "-t", "app:1", app]);

    let files = f.layer("app:1");
    let host = fs::read_to_string("/etc/resolv.conf").unwrap();
    let words = |text: &str| -> Vec<String> { text.split_whitespace().map(Into::into).collect() };
    assert_eq!(words(&text(&files, "host")), words(&host));
    assert_eq!(text(&files, "mine"), "nameserver 192.0.2.1");
    assert!(!files.keys().any(|name| name.contains("resolv.conf")));
}

/// Files as Git and editors on Windows write them.
#[test]
fn windows_line_endings_build_the_same_image() {
    let f = Fixture::new();
    let context = f.path("app");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("keep.txt"), "keep").unwrap();
    fs::write(context.join("secret.txt"), "secret").unwrap();
    let dockerfile = "# A comment\n\
        FROM tools:1\n\
        COPY . /app/\n\
        ENV WORD=hello\n\
        RUN echo one > /out; \\\n  # inside the command\n  echo $WORD >> /out\n\
        HEALTHCHECK --interval=5s --retries=3 \\\n  CMD wget -q http://127.0.0.1/\n\
        CMD [\"/bin/sh\", \\\n  \"-c\", \"exit\"]\n";
    let app = context.to_str().unwrap();
    let build = |tag: &str, start: &str, end: &str| {
        for (name, text) in [
            ("Dockerfile", dockerfile),
            (".dockerignore", "secret.txt\n.dockerignore\nDockerfile\n"),
        ] {
            let text = format!("{start}{}", text.replace('\n', end));
            fs::write(context.join(name), text).unwrap();
        }
        f.ok(&["build", "--no-cache", "-t", tag, app]);
        let inspected: Value = serde_json::from_str(&f.ok(&["image", "inspect", tag])).unwrap();
        (f.layer(tag), inspected[0]["Config"].clone())
    };

    let unix = build("unix:1", "", "\n");
    assert_eq!(unix.0["out"], b"one\nhello\n");
    assert!(unix.0.contains_key("app/keep.txt"));
    assert!(!unix.0.contains_key("app/secret.txt"));
    assert_eq!(
        unix.1["Healthcheck"]["Test"][1],
        "wget -q http://127.0.0.1/"
    );
    assert_eq!(build("windows:1", "", "\r\n"), unix);
    // Some editors, and PowerShell 5.1, also start a UTF-8 file with a mark.
    assert_eq!(build("marked:1", "\u{feff}", "\r\n"), unix);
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
    // Two caches, and the steps of the builds so far.
    assert!(deleted > 2, "{pruned}");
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

/// A build context whose Dockerfile the layer cache tests rewrite.
struct Project<'a> {
    f: &'a Fixture,
    context: PathBuf,
}

impl<'a> Project<'a> {
    fn new(f: &'a Fixture) -> Self {
        let context = f.path("project");
        fs::create_dir_all(&context).unwrap();
        Self { f, context }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.context.join(name), text).unwrap();
    }

    /// Builds `dockerfile` as `tag`, returning the steps taken from the cache.
    fn build(&self, dockerfile: &str, tag: &str, options: &[&str]) -> Vec<String> {
        self.write("Dockerfile", dockerfile);
        let mut args = vec!["build", "-t", tag];
        args.extend(options);
        args.push(self.context.to_str().unwrap());
        let result = self.f.run(&args, &[]);
        let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(result.status.success(), "{stderr}");
        stderr
            .lines()
            .filter_map(|line| line.strip_prefix("Using cache: Step "))
            .map(|step| step.split_once(" : ").unwrap().1.to_owned())
            .collect()
    }

    fn id(&self, image: &str) -> String {
        let inspected: Value =
            serde_json::from_str(&self.f.ok(&["image", "inspect", image])).unwrap();
        let inspected = inspected.get(0).cloned().unwrap_or(inspected);
        inspected["Id"]
            .as_str()
            .unwrap_or_else(|| panic!("no id in {inspected}"))
            .to_owned()
    }

    /// The text of a file in the image, such as a count from [`counted`].
    fn stamp(&self, image: &str, name: &str) -> String {
        text(&self.f.layer(image), name)
    }
}

/// A `RUN` that writes how often steps like it ran, counted in a cache mount.
fn counted(target: &str) -> String {
    format!(
        "RUN --mount=type=cache,target=/count n=0; \
         [ -e /count/n ] && read n < /count/n; n=$((n+1)); echo $n > /count/n; echo $n > {target}"
    )
}

#[test]
fn unchanged_steps_come_from_the_layer_cache() {
    let f = Fixture::new();
    let p = Project::new(&f);
    p.write("a", "one");
    p.write("b", "one");
    let (early, late) = (counted("/early"), counted("/late"));
    let dockerfile = |label: &str| {
        format!(
            "FROM tools:1\nLABEL v={label}\nCOPY a /a\n{early}\nCOPY b /b\n{late}\nWORKDIR /w\n"
        )
    };
    assert_eq!(p.build(&dockerfile("1"), "c:1", &[]), [""; 0]);
    assert_eq!(
        (p.stamp("c:1", "early"), p.stamp("c:1", "late")),
        ("1".into(), "2".into())
    );

    // Nothing changed: every step is reused, and so is the image.
    let hits = p.build(&dockerfile("1"), "c:2", &[]);
    assert_eq!(
        hits,
        [
            "COPY a /a",
            &early[..],
            "COPY b /b",
            &late[..],
            "WORKDIR /w"
        ]
    );
    assert_eq!(p.id("c:1"), p.id("c:2"));

    // A new modification time alone, or a label, changes no files.
    p.write("a", "one");
    assert_eq!(p.build(&dockerfile("2"), "c:3", &[]).len(), 5);
    assert_ne!(p.id("c:1"), p.id("c:3"));
    assert_eq!(p.stamp("c:3", "late"), "2");

    // A changed file reruns its step and the later ones only.
    p.write("b", "two");
    assert_eq!(
        p.build(&dockerfile("1"), "c:4", &[]),
        ["COPY a /a", &early[..]]
    );
    assert_eq!(
        (p.stamp("c:4", "early"), p.stamp("c:4", "late")),
        ("1".into(), "3".into())
    );
    assert_eq!(p.stamp("c:4", "b"), "two");

    // So does a changed mode.
    fs::set_permissions(p.context.join("b"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(p.build(&dockerfile("1"), "c:5", &[]).len(), 2);

    // --no-cache runs everything, and later builds start from its results.
    assert_eq!(p.build(&dockerfile("1"), "c:6", &["--no-cache"]), [""; 0]);
    let fresh = p.stamp("c:6", "early");
    assert_ne!(fresh, "1");
    assert_eq!(p.build(&dockerfile("1"), "c:7", &[]).len(), 5);
    assert_eq!(p.stamp("c:7", "early"), fresh);
    assert_eq!(p.id("c:6"), p.id("c:7"));

    // Files .dockerignore leaves out don't matter.
    p.write(".dockerignore", "tree/skip\n");
    fs::create_dir(p.context.join("tree")).unwrap();
    p.write("tree/keep", "1");
    p.write("tree/skip", "1");
    let tree = "FROM tools:1\nCOPY tree /tree\n";
    p.build(tree, "t:1", &[]);
    p.write("tree/skip", "2");
    assert_eq!(p.build(tree, "t:2", &[]).len(), 1);
    p.write("tree/keep", "2");
    assert_eq!(p.build(tree, "t:3", &[]).len(), 0);
    // Excluding a file already cached is still refused.
    p.write(".dockerignore", "a\n");
    p.write("Dockerfile", "FROM tools:1\nCOPY a /a\n");
    let stderr = f.fails(&["build", "-t", "t:4", p.context.to_str().unwrap()]);
    assert!(stderr.contains("excluded by .dockerignore"), "{stderr}");
}

#[test]
fn what_a_run_step_sees_is_part_of_its_cache_key() {
    let f = Fixture::new();
    let p = Project::new(&f);
    let run = counted("/n");
    let after = |before: &str| format!("FROM tools:1\nARG A\n{before}\n{run}\n");
    p.build(&after("ENV E=1"), "e:1", &[]);
    assert_eq!(p.build(&after("ENV E=1"), "e:2", &[]).len(), 1);
    assert_eq!(p.build(&after("ENV E=2"), "e:3", &[]).len(), 0);
    assert_eq!(
        p.build(&after("ENV E=1"), "e:4", &["--build-arg", "A=x"])
            .len(),
        0
    );
    assert_eq!(
        p.build(&after("ENV E=1"), "e:5", &["--build-arg", "A=x"])
            .len(),
        1
    );
    assert_eq!(
        p.build(&after("ENV E=1"), "e:6", &["--network", "host"])
            .len(),
        0
    );
    // Predefined proxies don't change the result, as in Docker.
    assert_eq!(
        p.build(&after("ENV E=1"), "e:7", &["--build-arg", "HTTP_PROXY=p"])
            .len(),
        1
    );
    assert_eq!(
        p.build(&after("CMD [\"x\"]\nEXPOSE 80"), "e:8", &[]).len(),
        0
    );
    assert_eq!(
        p.build(&after("CMD [\"y\"]\nEXPOSE 81"), "e:9", &[]).len(),
        1
    );

    // A bind mount counts by content; a secret doesn't count at all.
    p.write("input", "one");
    p.write("key", "s3cret-value");
    let secret = format!("id=k,src={}", p.context.join("key").display());
    let mounts = "FROM tools:1\nRUN --mount=type=bind,source=input,target=/i \
                  --mount=type=secret,id=k read a < /i; read b < /run/secrets/k; echo $a ${#b} > /o\n";
    p.build(mounts, "m:1", &["--secret", &secret]);
    assert_eq!(p.stamp("m:1", "o"), "one 12");
    p.write("key", "other");
    assert_eq!(p.build(mounts, "m:2", &["--secret", &secret]).len(), 1);
    p.write("input", "two");
    assert_eq!(p.build(mounts, "m:3", &["--secret", &secret]).len(), 0);
    assert_eq!(p.stamp("m:3", "o"), "two 5");
    for entry in fs::read_dir(f.path("store/build-cache/layers")).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(
            !bytes.windows(12).any(|w| w == b"s3cret-value"),
            "secret stored"
        );
    }
}

#[test]
fn stages_use_the_layer_cache() {
    let f = Fixture::new();
    let p = Project::new(&f);
    p.write("src", "one");
    let (make, last) = (counted("/made"), counted("/last"));
    let dockerfile = format!(
        "FROM tools:1 AS make\nCOPY src /src\n{make}\nFROM make AS more\n{last}\n\
         FROM tools:1\nCOPY --from=make /made /src /out/\nCOPY --from=more /last /last\n"
    );
    p.build(&dockerfile, "s:1", &[]);
    assert_eq!(p.build(&dockerfile, "s:2", &[]).len(), 5);
    assert_eq!(p.id("s:1"), p.id("s:2"));
    // A stage rerun with another result reaches the stages that use it,
    // though their instructions are the same.
    p.build(&dockerfile, "make:1", &["--no-cache", "--target", "make"]);
    assert_eq!(p.build(&dockerfile, "s:3", &[]).len(), 2);
    assert_eq!(
        (p.stamp("s:3", "out/made"), p.stamp("s:3", "last")),
        ("3".into(), "4".into())
    );
    p.write("src", "two");
    assert_eq!(p.build(&dockerfile, "s:4", &[]).len(), 0);
    assert_eq!(p.stamp("s:4", "out/src"), "two");
}

/// Every entry's kind, mode, owner, link target and content.
type Details = BTreeMap<String, (u8, u32, u64, u64, String, Vec<u8>)>;

fn details(f: &Fixture, image: &str) -> Details {
    let saved = f.path("details.tar");
    f.ok(&["save", "-o", saved.to_str().unwrap(), image]);
    let files = entries(&fs::read(&saved).unwrap());
    let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    let layer = &files[manifest[0]["Layers"][0].as_str().unwrap()];
    let mut found = Details::new();
    for entry in tar::Archive::new(&layer[..]).entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().display().to_string();
        let mut body = Vec::new();
        entry.read_to_end(&mut body).unwrap();
        let link = entry
            .link_name()
            .unwrap()
            .unwrap_or_default()
            .display()
            .to_string();
        let header = entry.header();
        found.insert(
            name.trim_start_matches("./")
                .trim_end_matches('/')
                .to_owned(),
            (
                header.entry_type().as_byte(),
                header.mode().unwrap(),
                header.uid().unwrap(),
                header.gid().unwrap(),
                link,
                body,
            ),
        );
    }
    // The root directory's own mode isn't part of a layer.
    found.remove("");
    found.remove(".");
    found
}

#[test]
fn replayed_steps_leave_the_same_files() {
    let f = Fixture::new();
    let p = Project::new(&f);
    // Real tools, for changes the shell can't make itself.
    let tools = p.context.join("bin");
    for program in ["rm", "chmod", "ln", "mkdir", "mv"] {
        for file in program_files(&format!("/bin/{program}")) {
            let target = tools.join(file.strip_prefix("/").unwrap());
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(&file, &target).unwrap();
        }
    }
    fs::create_dir_all(p.context.join("tree/dir/deep")).unwrap();
    for name in ["gone", "kept", "swap", "same", "dir/deep/x", "dir/y"] {
        p.write(&format!("tree/{name}"), name);
    }
    let dockerfile = "FROM tools:1\nCOPY bin /\nCOPY --chown=7:8 tree /t\nWORKDIR /t\n\
        RUN set -e; rm gone; rm -r dir; echo f > dir; rm swap; mkdir -p swap/in; echo s > swap/in/s; \
        echo b > bit; chmod 4755 bit; mkdir sticky; chmod 1777 sticky; ln -s kept link; ln kept hard; \
        mkdir closed; echo c > closed/c; chmod 555 closed\n\
        RUN echo more >> hard; mv swap/in moved; ln -sf same link\n\
        COPY --chown=9 tree/same /t/same\nCOPY --chown=5 tree/kept /t/new/\n";
    p.build(dockerfile, "r:1", &[]);
    let expected = details(&f, "r:1");
    assert_eq!(expected["t/bit"].1 & 0o7777, 0o4755);
    // One file with two names, which keeps its owner.
    assert_eq!(expected["t/hard"].5, b"keptmore\n");
    assert_eq!(expected["t/kept"].4, "./t/hard");
    for name in ["t/hard", "t/kept"] {
        assert_eq!((expected[name].2, expected[name].3), (7, 8), "{name}");
    }
    assert_eq!(expected["t/same"].2, 9);
    assert!(!expected.contains_key("t/gone"));
    f.ok(&["rmi", "r:1"]);
    // The image is gone, so its files are put together from the cache.
    assert_eq!(p.build(dockerfile, "r:2", &[]).len(), 7);
    let replayed = details(&f, "r:2");
    for (name, entry) in &expected {
        assert_eq!(replayed.get(name), Some(entry), "{name}");
    }
    assert_eq!(replayed.len(), expected.len());

    // A damaged cache costs a rebuild, not the build.
    f.ok(&["rmi", "r:2"]);
    for entry in fs::read_dir(f.path("store/build-cache/layers")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "tar") {
            fs::write(&path, "damaged").unwrap();
        }
    }
    p.write("Dockerfile", dockerfile);
    let result = f.run(&["build", "-t", "r:3", p.context.to_str().unwrap()], &[]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(stderr.contains("[Warning]"), "{stderr}");
    assert_eq!(details(&f, "r:3"), expected);
}

#[test]
fn steps_the_cache_cannot_keep_still_build() {
    let f = Fixture::new();
    let p = Project::new(&f);
    for program in ["mkfifo", "rm"] {
        for file in program_files(&format!("/bin/{program}")) {
            let target = p.context.join("bin").join(file.strip_prefix("/").unwrap());
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(&file, &target).unwrap();
        }
    }
    let count = counted("/n");
    // A layer can't hold a named pipe, but a later step may remove it.
    let dockerfile = format!(
        "FROM tools:1 AS pipe\nCOPY bin /\nRUN mkfifo /pipe\nRUN rm /pipe\n{count}\n\
         FROM pipe\nCOPY --from=pipe /n /copy\n"
    );
    p.build(&dockerfile, "p:1", &[]);
    assert_eq!(p.build(&dockerfile, "p:2", &[]), ["COPY bin /"]);
    let layer = f.layer("p:2");
    assert_eq!(
        (text(&layer, "n"), text(&layer, "copy")),
        ("2".into(), "2".into())
    );
    assert!(!layer.contains_key("pipe"));
}

#[test]
fn downloads_count_by_content() {
    let f = Fixture::new();
    let p = Project::new(&f);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for (body, stream) in ["one", "one", "two"].iter().zip(server.incoming()) {
            use std::io::Write;
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    let dockerfile = format!("FROM scratch\nADD {url} /f\n");
    let local = ["--build-arg", "NO_PROXY=127.0.0.1"];
    assert_eq!(p.build(&dockerfile, "u:1", &local).len(), 0);
    assert_eq!(p.build(&dockerfile, "u:2", &local).len(), 1);
    assert_eq!(p.build(&dockerfile, "u:3", &local).len(), 0);
    assert_eq!(p.stamp("u:3", "f"), "two");
}

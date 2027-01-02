//! The options of `pull`, `push`, `load`, `save`, `image inspect` and
//! `images`, and the table of `images`. The expected text and statuses are
//! those of Docker 29.10.2, except where Bocker has its own words.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::fd::FromRawFd,
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
};

use serde_json::{Value, json};

#[path = "image_options/multi_platform.rs"]
mod multi_platform;
#[path = "image_options/platform_api.rs"]
mod platform_api;

const ONLY_REPOSITORY: &str = "tag can't be used with --all-tags/-a";

/// Stores and a registry on this computer.
struct Scene {
    root: tempfile::TempDir,
}

impl Scene {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// A command that uses the named store.
    fn command(&self, store: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
        command
            .args(args)
            .env("BOCKER_HOME", self.path(store))
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .env("DOCKER_CONFIG", self.path("no-docker-config"))
            .env_remove("NO_COLOR")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, store: &str, args: &[&str]) -> Output {
        self.command(store, args).output().unwrap()
    }

    fn ok(&self, store: &str, args: &[&str]) -> String {
        let result = self.run(store, args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    /// Checks that a command fails with status 1 and this message.
    fn refused(&self, store: &str, args: &[&str], message: &str) -> String {
        let result = self.run(store, args);
        let error = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{args:?}: {error}");
        assert!(error.contains(message), "{args:?}: {error}");
        String::from_utf8(result.stdout).unwrap()
    }

    /// Imports an image with one file of `size` bytes, and returns its ID.
    fn image(&self, store: &str, tag: &str, platform: &str, size: usize) -> String {
        let archive = self.path("rootfs.tar");
        let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(size as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "file", &vec![b'x'; size][..])
            .unwrap();
        tar.finish().unwrap();
        let archive = archive.to_str().unwrap();
        let id = self.ok(store, &["import", "--platform", platform, archive, tag]);
        id.trim().to_owned()
    }

    fn tags(&self, store: &str) -> Vec<String> {
        let listed = self.ok(store, &["images", "--format", "{{.Repository}}:{{.Tag}}"]);
        let mut tags: Vec<_> = listed.lines().map(str::to_owned).collect();
        tags.sort();
        tags
    }

    fn with_password(&self, store: &str, args: &[&str]) {
        let mut child = self
            .command(store, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(b"fixture-password\n").unwrap();
        drop(input);
        assert!(child.wait().unwrap().success());
    }

    /// Starts a registry, and logs the stores in to it.
    fn registry(&self, stores: &[&str]) -> Registry {
        self.with_password(
            "registry",
            &["registry", "user", "add", "builder", "--password-stdin"],
        );
        let mut child = self
            .command("registry", &["registry", "serve", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let host = line.trim().rsplit("//").next().unwrap().to_owned();
        let registry = Registry { child, host };
        for store in stores {
            self.with_password(
                store,
                &[
                    "login",
                    "--insecure-registry",
                    "-u",
                    "builder",
                    "--password-stdin",
                    &registry.host,
                ],
            );
        }
        registry
    }
}

struct Registry {
    child: Child,
    host: String,
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const PUSH: [&str; 2] = ["push", "--insecure-registry"];
const PULL: [&str; 2] = ["pull", "--insecure-registry"];

#[test]
fn push_and_pull_take_all_tags_of_a_repository_and_quiet() {
    let scene = Scene::new();
    let registry = scene.registry(&["source", "target", "quiet"]);
    let app = format!("{}/team/app", registry.host);
    let tag = |name: &str| format!("{app}:{name}");
    scene.image("source", &tag("one"), "linux/amd64", 1);
    scene.image("source", &tag("two"), "linux/amd64", 2);
    scene.image("source", &format!("{app}-other:x"), "linux/amd64", 3);

    // All tags of this repository, and no other.
    let pushed = scene.ok("source", &[&PUSH[..], &["-a", &app]].concat());
    let lines: Vec<_> = pushed.lines().collect();
    assert_eq!(lines.len(), 2, "{pushed}");
    assert!(lines[0].starts_with(&format!("Pushed {} (sha256:", tag("one"))));
    assert!(lines[1].starts_with(&format!("Pushed {} (sha256:", tag("two"))));

    let pulled = scene.ok("target", &[&PULL[..], &["--all-tags", &app]].concat());
    assert_eq!(
        pulled,
        format!("Pulled {}\nPulled {}\n", tag("one"), tag("two"))
    );
    assert_eq!(scene.tags("target"), [tag("one"), tag("two")]);

    // Quiet prints only the name.
    assert_eq!(
        scene.ok("source", &[&PUSH[..], &["-q", &tag("one")]].concat()),
        format!("{}\n", tag("one"))
    );
    assert_eq!(
        scene.ok("source", &[&PUSH[..], &["-aq", &app]].concat()),
        format!("{app}\n")
    );
    assert_eq!(
        scene.ok("quiet", &[&PULL[..], &["--quiet", &tag("two")]].concat()),
        format!("{}\n", tag("two"))
    );
    assert_eq!(scene.tags("quiet"), [tag("two")]);
    assert_eq!(
        scene.ok(
            "quiet",
            &["image", "pull", "--insecure-registry", "-aq", &app]
        ),
        format!("{app}\n")
    );
    assert_eq!(scene.tags("quiet"), [tag("one"), tag("two")]);

    // A tag or digest doesn't go with all tags.
    let pinned = format!("{app}@sha256:{}", "a".repeat(64));
    for name in [&tag("one"), &pinned] {
        for command in [PUSH, PULL] {
            scene.refused(
                "source",
                &[&command[..], &["-a", name]].concat(),
                ONLY_REPOSITORY,
            );
        }
    }
    let missing = format!("{}/team/none", registry.host);
    scene.refused(
        "source",
        &[&PUSH[..], &["-a", &missing]].concat(),
        &format!("an image does not exist locally with the tag: {missing}"),
    );
    scene.refused("source", &[&PULL[..], &["-a", &missing]].concat(), "404");
}

/// Answers each request with the body of its path, and a `Link` header if it
/// has one. Ends with the process.
fn serve(answers: impl FnOnce(&str) -> Vec<(String, Vec<u8>, Option<String>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let answers = answers(&host);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().unwrap().unwrap();
            // Read the headers too, or closing resets the connection.
            lines.find(|line| line.as_ref().unwrap().is_empty());
            let path = request.split(' ').nth(1).unwrap();
            let (status, body, link) = match answers.iter().find(|(known, ..)| known == path) {
                Some((_, body, link)) => ("200 OK", &body[..], link.as_deref()),
                None => ("404 Not Found", &b""[..], None),
            };
            let link = link.map_or(String::new(), |link| format!("Link: {link}\r\n"));
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\n{link}Content-Length: {length}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
    });
    host
}

#[test]
fn pull_reads_every_page_of_a_tag_list_and_chooses_the_platform_of_each() {
    let scene = Scene::new();
    scene.image("source", "app", "linux/arm64", 1);
    let archive = scene.path("oci.tar");
    let save = ["save", "--format", "oci", "-o", archive.to_str().unwrap()];
    scene.ok("source", &[&save[..], &["app"]].concat());
    // The files of the archive are what a registry serves.
    let mut files = Vec::new();
    for entry in tar::Archive::new(fs::File::open(archive).unwrap())
        .entries()
        .unwrap()
    {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().to_str().unwrap().to_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        files.push((name, bytes));
    }
    let index = &files
        .iter()
        .find(|(name, _)| name == "index.json")
        .unwrap()
        .1;
    let mut index: Value = serde_json::from_slice(index).unwrap();
    // The list also has an entry for a platform that nobody asks for.
    let mut other = index["manifests"][0].clone();
    other["platform"] = json!({"os": "linux", "architecture": "s390x"});
    other["digest"] = format!("sha256:{}", "0".repeat(64)).into();
    index["manifests"].as_array_mut().unwrap().insert(0, other);
    let index = serde_json::to_vec(&index).unwrap();

    let host = serve(|host| {
        let at = |path: &str| format!("/v2/app/{path}");
        let next = |link: String| Some(format!("<{link}>; rel=\"next\""));
        let list = |tags: &str| format!("{{\"name\":\"app\",\"tags\":{tags}}}").into_bytes();
        let mut answers = vec![
            (
                at("tags/list?n=100"),
                list(r#"["one"]"#),
                next(at("tags/list?last=one")),
            ),
            (
                at("tags/list?last=one"),
                list("null"),
                next(format!("http://{host}{}", at("tags/list?last=two"))),
            ),
            (at("tags/list?last=two"), list(r#"["three"]"#), None),
            (at("manifests/one"), index.clone(), None),
            (at("manifests/three"), index, None),
            (
                "/v2/away/tags/list?n=100".to_owned(),
                list(r#"["one"]"#),
                next("http://127.0.0.1:1/v2/away/tags/list".to_owned()),
            ),
            ("/v2/empty/tags/list?n=100".to_owned(), list("null"), None),
        ];
        for (name, bytes) in files {
            if let Some(digest) = name.strip_prefix("blobs/sha256/") {
                for kind in ["manifests", "blobs"] {
                    answers.push((at(&format!("{kind}/sha256:{digest}")), bytes.clone(), None));
                }
            }
        }
        answers
    });
    let app = format!("{host}/app");
    let all = [&PULL[..], &["-aq", "--platform", "linux/arm64"]].concat();
    assert_eq!(
        scene.ok("target", &[&all[..], &[&app]].concat()),
        format!("{app}\n")
    );
    assert_eq!(
        scene.tags("target"),
        [format!("{app}:one"), format!("{app}:three")]
    );
    scene.refused(
        "target",
        &[&PULL[..], &["-a", "--platform", "linux/386", &app]].concat(),
        "image has no linux/386 manifest",
    );
    // A list can't send Bocker to another registry.
    scene.refused(
        "target",
        &[&all[..], &[&format!("{host}/away")]].concat(),
        "registry tag list link points to a different origin",
    );
    scene.refused(
        "target",
        &[&all[..], &[&format!("{host}/empty")]].concat(),
        "the registry has no tags of",
    );
}

#[test]
fn push_save_and_inspect_refuse_another_platform() {
    let scene = Scene::new();
    let registry = scene.registry(&["source"]);
    let app = format!("{}/team/app:1", registry.host);
    let id = scene.image("source", &app, "linux/arm64", 1);
    let refusal = |platform: &str| {
        format!(
            "image with reference {app} was found but does not provide the specified platform ({platform})"
        )
    };

    let platform = |value| ["--platform", value, app.as_str()];
    scene.refused(
        "source",
        &[&PUSH[..], &platform("linux/amd64")].concat(),
        &refusal("linux/amd64"),
    );
    // Nothing was published.
    scene.refused("source", &[&PULL[..], &[&app]].concat(), "404");
    scene.ok("source", &[&PUSH[..], &platform("linux/arm64/v8")].concat());

    let output = scene.path("image.tar");
    let save = |platform| {
        let output = output.to_str().unwrap();
        ["save", "-o", output, "--platform", platform, app.as_str()]
    };
    scene.refused("source", &save("linux/amd64"), &refusal("linux/amd64"));
    assert!(!output.exists());
    scene.refused(
        "source",
        &save("linux/amd64,linux/s390x"),
        &refusal("linux/amd64, linux/s390x"),
    );
    // One of several is enough, and an empty list asks for none.
    for platforms in ["linux/amd64,linux/arm64", "linux/arm64", ""] {
        scene.ok("source", &save(platforms));
        fs::remove_file(&output).unwrap();
    }
    scene.ok(
        "source",
        &[&save("linux/amd64")[..], &["--platform", "linux/arm64"]].concat(),
    );
    assert!(output.exists());

    let inspect = |args: &[&'static str]| [&["image", "inspect"], args, &[app.as_str()]].concat();
    let text = scene.ok("source", &inspect(&["--platform", "linux/arm64"]));
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(found[0]["Id"], id.as_str());
    let printed = scene.refused(
        "source",
        &inspect(&["--platform", "linux/amd64"]),
        &refusal("linux/amd64"),
    );
    assert_eq!(printed, "[]\n");
    // The other images are still shown.
    scene.image("source", "other", "linux/amd64", 2);
    let args = ["-f", "{{.Architecture}}", "--platform", "amd64", "other"];
    let printed = scene.refused("source", &inspect(&args), &refusal("linux/amd64"));
    assert_eq!(printed, "amd64\n");

    for command in [
        &[&PUSH[..], &platform("a/b/c/d")].concat()[..],
        &save("a/b/c/d"),
        &inspect(&["--platform", "a/b/c/d"]),
    ] {
        let printed = scene.refused("source", command, "invalid platform \"a/b/c/d\"");
        assert_eq!(printed, "");
    }
}

#[test]
fn load_takes_quiet_and_names_an_untagged_image_by_id() {
    let scene = Scene::new();
    let id = scene.image("source", "app:1", "linux/amd64", 1);
    let archive = scene.path("image.tar");
    let archive = archive.to_str().unwrap();
    scene.ok("source", &["save", "-o", archive, "app:1"]);
    for quiet in ["-q", "--quiet"] {
        assert_eq!(
            scene.ok("target", &["load", quiet, "-i", archive]),
            "Loaded image: app:1\n"
        );
    }
    scene.ok("source", &["save", "-o", archive, &id]);
    assert_eq!(
        scene.ok("target", &["load", "-i", archive]),
        format!("Loaded image ID: {id}\n")
    );
}

/// A store with two tags of one image that a container uses, another image,
/// and an untagged one. Returns the IDs in this order.
fn listed(scene: &Scene) -> [String; 3] {
    let used = scene.image("store", "web:10", "linux/amd64", 1_500_000);
    scene.ok("store", &["tag", "web:10", "registry.example.com/web:2"]);
    scene.ok("store", &["create", "--name", "box", "web:10", "/file"]);
    let untagged = scene.image("store", "app:x", "linux/amd64", 20);
    let other = scene.image("store", "app:x", "linux/amd64", 2000);
    [used, other, untagged]
}

/// The size of an image's stored files, as the table shows it.
fn content_size(scene: &Scene, id: &str) -> String {
    let store = scene.path("store");
    let index: Value =
        serde_json::from_slice(&fs::read(store.join("images.json")).unwrap()).unwrap();
    let layers = index["images"][id]["layers"].as_array().unwrap();
    let layers = layers
        .iter()
        .map(|l| store.join("layers").join(l.as_str().unwrap()));
    let config = store.join("configs").join(&id[7..]);
    let bytes: u64 = layers
        .chain([config])
        .map(|path| fs::metadata(path).unwrap().len())
        .sum();
    let (value, unit) = match bytes {
        1_000_000.. => (bytes as f64 / 1e6, "MB"),
        _ => (bytes as f64 / 1e3, "kB"),
    };
    let value = format!("{value:.2}");
    format!(
        "{}{unit}",
        value.trim_end_matches('0').trim_end_matches('.')
    )
}

#[test]
fn images_has_the_table_of_docker_29() {
    let scene = Scene::new();
    let [used, other, untagged] = listed(&scene);
    let short = |id: &str| id[7..19].to_owned();
    let row = |name: &str, id: &str, size: &str, extra: &str| {
        let content = content_size(&scene, id);
        format!(
            "{name:<26}   {}   {size:>10}   {content:>12}   {extra:<5}\n",
            short(id)
        )
    };
    let tagged = [
        format!(
            "{:<26}   ID             DISK USAGE   CONTENT SIZE   EXTRA\n",
            "IMAGE"
        ),
        row("app:x", &other, "2kB", ""),
        row("registry.example.com/web:2", &used, "1.5MB", "U"),
        row("web:10", &used, "1.5MB", "U"),
    ]
    .concat();
    assert_eq!(scene.ok("store", &["images"]), tagged);
    assert_eq!(scene.ok("store", &["image", "ls"]), tagged);
    let all = tagged.clone() + &row("<untagged>", &untagged, "20B", "");
    assert_eq!(scene.ok("store", &["images", "-a"]), all);
    assert_eq!(scene.ok("store", &["image", "list", "--all"]), all);

    // The columns are as wide as the names that are shown.
    let empty = "IMAGE   ID             DISK USAGE   CONTENT SIZE   EXTRA\n";
    assert_eq!(scene.ok("store", &["images", "nope"]), empty);
    let dangling = scene.ok("store", &["images", "-f", "dangling=true"]);
    assert_eq!(dangling.lines().count(), 2, "{dangling}");
    assert!(dangling.contains(&format!("\n<untagged>   {}", short(&untagged))));
}

#[test]
fn images_hides_untagged_images_without_all_in_every_format() {
    let scene = Scene::new();
    let [used, other, untagged] = listed(&scene);
    let ids = |args: &[&str]| {
        let args = [&["images", "--no-trunc"], args].concat();
        let listed = scene.ok("store", &args);
        let mut ids: Vec<_> = listed.lines().map(str::to_owned).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    let sorted = |ids: &[&String]| {
        let mut ids: Vec<_> = ids.iter().map(|id| id.to_string()).collect();
        ids.sort();
        ids
    };
    let tagged = sorted(&[&used, &other]);
    let all = sorted(&[&used, &other, &untagged]);
    for format in [&["-q"][..], &["--format", "{{.ID}}"]] {
        assert_eq!(ids(format), tagged);
        assert_eq!(ids(&[format, &["-a"]].concat()), all);
        let filter = [format, &["-f", "dangling=true"]].concat();
        assert_eq!(ids(&filter), sorted(&[&untagged]));
        let filter = [format, &["-a", "-f", "dangling=false"]].concat();
        assert_eq!(ids(&filter), tagged);
    }

    // These keep the older table.
    for (option, rows) in [
        (&["--no-trunc"][..], 4),
        (&["--digests"], 4),
        (&["--format", "table"], 4),
        (&["--digests", "-a"], 5),
    ] {
        let table = scene.ok("store", &[&["images"], option].concat());
        assert!(table.starts_with("REPOSITORY "), "{table}");
        assert_eq!(table.lines().count(), rows, "{table}");
    }
}

/// The output of a command whose standard output is a terminal.
fn in_terminal(command: &mut Command, columns: u16) -> String {
    let (mut master, mut slave) = (-1, -1);
    let size = libc::winsize {
        ws_row: 24,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size,
        )
    };
    assert_eq!(opened, 0);
    let (mut master, slave) =
        unsafe { (fs::File::from_raw_fd(master), fs::File::from_raw_fd(slave)) };
    assert!(command.stdout(slave).status().unwrap().success());
    // The command still holds the other end, and reading ends without it.
    command.stdout(Stdio::null());
    let mut output = Vec::new();
    let _ = master.read_to_end(&mut output);
    String::from_utf8(output).unwrap().replace("\r\n", "\n")
}

#[test]
fn images_fits_a_terminal() {
    let scene = Scene::new();
    let [_, other, _] = listed(&scene);
    let mut command = scene.command("store", &["images"]);
    let text = in_terminal(command.env("NO_COLOR", "1"), 70);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], format!("{}Info ->  U In Use", " ".repeat(53)));
    // 70 columns leave 19 for the names, so a longer one gets its own line.
    assert!(lines[1].starts_with("IMAGE                 ID  "), "{text}");
    assert!(lines[2].starts_with(&format!("app:x                 {}", &other[7..19])));
    assert_eq!(lines[3], "registry.example.com/web:2");
    assert!(lines[4].starts_with(&" ".repeat(22)) && lines[4].ends_with("   U    "));

    let text = in_terminal(&mut scene.command("store", &["images", "app"]), 70);
    assert!(
        text.contains("\u{1b}[34m\u{1b}[1mapp:x\u{1b}[0m   \u{1b}[39m"),
        "{text:?}"
    );
}

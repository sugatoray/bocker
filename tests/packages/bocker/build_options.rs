//! Options of `bocker build`, a Dockerfile or a build context from stdin, and
//! `.dockerignore`. The expected results come from `docker build` 29.10.2.
use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

mod build_fixture;
use build_fixture::*;

/// A context with these files, whose content is their path.
fn context(f: &Fixture, files: &[&str]) -> String {
    let context = f.path("context");
    for file in files {
        let file = context.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            file.strip_prefix(&context).unwrap().to_str().unwrap(),
        )
        .unwrap();
    }
    context.to_str().unwrap().to_owned()
}

/// `bocker ARGS < input`
fn with_input(f: &Fixture, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(f.bin.join("bocker"))
        .env("BOCKER_HOME", f.path("store"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The build can fail before it reads everything.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn refusal(output: &Output) -> String {
    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The files below `/r` in an image, and folders with nothing in them.
fn copied(f: &Fixture, image: &str) -> String {
    let files: Vec<_> = f
        .headers(image)
        .into_keys()
        .filter_map(|path| Some(path.strip_prefix("r/")?.trim_end_matches('/').to_owned()))
        .filter(|path| !path.is_empty())
        .collect();
    let holds = |folder: &str| {
        let folder = format!("{folder}/");
        files.iter().any(|path| path.starts_with(&folder))
    };
    let shown: Vec<_> = files.iter().filter(|path| !holds(path)).cloned().collect();
    shown.join(" ")
}

const COPY: &str = "FROM tools:1\nCOPY . /r/\n";

#[test]
fn dockerignore_follows_dockers_rules() {
    let f = Fixture::new();
    let dir = context(
        &f,
        &["a.md", "b.txt", "x/c.md", "x/y/e.md", "x/y/f.txt", "z/g"],
    );
    let root = f.path("context");
    fs::write(root.join("Dockerfile"), COPY).unwrap();
    symlink("x/y/f.txt", root.join("link")).unwrap();
    let all = "Dockerfile a.md b.txt link x/c.md x/y/e.md x/y/f.txt z/g";
    for (ignore, expected) in [
        ("", format!(".dockerignore {all}")),
        // A name without a folder is at the top only.
        (
            "*.md",
            ".dockerignore Dockerfile b.txt link x/c.md x/y/e.md x/y/f.txt z/g".into(),
        ),
        (
            "**/*.md\n.dockerignore",
            "Dockerfile b.txt link x/y/f.txt z/g".into(),
        ),
        // What is taken back can be in a folder that is left out.
        ("*\n!x/y", "x/y/e.md x/y/f.txt".into()),
        (
            "/x\n!x/y/f.txt\n#z",
            ".dockerignore Dockerfile a.md b.txt link x/y/f.txt z/g".into(),
        ),
    ] {
        fs::write(root.join(".dockerignore"), ignore).unwrap();
        f.ok(&["build", "-t", "ignore:1", &dir]);
        assert_eq!(copied(&f, "ignore:1"), expected, "{ignore:?}");
    }
    fs::write(
        root.join(".dockerignore"),
        "*
!x/y",
    )
    .unwrap();
    let build = |line: &str| {
        fs::write(root.join("Dockerfile"), format!("FROM tools:1\n{line}\n")).unwrap();
        f.run(&["build", "-t", "ignore:2", &dir], &[])
    };
    for (line, expected) in [
        ("COPY x /r/", "y/e.md y/f.txt"),
        ("COPY x/* /r/", "e.md f.txt"),
    ] {
        stdout(&build(line));
        assert_eq!(copied(&f, "ignore:2"), expected, "{line}");
    }
    for source in ["x/c.md", "z", "link"] {
        let error = refusal(&build(&format!("COPY {source} /r/")));
        assert!(error.contains("excluded by .dockerignore"), "{error}");
    }
    // `RUN --mount` sees the same files.
    let line = "RUN --mount=target=/m,rw : > /out; \
                for f in /m/* /m/x/* /m/x/y/*; do echo $f >> /out; done";
    stdout(&build(line));
    let listed = text(&f.layer("ignore:2"), "out").replace('\n', " ");
    assert_eq!(listed, "/m/x /m/x/y /m/x/y/e.md /m/x/y/f.txt");
    assert!(String::from_utf8_lossy(&build(line).stderr).contains("Using cache"));
    fs::write(root.join("z/g"), "changed, but not visible").unwrap();
    assert!(String::from_utf8_lossy(&build(line).stderr).contains("Using cache"));
    fs::write(root.join("x/y/f.txt"), "changed").unwrap();
    assert!(!String::from_utf8_lossy(&build(line).stderr).contains("Using cache"));
}

#[test]
fn a_dockerfile_can_have_an_ignore_file_of_its_own() {
    let f = Fixture::new();
    let dir = context(&f, &["a.md", "b.txt"]);
    let root = f.path("context");
    fs::write(root.join(".dockerignore"), "*.md\n.d*\n").unwrap();
    fs::write(f.path("Other"), COPY).unwrap();
    let other = f.path("Other");
    let build = || {
        f.ok(&["build", "-t", "own:1", "-f", other.to_str().unwrap(), &dir]);
        copied(&f, "own:1")
    };
    assert_eq!(build(), "b.txt");
    fs::write(f.path("Other.dockerignore"), "*.txt\n").unwrap();
    assert_eq!(build(), ".dockerignore a.md");
    fs::write(f.path("Other.dockerignore"), "").unwrap();
    assert_eq!(build(), ".dockerignore a.md b.txt");
}

#[test]
fn quiet_prints_only_the_image_id() {
    let f = Fixture::new();
    let dir = context(&f, &["a"]);
    let dockerfile = f.path("context/Dockerfile");
    fs::write(
        &dockerfile,
        "FROM tools:1\nMAINTAINER me\nRUN echo noise; echo more >&2\nCOPY *.nope /r/\n",
    )
    .unwrap();
    let ids = [
        f.run(&["build", "-q", "-t", "quiet:1", &dir], &[]),
        f.run(&["build", "--quiet", "--no-cache", &dir], &[]),
    ];
    for (output, image) in ids.iter().zip(["quiet:1", ""]) {
        let id = stdout(output);
        assert!(id.starts_with("sha256:") && id.len() == 72, "{id:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
        if !image.is_empty() {
            let image: Value = serde_json::from_str(&f.ok(&["image", "inspect", image])).unwrap();
            assert_eq!(image[0]["Id"], id.trim_end());
        }
    }
    // The output of a step that fails says why.
    fs::write(
        &dockerfile,
        "FROM tools:1\nRUN echo noise; echo why >&2; exit 3\n",
    )
    .unwrap();
    let output = f.run(&["build", "-q", &dir], &[]);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert!(refusal(&output).contains("noise\nwhy\n"));
}

#[test]
fn iidfile_gets_the_image_id() {
    let f = Fixture::new();
    let dir = context(&f, &["a"]);
    let dockerfile = f.path("context/Dockerfile");
    fs::write(&dockerfile, COPY).unwrap();
    let file = f.path("iid");
    let id = f.ok(&["build", "-q", "--iidfile", file.to_str().unwrap(), &dir]);
    assert_eq!(fs::read_to_string(&file).unwrap(), id.trim_end());
    assert!(!fs::read_to_string(&file).unwrap().ends_with('\n'));
    let missing = f.path("missing/iid");
    let error = f.fails(&["build", "--iidfile", missing.to_str().unwrap(), &dir]);
    assert!(error.contains("writing image ID file"), "{error}");
    // No ID of an earlier build stays after a failure.
    fs::write(&dockerfile, "FROM tools:1\nCOPY nope /\n").unwrap();
    f.fails(&["build", "--iidfile", file.to_str().unwrap(), &dir]);
    assert!(!file.exists());
}

#[test]
fn reads_the_dockerfile_from_stdin() {
    let f = Fixture::new();
    let dir = context(&f, &["a.md", "b.txt", ".dockerignore"]);
    fs::write(f.path("context/.dockerignore"), "*.md\n.d*\n").unwrap();
    let id = stdout(&with_input(
        &f,
        &["build", "-q", "-t", "stdin:1", "-f", "-", &dir],
        COPY.as_bytes(),
    ));
    assert!(id.starts_with("sha256:"), "{id}");
    assert_eq!(copied(&f, "stdin:1"), "b.txt");
    // Without a context, there are no files to copy.
    let dockerfile = b"FROM tools:1\nRUN echo hi > /hi\n";
    stdout(&with_input(
        &f,
        &["build", "-t", "stdin:2", "-"],
        dockerfile,
    ));
    assert_eq!(text(&f.layer("stdin:2"), "hi"), "hi");
    let build = |args: &[&str], input: &[u8]| {
        let args: Vec<_> = ["build"].iter().chain(args).copied().collect();
        refusal(&with_input(&f, &args, input))
    };
    let error = build(&["-"], b"FROM tools:1\nCOPY a.md /\n");
    assert!(error.contains("Dockerfile:2: COPY"), "{error}");
    for (args, expected) in [
        (
            ["-f", "-", "-"],
            "can't use stdin for both build context and dockerfile",
        ),
        (
            ["-f", "x", "-"],
            "both stdin and flag correspond to Dockerfiles",
        ),
    ] {
        let error = build(&args, dockerfile);
        assert!(error.contains(expected), "{error}");
    }
    for args in [&["-"][..], &["-f", "-", &dir]] {
        let error = build(args, b"");
        assert!(error.contains("the Dockerfile cannot be empty"), "{error}");
    }
}

#[test]
fn reads_an_archive_as_the_context_from_stdin() {
    let f = Fixture::new();
    context(&f, &["a.md", "b.txt", "c/d"]);
    let root = f.path("context");
    fs::write(root.join("Dockerfile"), COPY).unwrap();
    fs::write(root.join("c/Other"), "FROM tools:1\nCOPY a.md /r/\n").unwrap();
    fs::write(root.join(".dockerignore"), "*.md\n.d*\nc/O*\nD*").unwrap();
    fs::write(root.join("c/Other.dockerignore"), "b.txt\n").unwrap();
    symlink("/etc/hostname", root.join("outside")).unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    archive.follow_symlinks(false);
    archive.append_dir_all(".", &root).unwrap();
    let plain = archive.into_inner().unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&plain).unwrap();
    for archive in [&plain, &gzip.finish().unwrap()] {
        stdout(&with_input(&f, &["build", "-t", "tar:1", "-"], archive));
        assert_eq!(copied(&f, "tar:1"), "b.txt c/d outside");
    }
    for file in ["c/Other", "/c/../c/Other", "../c/Other"] {
        stdout(&with_input(
            &f,
            &["build", "-t", "tar:2", "-f", file, "-"],
            &plain,
        ));
        assert_eq!(copied(&f, "tar:2"), "a.md", "{file}");
    }
    for file in ["nope", "outside"] {
        let output = with_input(&f, &["build", "-f", file, "-"], &plain);
        let error = refusal(&output);
        assert!(error.contains(&format!("read {file}")), "{error}");
    }
    let error = refusal(&with_input(&f, &["build", "-"], b"\xfd7zXZ\0..."));
    assert!(error.contains("compressed with xz"), "{error}");
    // Nothing stays in the store.
    let left = fs::read_dir(f.path("store")).unwrap();
    let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
    assert!(
        !left
            .iter()
            .any(|n| n.to_string_lossy().starts_with("build-context")),
        "{left:?}"
    );
}

#[test]
fn steps_get_hosts_limits_and_shared_memory() {
    let f = Fixture::new();
    let dir = context(&f, &["a"]);
    let run = "FROM tools:1\nRUN while read a b; do echo $a $b; done < /etc/hosts > /hosts\n";
    fs::write(f.path("context/Dockerfile"), run).unwrap();
    let spec = f.path("spec.json");
    let env = [("FAKE_SPEC", spec.to_str().unwrap())];
    let options = [
        "--add-host=a.b:1.2.3.4",
        "--add-host=v6=[::2]",
        "--shm-size=7m",
        "--ulimit=nofile=100:200",
    ];
    let mut args = vec!["build", "-t", "limits:1"];
    args.extend(options);
    args.push(&dir);
    f.ok_with(&args, &env);
    let layer = f.layer("limits:1");
    let hosts = text(&layer, "hosts");
    assert!(hosts.starts_with("127.0.0.1 localhost\n"), "{hosts}");
    assert!(hosts.ends_with("\n1.2.3.4 a.b\n::2 v6"), "{hosts}");
    // The file is there for the step only.
    assert!(!layer.contains_key("etc/hosts"));
    let spec: Value = serde_json::from_slice(&fs::read(&spec).unwrap()).unwrap();
    assert_eq!(
        spec["process"]["rlimits"],
        json!([{"type": "RLIMIT_NOFILE", "soft": 100, "hard": 200}])
    );
    let mounts = spec["mounts"].as_array().unwrap();
    let shm = mounts
        .iter()
        .find(|m| m["destination"] == "/dev/shm")
        .unwrap();
    assert!(
        shm["options"]
            .as_array()
            .unwrap()
            .contains(&json!("size=7340032"))
    );
    // Each of them counts for the cache.
    let cached = |args: &[&str]| f.run(args, &[]).stderr;
    assert!(String::from_utf8_lossy(&cached(&args)).contains("Using cache"));
    for left_out in 3..7 {
        let mut args = args.clone();
        args.remove(left_out);
        let output = cached(&args);
        assert!(
            !String::from_utf8_lossy(&output).contains("Using cache"),
            "{args:?}"
        );
    }
    for (option, expected) in [
        ("--add-host=foo", "bad format for add-host"),
        ("--add-host=foo:bar", "invalid IP address in add-host"),
        ("--shm-size=x", "invalid shm size"),
        ("--ulimit=nofile=300:200", "ulimit soft limit must be less"),
        ("--ulimit=zz=1", "invalid ulimit type: zz"),
    ] {
        // Before anything runs.
        let error = f.fails(&["build", "--no-cache", option, &dir]);
        assert!(error.contains(expected), "{error}");
    }
    // 0 is the usual size.
    f.ok(&[
        "build",
        "--shm-size",
        "0",
        "-t",
        "limits:2",
        "--add-host=a:1.1.1.1",
        &dir,
    ]);
}

#[test]
fn pull_asks_the_registry_again() {
    let f = Fixture::new();
    let dir = context(&f, &["a"]);
    f.ok(&["tag", "tools:1", "127.0.0.1:1/tools:1"]);
    let dockerfile = f.path("context/Dockerfile");
    for lines in [
        "FROM 127.0.0.1:1/tools:1\n",
        "FROM scratch\nCOPY --from=127.0.0.1:1/tools:1 /bin/sh /sh\n",
    ] {
        fs::write(&dockerfile, lines).unwrap();
        f.ok(&["build", &dir]);
        // Nothing listens there.
        let error = f.fails(&["build", "--pull", &dir]);
        assert!(error.contains("pull 127.0.0.1:1/tools:1"), "{error}");
    }
    // A stage is no image to pull.
    fs::write(&dockerfile, "FROM scratch AS a\nCOPY a /\nFROM a\n").unwrap();
    f.ok(&["build", "--pull", &dir]);
}

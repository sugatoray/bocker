//! `ADD` of Git repositories, `ADD --unpack`, and `--chmod` with letters. The
//! expected results come from `docker build` 29.10.2.
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

mod build_fixture;
use build_fixture::*;

/// Runs a build of these lines after `FROM`, with its error output.
fn build(f: &Fixture, lines: &str, options: &[&str]) -> Result<(), String> {
    let context = f.path("context");
    fs::create_dir_all(&context).unwrap();
    fs::write(f.path("Dockerfile"), format!("FROM tools:1\n{lines}\n")).unwrap();
    let dockerfile = f.path("Dockerfile");
    let mut args = vec!["build", "-t", "add:1", "-f", dockerfile.to_str().unwrap()];
    args.extend(options);
    args.push(context.to_str().unwrap());
    let output = f.run(&args, &[]);
    match output.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
    }
}

/// The files below `/r`, as `NAME:MODE`. A usual mode is left out.
fn added(f: &Fixture, lines: &str) -> String {
    build(f, lines, &[]).unwrap_or_else(|error| panic!("{lines}: {error}"));
    let files: Vec<_> = f
        .headers("add:1")
        .into_iter()
        .filter_map(|(path, (mode, uid, _))| {
            let path = path.strip_prefix("r/")?.trim_end_matches('/').to_owned();
            let owner = match uid {
                0 => String::new(),
                uid => format!(":{uid}"),
            };
            Some(match mode {
                _ if path.is_empty() => return None,
                0o644 | 0o755 | 0o777 => format!("{path}{owner}"),
                _ => format!("{path}:{mode:o}{owner}"),
            })
        })
        .collect();
    files.join(" ")
}

fn refused(f: &Fixture, line: &str, expected: &str) {
    let error = build(f, line, &[]).expect_err(line);
    assert!(error.contains(expected), "{line}: {error}");
}

#[test]
fn chmod_takes_letters() {
    let f = Fixture::new();
    let context = f.path("context");
    fs::create_dir_all(context.join("d")).unwrap();
    for (file, mode) in [("f", 0o644), ("x", 0o755), ("p", 0o600), ("d", 0o755)] {
        if file != "d" {
            fs::write(context.join(file), file).unwrap();
        }
        fs::set_permissions(context.join(file), fs::Permissions::from_mode(mode)).unwrap();
    }
    symlink("f", context.join("d/link")).unwrap();
    let cases = [
        // The mode of f (644), x (755) and p (600).
        ("u+x", [0o744, 0o755, 0o700]),
        ("go-r", [0o600, 0o711, 0o600]),
        ("a+rX,u-w", [0o444, 0o555, 0o444]),
        ("+x", [0o755, 0o755, 0o711]),
        ("-w", [0o444, 0o555, 0o400]),
        ("=rx", [0o555, 0o555, 0o555]),
        ("u=rw,go=r", [0o644, 0o644, 0o644]),
        ("u=rwX,go=rX", [0o644, 0o755, 0o644]),
        ("ug+w,o-rwx", [0o660, 0o770, 0o620]),
        ("o=u", [0o646, 0o757, 0o606]),
        ("g=u", [0o664, 0o775, 0o660]),
        ("u+xs", [0o4744, 0o4755, 0o4700]),
        ("g+t", [0o1644, 0o1755, 0o1600]),
        ("o+s", [0o644, 0o755, 0o600]),
        ("u+s,u=rw", [0o644, 0o655, 0o600]),
        // `X` goes by the mode of the source.
        ("u+x,g+X", [0o744, 0o755, 0o700]),
        ("a-x,a+X", [0o644, 0o755, 0o600]),
        ("u+x-w,o=r", [0o544, 0o554, 0o504]),
        ("go=", [0o600, 0o700, 0o600]),
        ("u+", [0o644, 0o755, 0o600]),
        ("0640", [0o640, 0o640, 0o640]),
    ];
    let lines: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(number, (mode, _))| format!("COPY --chmod={mode} f x p /r{number}/"))
        .collect();
    build(&f, &lines.join("\n"), &[]).unwrap();
    let headers = f.headers("add:1");
    for (number, (mode, expected)) in cases.iter().enumerate() {
        let found = ["f", "x", "p"].map(|file| headers[&format!("r{number}/{file}")].0);
        assert_eq!(found, *expected, "{mode}: {found:?}");
    }
    // New folders that the instruction doesn't copy keep their usual mode, and
    // a link has none.
    assert_eq!(added(&f, "COPY --chmod=go-rwx f /r/new/f"), "new new/f:600");
    assert_eq!(added(&f, "ARG M=go-rx\nADD --chmod=$M d /r/"), "link");
    for mode in ["rX", "x+u", "a+q", "u+x,", "9", "u"] {
        refused(
            &f,
            &format!("COPY --chmod={mode} f /r/"),
            "invalid --chmod value",
        );
    }
}

/// Serves these files over HTTP.
fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap_or_default();
            let request = String::from_utf8_lossy(&request[..length]).into_owned();
            let name = request.split_whitespace().nth(1).unwrap_or_default();
            let body = files.iter().find(|(file, _)| *file == name);
            let (status, body) = match body {
                Some((_, body)) => ("200 OK", body.as_slice()),
                None => ("404 Not Found", &b""[..]),
            };
            let length = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(body);
        }
    });
    url
}

#[test]
fn unpack_chooses_what_happens_to_archives() {
    let f = Fixture::new();
    let mut archive = tar::Builder::new(Vec::new());
    let mut folder = tar::Header::new_gnu();
    folder.set_entry_type(tar::EntryType::Directory);
    folder.set_mode(0o755);
    folder.set_size(0);
    archive.append_data(&mut folder, "d/", &b""[..]).unwrap();
    for (name, mode) in [("a.txt", 0o644), ("d/run", 0o750)] {
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(mode);
        archive.append_data(&mut header, name, &b"x"[..]).unwrap();
    }
    let plain = archive.into_inner().unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&plain).unwrap();
    fs::create_dir_all(f.path("context")).unwrap();
    fs::write(f.path("context/t.tar"), &plain).unwrap();
    let url = serve(vec![
        ("/t.tar", plain),
        ("/noext", gzip.finish().unwrap()),
        ("/f.txt", b"hi\n".to_vec()),
    ]);
    let unpacked = "a.txt d d/run:750";
    for (line, expected) in [
        ("ADD t.tar /r/".into(), unpacked),
        ("ADD --unpack=true t.tar /r/".into(), unpacked),
        ("ADD --unpack=false t.tar /r/".into(), "t.tar"),
        ("ADD --unpack=false t.tar /r/x".into(), "x"),
        (format!("ADD {url}/t.tar /r/"), "t.tar:600"),
        (format!("ADD --unpack=false {url}/t.tar /r/"), "t.tar:600"),
        (format!("ADD --unpack {url}/t.tar /r/"), unpacked),
        (format!("ADD --unpack=true {url}/noext /r"), unpacked),
        (format!("ADD --unpack {url}/f.txt /r/"), "f.txt:600"),
        // `--chown` is for files from an archive too, and `--chmod` isn't.
        (
            "ADD --chown=3:4 --chmod=600 t.tar /r/".into(),
            "a.txt:3 d:3 d/run:750:3",
        ),
        (
            format!("ADD --unpack --chown=3:4 --chmod=go-r {url}/t.tar /r/"),
            "a.txt:3 d:3 d/run:750:3",
        ),
    ] {
        assert_eq!(added(&f, &line), expected, "{line}");
    }
    refused(&f, "COPY --unpack t.tar /r/", "unsupported COPY option");
    refused(&f, "ADD --unpack=x t.tar /r/", "expecting boolean value");
    refused(
        &f,
        &format!("COPY {url}/t.tar /r/"),
        "source can't be a URL for COPY",
    );
}

/// `git daemon` with the repositories `r.git` and `sub`.
struct Git {
    daemon: Child,
    /// `git://127.0.0.1:PORT`
    url: String,
    /// The commits `one` (tags `v1` and, annotated, `v1a`) and `two`.
    commits: [String; 2],
}

impl Drop for Git {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

impl Git {
    fn start(f: &Fixture) -> Self {
        let served = f.path("served");
        fs::create_dir_all(&served).unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let port = port.unwrap().port();
        // The server itself, because it outlives the `git` that starts it.
        let programs = Command::new("git").arg("--exec-path").output().unwrap();
        let programs = String::from_utf8(programs.stdout).unwrap();
        let daemon = Command::new(Path::new(programs.trim()).join("git-daemon"))
            .args(["--reuseaddr", "--export-all", "--listen=127.0.0.1"])
            .arg(format!("--port={port}"))
            .arg(format!("--base-path={}", served.display()))
            .stderr(Stdio::null())
            .spawn()
            .expect("start git daemon");
        let mut git = Self {
            daemon,
            url: format!("git://127.0.0.1:{port}"),
            commits: Default::default(),
        };
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let run = |folder: &Path, args: &[&str]| {
            let output = Command::new("git")
                .current_dir(folder)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
                .args(["-c", "init.defaultBranch=main"])
                .args(args)
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{args:?}: {error}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let sub = served.join("sub");
        let work = served.join("r.git");
        for folder in [&sub, &work.join("d/e")] {
            fs::create_dir_all(folder).unwrap();
        }
        run(&sub, &["init", "-q"]);
        fs::write(sub.join("s.txt"), "s\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "-qm", "s"]);
        run(&work, &["init", "-q"]);
        for (file, content) in [
            ("a.txt", "1"),
            ("m.md", "m"),
            ("d/b.txt", "b"),
            ("d/e/run", "x"),
        ] {
            fs::write(work.join(file), content).unwrap();
        }
        let run_mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(work.join("d/e/run"), run_mode).unwrap();
        symlink("a.txt", work.join("link")).unwrap();
        run(&work, &["add", "."]);
        run(&work, &["commit", "-qm", "one"]);
        run(&work, &["tag", "v1"]);
        run(&work, &["tag", "-a", "v1a", "-m", "v1a"]);
        git.commits[0] = run(&work, &["rev-parse", "HEAD"]);
        let url = format!("{}/sub", git.url);
        run(&work, &["submodule", "--quiet", "add", &url, "vendor/sub"]);
        fs::write(work.join("a.txt"), "2").unwrap();
        run(&work, &["commit", "-qam", "two"]);
        git.commits[1] = run(&work, &["rev-parse", "HEAD"]);
        run(&work, &["checkout", "-qb", "feat/x"]);
        fs::write(work.join("a.txt"), "feat").unwrap();
        run(&work, &["commit", "-qam", "feat"]);
        // A branch wins over a tag of the same name.
        run(&work, &["tag", "main"]);
        run(&work, &["checkout", "-q", "main", "--"]);
        git
    }
}

#[test]
fn add_takes_git_repositories() {
    let f = Fixture::new();
    let git = Git::start(&f);
    let url = format!("{}/r.git", git.url);
    let [one, two] = &git.commits;
    let first = "a.txt d d/b.txt d/e d/e/run link m.md";
    let second = ".gitmodules a.txt d d/b.txt d/e d/e/run link m.md \
                  vendor vendor/sub vendor/sub/.git vendor/sub/s.txt";
    for (source, files, content) in [
        (url.clone(), second, "2"),
        (format!("{url}#"), second, "2"),
        (format!("{url}#main"), second, "2"),
        (format!("{url}#refs/heads/main"), second, "2"),
        (format!("{url}#refs/tags/v1"), first, "1"),
        (format!("{url}#v1"), first, "1"),
        (format!("{url}#v1a"), first, "1"),
        (format!("{url}#{one}"), first, "1"),
        (format!("{url}#feat/x"), second, "feat"),
        (format!("{url}?branch=feat/x"), second, "feat"),
        (format!("{url}?tag=v1"), first, "1"),
        (format!("{url}?ref=v1&commit={one}#v1"), first, "1"),
        // Not only for names with `.git`, because of its `git://`.
        (format!("{}/sub", git.url), "s.txt", ""),
    ] {
        assert_eq!(added(&f, &format!("ADD {source} /r")), files, "{source}");
        if !content.is_empty() {
            assert_eq!(text(&f.layer("add:1"), "r/a.txt"), content, "{source}");
        }
    }
    let without = second.replace(" vendor/sub/.git vendor/sub/s.txt", "");
    for (line, files) in [
        (format!("ADD {url}?submodules=false /r/"), without.as_str()),
        (format!("ADD {url}#v1:d /r/"), "b.txt e e/run"),
        (format!("ADD {url}#:d/e /r/"), "run"),
        (format!("ADD {url}#:../d /r/"), "b.txt e e/run"),
        (format!("ADD {url}?ref=v1&subdir=d /r/"), "b.txt e e/run"),
        (
            format!("ARG R=v1\nADD [\"{url}#$R:d\", \"/r/z/\"]"),
            "z z/b.txt z/e z/e/run",
        ),
        (
            format!("ADD --exclude=d --exclude=*.md {url}#v1 /r/"),
            "a.txt link",
        ),
        (format!("ADD --chown=3 {url}#v1:d/e /r/"), "run:3"),
        (
            format!("ADD --chmod=go-r {url}#v1:d /r/"),
            "b.txt:600 e:711 e/run:711",
        ),
        (format!("ADD --checksum={one} {url}#v1:d/e /r/"), "run"),
        (
            format!("ADD --checksum={} {url}#v1:d/e /r/", &one[..8]),
            "run",
        ),
    ] {
        assert_eq!(added(&f, &line), files, "{line}");
    }
    let got = format!("expected checksum to match {two}, got {one}");
    for (line, expected) in [
        (format!("ADD {url}#nope /r/"), "does not contain ref nope"),
        (
            format!("ADD {url}#{} /r/", &one[..8]),
            "does not contain ref",
        ),
        (format!("ADD {url}#:nope /r/"), "invalid subdir nope"),
        (format!("ADD {url}#:a.txt /r/"), "invalid subdir a.txt"),
        (format!("ADD {url}?zz=1 /r/"), "unexpected query \"zz\""),
        (format!("ADD {url}?ref=v1#main /r/"), "ref conflicts"),
        (format!("ADD --checksum={two} {url}#v1 /r/"), got.as_str()),
        (format!("ADD {url}?ref=v1&checksum={two} /r/"), got.as_str()),
        (
            format!("ADD --checksum=sha256:{one} {url}#v1 /r/"),
            "expected hex commit hash",
        ),
        (format!("ADD {}/nope.git /r/", git.url), "nope.git"),
        (
            format!("COPY {url} /r/"),
            "source can't be a git ref for COPY",
        ),
        ("ADD git@127.0.0.1:x/y.git /r/".into(), "--ssh default"),
        (
            "ADD ssh://git@127.0.0.1/x/y.git /r/".into(),
            "--ssh default",
        ),
        (
            "ADD --keep-git-dir=x f /r/".into(),
            "expecting boolean value",
        ),
    ] {
        refused(&f, &line, expected);
    }
}

#[test]
fn add_keeps_the_git_folder_on_request() {
    let f = Fixture::new();
    let git = Git::start(&f);
    let url = format!("{}/r.git", git.url);
    let line = format!("ADD --keep-git-dir=true {url}#v1 /r/");
    build(&f, &line, &[]).unwrap();
    let layer = f.layer("add:1");
    assert_eq!(text(&layer, "r/.git/HEAD"), git.commits[0]);
    assert!(text(&layer, "r/.git/config").contains(&url));
    assert!(!layer.contains_key("r/.git/FETCH_HEAD"));
    // The folder of a checkout differs each time, but the commit doesn't.
    let again = f.run(
        &[
            "build",
            "-f",
            f.path("Dockerfile").to_str().unwrap(),
            f.path("context").to_str().unwrap(),
        ],
        &[],
    );
    let again = String::from_utf8_lossy(&again.stderr).into_owned();
    assert!(again.contains("Using cache"), "{again}");
    build(&f, &format!("ADD --keep-git-dir {url}#v1:d/e /r/"), &[]).unwrap();
    assert!(!f.layer("add:1").contains_key("r/.git"));
    // Variables of a Git hook that runs the build mean nothing to it.
    fs::write(
        f.path("Dockerfile"),
        format!("FROM tools:1\nADD {url}#feat/x /r/\n"),
    )
    .unwrap();
    let output = f.run(
        &[
            "build",
            "-t",
            "add:1",
            "-f",
            f.path("Dockerfile").to_str().unwrap(),
            f.path("context").to_str().unwrap(),
        ],
        &[("GIT_DIR", "/nowhere"), ("GIT_WORK_TREE", "/nowhere")],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(text(&f.layer("add:1"), "r/a.txt"), "feat");
}

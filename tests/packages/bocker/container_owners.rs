//! `cp`, `export`, `diff` and `commit` with files that belong to another user
//! of the container, as a database's data folder does.

mod stand_in;

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use stand_in::Engine;

/// The user's first subordinate ID in `/etc/subuid` or `/etc/subgid`, with the
/// size of the range.
fn range(file: &str) -> Option<(String, String)> {
    let me = Command::new("id").arg("-un").output().ok()?;
    let me = String::from_utf8(me.stdout).ok()?;
    let text = fs::read_to_string(file).ok()?;
    let line = text.lines().find_map(|line| {
        line.strip_prefix(me.trim())
            .and_then(|rest| rest.strip_prefix(':'))
    })?;
    let (start, size) = line.split_once(':')?;
    Some((start.to_owned(), size.to_owned()))
}

/// Runs a script in `directory` as root of a user namespace like that of a
/// container. Returns false if this computer can't.
fn as_container_root(directory: &Path, script: &str) -> bool {
    let (Some(uids), Some(gids)) = (range("/etc/subuid"), range("/etc/subgid")) else {
        return false;
    };
    if !Path::new("/usr/bin/newuidmap").exists() {
        return false;
    }
    let mut child = Command::new("unshare")
        // The second shell gets its rights when it starts as root.
        .args(["--user", "sh", "-c", "echo; read go; exec sh -ec \"$0\""])
        .arg(script)
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let own = fs::metadata(directory).unwrap();
    for (tool, own, (start, size)) in [
        ("newuidmap", own.uid(), uids),
        ("newgidmap", own.gid(), gids),
    ] {
        let status = Command::new(tool)
            .args([&child.id().to_string(), "0", &own.to_string(), "1"])
            .args(["1", &start, &size])
            .status()
            .unwrap();
        assert!(status.success(), "{tool}");
    }
    child.stdin.take().unwrap().write_all(b"go\n").unwrap();
    assert!(child.wait().unwrap().success());
    true
}

struct Fixture {
    engine: Engine,
    rootfs: PathBuf,
}

impl Fixture {
    /// The container `box` with `/data/key`, which only its user 1000 can open.
    fn new() -> Option<Self> {
        let engine = Engine::new();
        engine.ok(&["create", "--name", "box", "fixture"]);
        let rootfs = fs::read_dir(engine.path("store/containers"))
            .unwrap()
            .map(|entry| entry.unwrap().path().join("rootfs"))
            .find(|path| path.is_dir())
            .unwrap();
        let fixture = Self { engine, rootfs };
        fs::write(fixture.engine.path("note"), "hello").unwrap();
        let script = "mkdir data; echo secret >data/key; chown -R 1000:1000 data
            chmod 600 data/key; chmod 700 data";
        if !as_container_root(&fixture.rootfs, script) {
            eprintln!("skipped: needs newuidmap (the uidmap package) and subordinate IDs");
            return None;
        }
        assert!(fs::read_dir(fixture.rootfs.join("data")).is_err());
        Some(fixture)
    }

    /// A command that finds `newuidmap`, unlike those of `Engine`.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.engine.command(args);
        command.env("PATH", "/usr/bin:/bin");
        command
    }

    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let result = self.command(args).output().unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.engine.path(name)).unwrap()
    }

    fn with_input(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        child.wait_with_output().unwrap()
    }
}

/// Each entry with its owner, group and content.
fn entries(archive: &[u8]) -> Vec<(String, u64, u64, String)> {
    let mut archive = tar::Archive::new(archive);
    let entries = archive.entries().unwrap().map(|entry| {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().display().to_string();
        let (uid, gid) = (entry.header().uid().unwrap(), entry.header().gid().unwrap());
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        (path.trim_end_matches('/').to_owned(), uid, gid, text)
    });
    entries.collect()
}

fn entry(path: &str, owner: u64, text: &str) -> (String, u64, u64, String) {
    (path.to_owned(), owner, owner, text.to_owned())
}

#[test]
fn export_and_diff_have_the_files_of_other_users() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    let all = [
        entry("data", 1000, ""),
        entry("data/key", 1000, "secret\n"),
        entry("payload", 0, "fixture"),
    ];
    let found = entries(&fixture.ok(&["export", "box"]));
    for entry in &all {
        assert!(found.contains(entry), "{found:?}");
    }
    fixture.ok(&["export", "-o", "box.tar", "box"]);
    assert_eq!(
        entries(&fs::read(fixture.engine.path("box.tar")).unwrap()),
        found
    );
    assert_eq!(fixture.ok(&["diff", "box"]), b"A /data\nA /data/key\n");
}

#[test]
fn commit_keeps_the_files_of_other_users() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.ok(&["commit", "box", "snapshot"]);
    fixture.ok(&["create", "--name", "copy", "snapshot"]);
    fixture.ok(&["cp", "copy:/data/key", "key"]);
    assert_eq!(fixture.read("key"), "secret\n");
}

#[test]
fn cp_reads_and_writes_the_folders_of_other_users() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.ok(&["cp", "box:/data/key", "key"]);
    assert_eq!(fixture.read("key"), "secret\n");
    // What arrives on this computer belongs to its user, also with -a.
    let own = fs::metadata(fixture.engine.path("note")).unwrap();
    fixture.ok(&["cp", "-a", "box:/data", "folder"]);
    assert_eq!(fixture.read("folder/key"), "secret\n");
    for path in ["key", "folder", "folder/key"] {
        let metadata = fs::metadata(fixture.engine.path(path)).unwrap();
        assert_eq!(
            (metadata.uid(), metadata.gid()),
            (own.uid(), own.gid()),
            "{path}"
        );
    }

    fixture.ok(&["cp", "note", "box:/data/note"]);
    let archive = fixture.ok(&["cp", "box:/data", "-"]);
    assert_eq!(
        entries(&archive),
        [
            entry("data", 1000, ""),
            entry("data/key", 1000, "secret\n"),
            entry("data/note", 0, "hello"),
        ]
    );

    // An archive gives its owners back with -a.
    fixture.ok(&["create", "--name", "other", "fixture"]);
    let result = fixture.with_input(&["cp", "-a", "-", "other:/"], &archive);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fixture.ok(&["cp", "other:/data", "-"]), archive);
    fixture.ok(&["rm", "box", "other"]);
}

#[test]
fn errors_say_what_is_wrong_once() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "box", "fixture"]);
    for args in [
        ["cp", "box:/missing", "out"],
        ["cp", "missing", "box:/"],
        ["export", "-onowhere/box.tar", "box"],
    ] {
        let (status, error) = engine.error(&args);
        assert_eq!(status, 1, "{args:?}");
        assert_eq!(error.matches("bocker:").count(), 1, "{error}");
        assert!(
            error.contains("missing") || error.contains("nowhere"),
            "{error}"
        );
    }
}

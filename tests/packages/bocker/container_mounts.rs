//! `cp` with the volumes and binds of a container.

mod stand_in;

use std::{
    collections::BTreeSet,
    ffi::CString,
    fs,
    io::Write,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, symlink},
        net::UnixListener,
    },
    path::Path,
    process::{Command, Stdio},
};

use serde_json::Value;
use stand_in::Engine;

struct Fixture(Engine);

impl Fixture {
    /// Needs a user namespace.
    fn new() -> Option<Self> {
        let allowed = Command::new("unshare")
            .args(["--user", "--map-root-user", "true"])
            .status();
        if !allowed.is_ok_and(|status| status.success()) {
            eprintln!("skipped: this computer allows no user namespace");
            return None;
        }
        let fixture = Self(Engine::new());
        for folder in ["bind/inner", "closed"] {
            fs::create_dir_all(fixture.0.path(folder)).unwrap();
        }
        for (name, text) in [
            ("bind/b", "bound"),
            ("closed/c", "closed"),
            ("one", "single"),
            ("note", "hello"),
        ] {
            fixture.write(name, text);
        }
        symlink("/vol/v", fixture.0.path("bind/link")).unwrap();
        Some(fixture)
    }

    /// The container `box` with a volume, a bind with the same volume in it,
    /// a read-only bind, a file and a tmpfs.
    fn with_mounts() -> Option<Self> {
        let fixture = Self::new()?;
        fixture.ok(&["volume", "create", "data"]);
        fixture.create(&[
            "--tmpfs",
            "/scratch",
            "-v",
            "data:/vol",
            "-v",
            &fixture.bind("bind", "/bind"),
            "-v",
            "data:/bind/sub",
            "-v",
            &fixture.bind("closed", "/closed:ro"),
            "-v",
            &fixture.bind("one", "/one"),
        ]);
        let volume: Value =
            serde_json::from_str(&fixture.ok(&["volume", "inspect", "data"])).unwrap();
        fs::write(
            Path::new(volume[0]["Mountpoint"].as_str().unwrap()).join("v"),
            "stored",
        )
        .unwrap();
        Some(fixture)
    }

    fn bind(&self, source: &str, target: &str) -> String {
        format!("{}:{target}", self.0.path(source).display())
    }

    fn create(&self, options: &[&str]) {
        self.ok(&[&["create", "--name", "box"], options, &["fixture"]].concat());
    }

    fn ok(&self, args: &[&str]) -> String {
        String::from_utf8(self.bytes(args)).unwrap()
    }

    fn bytes(&self, args: &[&str]) -> Vec<u8> {
        let result = self.0.run(args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    fn error(&self, args: &[&str]) -> String {
        self.0.error(args).1
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.path(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.path(name)).unwrap()
    }

    /// The names in an archive of the container's `path`.
    fn names(&self, path: &str) -> BTreeSet<String> {
        names(&self.bytes(&["cp", &format!("box:{path}"), "-"]))
    }
}

fn names(archive: &[u8]) -> BTreeSet<String> {
    let mut archive = tar::Archive::new(archive);
    let entries = archive.entries().unwrap().map(|entry| {
        let path = entry.unwrap().path().unwrap().display().to_string();
        path.trim_end_matches('/').to_owned()
    });
    entries.collect()
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.map(str::to_owned).into()
}

#[test]
fn cp_reads_volumes_and_binds() {
    let Some(fixture) = Fixture::with_mounts() else {
        return;
    };
    for (path, text) in [
        ("/vol/v", "stored"),
        ("/bind/b", "bound"),
        ("/bind/sub/v", "stored"),
        ("/closed/c", "closed"),
        ("/one", "single"),
    ] {
        fixture.ok(&["cp", &format!("box:{path}"), "out"]);
        assert_eq!(fixture.read("out"), text, "{path}");
    }
    // The link leads to the volume of the container.
    fixture.ok(&["cp", "-L", "box:/bind/link", "out"]);
    assert_eq!(fixture.read("out"), "stored");
    assert_eq!(
        fixture.names("/bind"),
        set([
            "bind",
            "bind/b",
            "bind/inner",
            "bind/link",
            "bind/sub",
            "bind/sub/v"
        ])
    );
    let all = fixture.names("/.");
    for name in ["vol/v", "bind/sub/v", "closed/c", "scratch"] {
        assert!(all.contains(name), "{name} is not in {all:?}");
    }
    fixture.ok(&["cp", "box:/bind", "folder"]);
    assert_eq!(fixture.read("folder/sub/v"), "stored");
}

#[test]
fn cp_writes_into_volumes_and_binds() {
    let Some(fixture) = Fixture::with_mounts() else {
        return;
    };
    fixture.ok(&["cp", "note", "box:/vol/new"]);
    fixture.ok(&["cp", "note", "box:/bind/inner"]);
    assert_eq!(fixture.read("bind/inner/note"), "hello");
    // The volume is in the bind, too, and hides the folder of the computer.
    fixture.ok(&["cp", "note", "box:/bind/sub/other"]);
    assert_eq!(
        fixture.names("/vol"),
        set(["vol", "vol/new", "vol/other", "vol/v"])
    );
    assert!(!fixture.0.path("bind/sub/other").exists());

    fs::create_dir(fixture.0.path("vol")).unwrap();
    fixture.write("vol/merged", "merged");
    fixture.ok(&["cp", "vol", "box:/"]);
    assert!(fixture.names("/vol").contains("vol/merged"));

    let archive = fixture.bytes(&["cp", "box:/vol/new", "-"]);
    let mut child = fixture
        .0
        .command(&["cp", "-", "box:/bind/inner"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&archive).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(fixture.read("bind/inner/new"), "hello");

    // None of it is a file of the container itself.
    let changes = fixture.ok(&["diff", "box"]);
    for name in ["new", "merged", "note", "/v\n"] {
        assert!(!changes.contains(name), "{changes}");
    }
    let exported = names(&fixture.bytes(&["export", "box"]));
    assert!(exported.contains("vol"), "{exported:?}");
    assert!(!exported.contains("vol/v"), "{exported:?}");
    fixture.ok(&["commit", "box", "snapshot"]);
    fixture.ok(&["create", "--name", "copy", "snapshot"]);
    let committed = names(&fixture.bytes(&["export", "copy"]));
    assert!(!committed.contains("vol/v"), "{committed:?}");
}

#[test]
fn cp_changes_no_read_only_mount() {
    let Some(fixture) = Fixture::with_mounts() else {
        return;
    };
    let error = fixture.error(&["cp", "note", "box:/closed/new"]);
    assert!(
        error.contains("mounted volume is marked read-only"),
        "{error}"
    );
    fs::create_dir_all(fixture.0.path("other/closed")).unwrap();
    fixture.write("other/closed/new", "new");
    fixture.error(&["cp", "other/closed", "box:/"]);
    assert_eq!(fs::read_dir(fixture.0.path("closed")).unwrap().count(), 1);

    // A mounted file can't be replaced.
    let error = fixture.error(&["cp", "note", "box:/one"]);
    assert!(error.contains("busy"), "{error}");
    assert_eq!(fixture.read("one"), "single");
    let changes = fixture.ok(&["diff", "box"]);
    assert!(!changes.contains("/.tmp"), "{changes}");
}

#[test]
fn a_read_only_container_has_writable_volumes() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.create(&["--read-only", "-v", "data:/vol"]);
    let error = fixture.error(&["cp", "note", "box:/new"]);
    assert!(
        error.contains("container rootfs is marked read-only"),
        "{error}"
    );
    fixture.ok(&["cp", "note", "box:/vol/new"]);
    assert_eq!(fixture.names("/vol"), set(["vol", "vol/new"]));
    assert!(!fixture.names("/.").contains("new"));
}

#[test]
fn cp_has_the_network_files_of_a_started_container() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fs::write(fixture.0.context().join("hosts"), "image").unwrap();
    fs::write(
        fixture.0.context().join("Dockerfile"),
        "FROM fixture\nCOPY hosts /etc/hosts\n",
    )
    .unwrap();
    fixture.ok(&["build", "-t", "with-etc", "context"]);
    fixture.ok(&[
        "run",
        "-d",
        "--name",
        "box",
        "--hostname",
        "seven",
        "--add-host",
        "db:10.1.2.3",
        "with-etc",
    ]);
    fixture.ok(&["cp", "box:/etc/hosts", "out"]);
    assert!(fixture.read("out").contains("10.1.2.3\tdb"));
    fixture.ok(&["cp", "box:/etc/hostname", "out"]);
    assert_eq!(fixture.read("out"), "seven\n");
}

#[test]
fn cp_between_a_bind_and_its_own_folder_ends() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.create(&["-v", &fixture.bind("bind", "/bind")]);
    // The new folder isn't copied into itself.
    fixture.ok(&["cp", "box:/", "bind/out"]);
    assert_eq!(fixture.read("bind/out/bind/b"), "bound");
    assert!(!fixture.0.path("bind/out/bind/out").exists());
    fs::remove_dir_all(fixture.0.path("bind/out")).unwrap();

    fixture.ok(&["cp", "bind", "box:/bind/again"]);
    assert_eq!(fixture.read("bind/again/b"), "bound");
    assert!(!fixture.0.path("bind/again/again").exists());

    // A folder that is the mount itself has nothing to copy.
    fs::create_dir(fixture.0.path("project")).unwrap();
    fs::rename(fixture.0.path("bind"), fixture.0.path("project/bind")).unwrap();
    fixture.write("project/other", "other");
    fixture.ok(&["rm", "box"]);
    fixture.create(&["-v", &fixture.bind("project/bind", "/project/bind")]);
    fixture.ok(&["cp", "project", "box:/"]);
    assert_eq!(fixture.read("project/bind/b"), "bound");
    assert!(fixture.names("/project").contains("project/other"));
}

#[test]
fn cp_has_the_pipes_of_a_volume_and_leaves_out_sockets() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    let pipe = CString::new(fixture.0.path("bind/pipe").as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a C string.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let _socket = UnixListener::bind(fixture.0.path("bind/inner/s")).unwrap();
    fixture.create(&["-v", &fixture.bind("bind", "/bind")]);
    fixture.ok(&["cp", "box:/bind", "out"]);
    let kind = fs::metadata(fixture.0.path("out/pipe"))
        .unwrap()
        .file_type();
    assert!(kind.is_fifo());
    assert!(!fixture.0.path("out/inner/s").exists());
    let found = fixture.names("/bind");
    assert!(found.contains("bind/pipe") && !found.contains("bind/inner/s"));
}

#[test]
fn a_missing_source_is_an_error() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.create(&["-v", &fixture.bind("closed", "/data")]);
    fs::remove_dir_all(fixture.0.path("closed")).unwrap();
    let error = fixture.error(&["cp", "box:/data", "out"]);
    assert!(
        error.contains("/closed of the mount /data does not exist"),
        "{error}"
    );
}

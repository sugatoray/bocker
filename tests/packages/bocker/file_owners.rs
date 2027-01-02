//! Image files and volumes keep the owners that the layers store.

mod stand_in;

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;
use stand_in::Engine;

/// The first number of the user's range in `/etc/subuid`.
fn first_id() -> Option<u32> {
    let user = Command::new("id").arg("-un").output().ok()?;
    let user = String::from_utf8(user.stdout).ok()?.trim().to_owned() + ":";
    let start = |file| {
        let text = fs::read_to_string(file).ok()?;
        let line = text.lines().find_map(|line| line.strip_prefix(&user))?;
        line.split(':').next()?.parse().ok()
    };
    start("/etc/subgid").and(start("/etc/subuid"))
}

type Owners = BTreeMap<String, (u64, u64)>;

struct Fixture {
    engine: Engine,
    first: u32,
    path: &'static str,
}

impl Fixture {
    fn new() -> Option<Self> {
        let first = first_id().filter(|_| Path::new("/usr/bin/newuidmap").exists());
        if first.is_none() {
            eprintln!("skipped: needs newuidmap (the uidmap package) and subordinate IDs");
        }
        let fixture = Self {
            engine: Engine::new(),
            first: first?,
            path: "/usr/bin:/bin",
        };
        // `app` is a folder of user 70 that is closed to others.
        let mut archive = tar::Builder::new(Vec::new());
        for (name, kind, mode, owner) in [
            ("app/", tar::EntryType::Directory, 0o700, 70),
            ("app/key", tar::EntryType::Regular, 0o600, 70),
            ("app/run", tar::EntryType::Regular, 0o4755, 71),
            ("far", tar::EntryType::Regular, 0o644, 9_000_000),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_mode(mode);
            header.set_uid(owner);
            header.set_gid(owner + 1);
            header.set_size(0);
            archive.append_data(&mut header, name, &[][..]).unwrap();
        }
        let context = fixture.engine.context();
        fs::write(context.join("files.tar"), archive.into_inner().unwrap()).unwrap();
        fs::write(context.join("plain"), "plain").unwrap();
        Some(fixture)
    }

    /// From now on, Bocker finds no `newuidmap`, like an older one or a
    /// computer without it.
    fn without_ids(&mut self) {
        self.path = "/no-external-container-engine";
    }

    fn with_ids(&mut self) {
        self.path = "/usr/bin:/bin";
    }

    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let mut command = self.engine.command(args);
        let result = command.env("PATH", self.path).output().unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    fn build(&self, tag: &str, dockerfile: &str) {
        fs::write(self.engine.context().join("Dockerfile"), dockerfile).unwrap();
        self.ok(&["build", "-t", tag, "context"]);
    }

    fn rootfs(&self, name: &str) -> PathBuf {
        self.engine
            .path("store/containers")
            .join(name)
            .join("rootfs")
    }

    fn owners(&self, args: &[&str]) -> Owners {
        let output = self.ok(args);
        let mut archive = tar::Archive::new(&output[..]);
        let entries = archive.entries().unwrap().map(|entry| {
            let entry = entry.unwrap();
            let path = entry.path().unwrap().display().to_string();
            let header = entry.header();
            let owner = (header.uid().unwrap(), header.gid().unwrap());
            (path.trim_end_matches('/').to_owned(), owner)
        });
        entries.collect()
    }

    /// The owners in the newest layer of an image.
    fn layer_owners(&self, image: &str) -> Owners {
        let inspected: Value =
            serde_json::from_slice(&self.ok(&["image", "inspect", image])).unwrap();
        let layers = inspected[0]["RootFS"]["Layers"].as_array().unwrap();
        let id = layers.last().unwrap().as_str().unwrap();
        let output = self.ok(&["save", image]);
        let mut archive = tar::Archive::new(&output[..]);
        for entry in archive.entries().unwrap() {
            let mut bytes = Vec::new();
            let mut entry = entry.unwrap();
            entry.read_to_end(&mut bytes).unwrap();
            use sha2::Digest;
            if format!("sha256:{:x}", sha2::Sha256::digest(&bytes)) != id {
                continue;
            }
            let mut layer = tar::Archive::new(&bytes[..]);
            let entries = layer.entries().unwrap().map(|entry| {
                let entry = entry.unwrap();
                let path = entry.path().unwrap().display().to_string();
                let header = entry.header();
                let owner = (header.uid().unwrap(), header.gid().unwrap());
                let path = path.trim_start_matches("./").trim_end_matches('/');
                (path.to_owned(), owner)
            });
            return entries.collect();
        }
        panic!("no layer {id}");
    }
}

fn check(found: &Owners, expected: &[(&str, u64, u64)]) {
    for (path, uid, gid) in expected {
        assert_eq!(found.get(*path), Some(&(*uid, *gid)), "{path}: {found:?}");
    }
}

const OWNED: &str = "FROM fixture\nADD files.tar /\nCOPY plain /app/plain\n";

#[test]
fn a_container_has_the_owners_of_its_image() {
    let Some(mut fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    fixture.ok(&["create", "--name", "box", "owned"]);
    check(
        &fixture.owners(&["cp", "box:/app", "-"]),
        &[
            ("app", 70, 71),
            ("app/key", 70, 71),
            ("app/run", 71, 72),
            ("app/plain", 0, 0),
        ],
    );
    let app = fs::symlink_metadata(fixture.rootfs("box").join("app")).unwrap();
    assert_eq!(app.uid(), fixture.first + 69);
    // An owner that has no ID here becomes root, as before.
    check(&fixture.owners(&["cp", "box:/far", "-"]), &[("far", 0, 0)]);
    assert_eq!(fixture.ok(&["diff", "box"]), b"");
    // The setuid bit survives the change of the owner.
    let output = fixture.ok(&["cp", "box:/app/run", "-"]);
    let mut archive = tar::Archive::new(&output[..]);
    let entry = archive.entries().unwrap().next().unwrap().unwrap();
    assert_eq!(entry.header().mode().unwrap() & 0o7777, 0o4755);

    fixture.ok(&["ps", "-as"]);
    fixture.ok(&["commit", "box", "kept"]);
    fixture.ok(&["rm", "box"]);
    fixture.ok(&["create", "--name", "box", "kept"]);
    check(&fixture.owners(&["export", "box"]), &[("app/key", 70, 71)]);
    fixture.without_ids();
    fixture.ok(&["ps", "-as"]);
}

#[test]
fn an_older_container_keeps_its_files_as_they_are() {
    let Some(mut fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    // Without the IDs, Bocker unpacks an image as older versions did.
    fixture.without_ids();
    fixture.ok(&["create", "--name", "old", "owned"]);
    fixture.with_ids();
    check(&fixture.owners(&["export", "old"]), &[("app/key", 0, 0)]);
    assert_eq!(fixture.ok(&["diff", "old"]), b"");
    fixture.ok(&["commit", "old", "kept"]);
    fixture.ok(&["create", "--name", "new", "kept"]);
    check(&fixture.owners(&["export", "new"]), &[("app/key", 70, 71)]);
}

#[test]
fn a_new_volume_gets_the_owners_of_the_image() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    fixture.ok(&["create", "--name", "box", "-v", "data:/app", "owned"]);
    let expected = [("app", 70, 71), ("app/key", 70, 71), ("app/run", 71, 72)];
    check(&fixture.owners(&["cp", "box:/app", "-"]), &expected);
    // The volume is closed to this user, but not to Bocker.
    fixture.ok(&["create", "--name", "next", "-v", "data:/app", "owned"]);
    check(&fixture.owners(&["cp", "next:/app", "-"]), &expected);
    fixture.ok(&["system", "df", "-v"]);

    // A folder of this computer's user stays theirs.
    fs::create_dir(fixture.engine.path("mine")).unwrap();
    let mine = fixture.engine.path("mine");
    let device = format!("device={}", mine.display());
    fixture.ok(&[
        "volume",
        "create",
        "-o",
        "type=none",
        "-o",
        "o=bind",
        "-o",
        &device,
        "here",
    ]);
    fixture.ok(&["create", "--name", "host", "-v", "here:/app", "owned"]);
    let own = fs::metadata(fixture.engine.path("context")).unwrap().uid();
    for path in [mine.clone(), mine.join("key")] {
        assert_eq!(fs::metadata(&path).unwrap().uid(), own, "{path:?}");
    }

    fixture.ok(&["rm", "box", "next", "host"]);
    fixture.ok(&["volume", "rm", "data"]);
}

#[test]
fn a_workdir_can_be_in_a_folder_of_another_user() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    fixture.ok(&[
        "create",
        "--name",
        "box",
        "-w",
        "/app/work",
        "-v",
        "data:/app/in/it",
        "owned",
    ]);
    let found = fixture.owners(&["cp", "box:/app", "-"]);
    check(&found, &[("app/work", 0, 0), ("app/in/it", 0, 0)]);
}

const STAGES: &str = "FROM fixture AS one
ADD files.tar /
ADD --chown=5:6 files.tar /given
ADD files.tar /plainly
COPY plain /app/plain
COPY --chown=7:8 plain /app/mine
USER 70:71
WORKDIR /work/deep
FROM fixture
COPY --from=one /app /copy
COPY --from=one --chown=9 /app/key /chosen
COPY --from=one /far /distant
COPY --from=one /given /
";

#[test]
fn a_build_keeps_owners_with_and_without_subordinate_ids() {
    let Some(mut fixture) = Fixture::new() else {
        return;
    };
    for mapped in [true, false] {
        if !mapped {
            fixture.without_ids();
            fixture.ok(&["builder", "prune", "-af"]);
        }
        // The second time, the steps come from the cache.
        for tag in ["first", "cached"] {
            fs::write(fixture.engine.context().join("other"), tag).unwrap();
            fixture.build(tag, &format!("{STAGES}COPY other /other\n"));
            check(
                &fixture.layer_owners(tag),
                &[
                    ("copy", 0, 0),
                    ("copy/key", 70, 71),
                    ("copy/run", 71, 72),
                    ("copy/plain", 0, 0),
                    ("copy/mine", 7, 8),
                    ("chosen", 9, 9),
                    ("distant", 9_000_000, 9_000_001),
                    ("app/key", 5, 6),
                    ("other", 0, 0),
                ],
            );
        }
        fixture.ok(&["build", "-t", "one", "--target", "one", "context"]);
        check(
            &fixture.layer_owners("one"),
            &[
                ("work", 70, 71),
                ("work/deep", 70, 71),
                ("app", 70, 71),
                ("given", 5, 6),
                ("plainly", 0, 0),
                ("plainly/app", 70, 71),
                ("given/app/key", 5, 6),
            ],
        );
    }
    // Nothing of a build is left in the store.
    let left: Vec<_> = fs::read_dir(fixture.engine.path("store"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_run_step_can_switch_users_and_change_owners() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    // A runtime that only keeps the settings of the step.
    let spec = fixture.engine.path("spec.json");
    let script = format!(
        "#!/bin/sh\nfor word; do\n  [ \"$before\" != --bundle ] || /bin/cp \"$word/config.json\" {}\n  \
         before=$word\ndone\n",
        spec.display()
    );
    fs::write(fixture.engine.path("youki"), script).unwrap();
    fixture.build("stepped", "FROM owned\nRUN true\n");
    let spec: Value = serde_json::from_slice(&fs::read(spec).unwrap()).unwrap();
    let capabilities = spec["process"]["capabilities"]["effective"].to_string();
    for name in ["CHOWN", "DAC_OVERRIDE", "FOWNER", "SETGID", "SETUID"] {
        assert!(capabilities.contains(name), "{capabilities}");
    }
    let mapped = &spec["linux"]["uidMappings"][1];
    assert_eq!(mapped["containerID"], 1);
    assert_eq!(mapped["hostID"], fixture.first);
}

#[test]
fn the_mounts_of_a_run_step_have_owners() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fs::write(fixture.engine.context().join("token"), "secret").unwrap();
    // A runtime that only looks at the files of the mounts.
    let found = fixture.engine.path("found");
    let script = format!(
        "#!/bin/sh\n/usr/bin/find {} \\( -path '*/data/app' -o -name secret -o -path '*/build-cache/*' \
         -type d ! -name layers \\) -exec /usr/bin/stat -c '%u %F' {{}} + 2>/dev/null | /usr/bin/sort >{}\n",
        fixture.engine.path("store").display(),
        found.display()
    );
    fs::write(fixture.engine.path("youki"), script).unwrap();
    let dockerfile = "FROM fixture AS one\nADD files.tar /\nFROM fixture\n\
                      RUN --mount=type=bind,from=one,target=/mnt,rw \
                      --mount=type=cache,target=/cache,uid=5,gid=6 \
                      --mount=type=secret,id=token,uid=9 true\n";
    fs::write(fixture.engine.context().join("Dockerfile"), dockerfile).unwrap();
    fixture.ok(&["build", "--secret", "id=token,src=context/token", "context"]);
    let id = |id: u32| fixture.first + id - 1;
    let mut expected = vec![
        format!("{} directory", id(70)),
        format!("{} directory", id(5)),
        format!("{} regular file", id(9)),
    ];
    expected.sort();
    let found = fs::read_to_string(found).unwrap();
    assert_eq!(found.lines().collect::<Vec<_>>(), expected);
    fixture.ok(&["builder", "prune", "-af"]);
}

#[test]
fn an_owner_by_name_has_its_group() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    let passwd = "app:x:12:50::/:/bin/sh\n";
    fs::write(fixture.engine.context().join("passwd"), passwd).unwrap();
    fixture.build(
        "named",
        "FROM fixture AS one\nCOPY passwd /etc/passwd\nCOPY --chown=app plain /a\n\
         COPY --chown=12 plain /b\nCOPY --chown=app:9 plain /c\nUSER app\nWORKDIR /d\n\
         USER 8\nWORKDIR /e\nUSER nobody\nWORKDIR /f\nFROM scratch\nCOPY --from=one / /all\n",
    );
    check(
        &fixture.layer_owners("named"),
        &[
            ("all/a", 12, 50),
            ("all/b", 12, 12),
            ("all/c", 12, 9),
            ("all/d", 12, 50),
            ("all/e", 8, 8),
            ("all/f", 0, 0),
        ],
    );
}

#[test]
fn compose_puts_files_into_folders_of_other_users() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.build("owned", OWNED);
    // `/app` is closed to the user of this computer, in the image and in a
    // volume that gets its content.
    for (service, volumes) in [("image", "[]"), ("volume", "[\"data:/app\"]")] {
        let file = format!(
            "services:\n  {service}:\n    image: owned\n    volumes: {volumes}\n    \
             configs: [{{source: note, target: /app/note}}]\n\
             configs:\n  note: {{content: hello}}\nvolumes:\n  data: {{}}\n"
        );
        fs::write(fixture.engine.path("compose.yaml"), file).unwrap();
        fixture.ok(&["compose", "-p", service, "-f", "compose.yaml", "create"]);
        let found = fixture.owners(&["cp", &format!("{service}-{service}-1:/app"), "-"]);
        check(
            &found,
            &[("app", 70, 71), ("app/key", 70, 71), ("app/note", 0, 0)],
        );
        fixture.ok(&["compose", "-p", service, "-f", "compose.yaml", "down", "-v"]);
    }
    let volumes = fixture.ok(&["volume", "ls", "-q"]);
    assert_eq!(String::from_utf8(volumes).unwrap(), "");
}

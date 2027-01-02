use std::{
    fs,
    io::{Cursor, Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            root: tempfile::tempdir().unwrap(),
        };
        let context = fixture.path("context");
        fs::create_dir(&context).unwrap();
        fs::write(
            context.join("Dockerfile"),
            "FROM scratch\nCOPY payload /payload\nCMD [\"/payload\"]\n",
        )
        .unwrap();
        fs::write(context.join("payload"), b"image").unwrap();
        fixture.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
        fixture.ok(&["create", "--name", "box", "fixture"]);
        fixture
    }

    fn path(&self, value: &str) -> PathBuf {
        self.root.path().join(value)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
        command
            .args(args)
            .current_dir(self.root.path())
            .env("BOCKER_HOME", self.path("store"));
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn stdin(&self, args: &[&str], content: &[u8]) -> Output {
        let mut process = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = process.stdin.take().unwrap().write_all(content);
        process.wait_with_output().unwrap()
    }
}

#[test]
fn cp_copies_files_directories_and_directory_contents_in_both_directions() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.path("source/nested")).unwrap();
    fs::write(fixture.path("source/nested/file"), b"copy me").unwrap();
    fs::set_permissions(
        fixture.path("source/nested/file"),
        fs::Permissions::from_mode(0o751),
    )
    .unwrap();
    fs::write(fixture.path("source/.wh.ordinary"), b"ordinary").unwrap();
    fs::create_dir(fixture.path("out")).unwrap();

    fixture.ok(&["cp", "source", "box:/bundle/"]);
    fixture.ok(&["container", "cp", "box:/bundle", "out"]);
    assert_eq!(
        fs::read(fixture.path("out/bundle/nested/file")).unwrap(),
        b"copy me"
    );
    assert_eq!(
        fs::read(fixture.path("out/bundle/.wh.ordinary")).unwrap(),
        b"ordinary"
    );
    assert_eq!(
        fs::metadata(fixture.path("out/bundle/nested/file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );

    fixture.ok(&["cp", "box:bundle/.", "out"]);
    assert_eq!(
        fs::read(fixture.path("out/nested/file")).unwrap(),
        b"copy me"
    );
    fixture.ok(&["cp", "box:/payload", "out"]);
    assert_eq!(fs::read(fixture.path("out/payload")).unwrap(), b"image");
    fixture.ok(&["cp", "out/payload", "box:/renamed"]);
    fixture.ok(&["cp", "box:/renamed", "copied"]);
    assert_eq!(fs::read(fixture.path("copied")).unwrap(), b"image");
    assert!(
        !fixture
            .run(&["cp", "copied", "box:/missing-dir/"])
            .status
            .success()
    );
    assert!(
        !fixture
            .run(&["cp", "box:/renamed", "box:/another"])
            .status
            .success()
    );
    assert!(
        !fixture
            .run(&["cp", "copied", "box:/missing/child"])
            .status
            .success()
    );
}

#[test]
fn cp_preserves_source_links_and_resolves_container_links_inside_the_container() {
    let fixture = Fixture::new();
    let rootfs = fixture.path("store/containers/box/rootfs");
    fs::create_dir(rootfs.join("inner")).unwrap();
    symlink("/payload", rootfs.join("absolute")).unwrap();
    symlink("/inner", rootfs.join("parent-link")).unwrap();
    fs::write(fixture.path("outside"), b"host data").unwrap();
    symlink(fixture.path("outside"), rootfs.join("outside-link")).unwrap();
    assert!(
        fixture
            .run(&["cp", "-L", "box:/outside-link", "leaked"])
            .status
            .code()
            .is_some_and(|code| code != 0)
    );
    assert!(!fixture.path("leaked").exists());

    fixture.ok(&["cp", "box:/absolute", "literal-link"]);
    assert_eq!(
        fs::read_link(fixture.path("literal-link")).unwrap(),
        Path::new("/payload")
    );
    fixture.ok(&["cp", "-L", "box:/absolute", "resolved"]);
    assert_eq!(fs::read(fixture.path("resolved")).unwrap(), b"image");
    fixture.ok(&["cp", "resolved", "box:/parent-link/new"]);
    assert_eq!(fs::read(rootfs.join("inner/new")).unwrap(), b"image");
    fixture.ok(&["cp", "outside", "box:/absolute"]);
    assert_eq!(fs::read(rootfs.join("payload")).unwrap(), b"host data");
    assert!(rootfs.join("absolute").is_symlink());
    assert!(
        !fixture
            .run(&["cp", "resolved", "box:/outside-link"])
            .status
            .success()
    );
    assert_eq!(fs::read(fixture.path("outside")).unwrap(), b"host data");
}

fn archive(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut writer = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o640);
    header.set_size(bytes.len() as u64);
    header.set_mtime(1700000000);
    header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
    header.set_cksum();
    writer.append(&header, Cursor::new(bytes)).unwrap();
    writer.into_inner().unwrap()
}

#[test]
fn cp_streams_tar_and_rejects_traversal_before_copying() {
    let fixture = Fixture::new();
    let rootfs = fixture.path("store/containers/box/rootfs");
    fs::create_dir(rootfs.join("in")).unwrap();
    let bad = fixture.stdin(&["cp", "-", "box:/in"], &archive("../escape", b"bad"));
    assert!(!bad.status.success());
    assert!(!rootfs.join("escape").exists());

    let content = archive("streamed", b"archive bytes");
    let out = fixture.stdin(&["cp", "-", "box:/in"], &content);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read(rootfs.join("in/streamed")).unwrap(),
        b"archive bytes"
    );
    assert!(
        !fixture
            .stdin(&["cp", "-", "box:/missing"], &content)
            .status
            .success()
    );

    let tar = fixture.ok(&["cp", "box:/in/streamed", "-"]);
    let mut archive = tar::Archive::new(Cursor::new(tar));
    let mut entries = archive.entries().unwrap();
    let mut entry = entries.next().unwrap().unwrap();
    assert_eq!(entry.path().unwrap(), Path::new("streamed"));
    assert_eq!(entry.header().mode().unwrap(), 0o640);
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"archive bytes");
}

#[test]
fn cp_from_tar_keeps_the_time_of_a_folder() {
    let fixture = Fixture::new();
    let mut writer = tar::Builder::new(Vec::new());
    for (name, kind) in [
        ("old/", tar::EntryType::Directory),
        ("old/file", tar::EntryType::Regular),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(0o755);
        header.set_mtime(1700000000);
        header.set_size(0);
        writer.append_data(&mut header, name, &[][..]).unwrap();
    }
    let out = fixture.stdin(&["cp", "-", "box:/"], &writer.into_inner().unwrap());
    assert!(out.status.success(), "{out:?}");
    for path in ["old", "old/file"] {
        let file = fixture.path("store/containers/box/rootfs").join(path);
        assert_eq!(fs::metadata(file).unwrap().mtime(), 1700000000, "{path}");
    }
}

#[test]
fn cp_preserves_hard_links_in_filesystem_and_tar_transfers() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    fs::create_dir(fixture.path("source")).unwrap();
    fs::write(fixture.path("source/first"), b"linked").unwrap();
    fs::hard_link(fixture.path("source/first"), fixture.path("source/second")).unwrap();

    fixture.ok(&["cp", "-a", "source", "box:/linked"]);
    fixture.ok(&["cp", "box:/linked", "host-copy"]);
    let regular = fs::metadata(fixture.path("host-copy/first")).unwrap();
    let alias = fs::metadata(fixture.path("host-copy/second")).unwrap();
    assert_eq!((regular.dev(), regular.ino()), (alias.dev(), alias.ino()));

    let bytes = fixture.ok(&["cp", "box:/linked/.", "-"]);
    let mut archive = tar::Archive::new(Cursor::new(&bytes));
    let links: Vec<_> = archive
        .entries()
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.unwrap();
            entry
                .header()
                .entry_type()
                .is_hard_link()
                .then(|| entry.link_name().unwrap().unwrap().into_owned())
        })
        .collect();
    assert_eq!(links, [PathBuf::from("first")]);
    let rootfs = fixture.path("store/containers/box/rootfs");
    fs::create_dir(rootfs.join("in")).unwrap();
    let out = fixture.stdin(&["cp", "-", "box:/in"], &bytes);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let regular = fs::metadata(rootfs.join("in/first")).unwrap();
    let alias = fs::metadata(rootfs.join("in/second")).unwrap();
    assert_eq!(regular.ino(), alias.ino());
}

#[test]
fn export_archives_the_current_container_filesystem_to_stdout_or_a_file() {
    use std::{collections::BTreeMap, os::unix::net::UnixListener};

    let fixture = Fixture::new();
    fs::write(fixture.path("new-payload"), b"modified container").unwrap();
    fixture.ok(&["cp", "new-payload", "box:/payload"]);
    let rootfs = fixture.path("store/containers/box/rootfs");
    fs::create_dir(rootfs.join("config")).unwrap();
    fs::write(rootfs.join("config/item"), b"config bytes").unwrap();
    symlink("payload", rootfs.join("link")).unwrap();
    let _socket = UnixListener::bind(rootfs.join("service.sock")).unwrap();

    let stdout = fixture.ok(&["export", "box"]);
    let file = fixture.ok(&["container", "export", "-o", "rootfs.tar", "box"]);
    assert!(file.is_empty());
    assert_eq!(stdout, fs::read(fixture.path("rootfs.tar")).unwrap());

    let mut reader = tar::Archive::new(Cursor::new(&stdout));
    let mut files = BTreeMap::new();
    for item in reader.entries().unwrap() {
        let mut item = item.unwrap();
        let path = item.path().unwrap().into_owned();
        if item.header().entry_type().is_file() {
            let mut data = Vec::new();
            item.read_to_end(&mut data).unwrap();
            files.insert(path, data);
        } else if path == Path::new("link") {
            assert_eq!(item.link_name().unwrap().unwrap(), Path::new("payload"));
        }
    }
    assert_eq!(files.len(), 2);
    assert_eq!(files[Path::new("payload")], b"modified container");
    assert_eq!(files[Path::new("config/item")], b"config bytes");

    let imported = fixture.stdin(&["import", "-", "recovered"], &stdout);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    fixture.ok(&["create", "--name", "recovered", "recovered", "/payload"]);
    assert_eq!(
        fs::read(fixture.path("store/containers/recovered/rootfs/payload")).unwrap(),
        b"modified container"
    );
}

#[test]
fn export_preserves_an_existing_output_on_failure_and_rejects_self_export() {
    let fixture = Fixture::new();
    fs::write(fixture.path("output.tar"), b"keep").unwrap();
    let out = fixture.run(&["export", "--output", "output.tar", "missing"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("container missing does not exist"));
    assert_eq!(fs::read(fixture.path("output.tar")).unwrap(), b"keep");
    let out = fixture.run(&[
        "export",
        "--output",
        "store/containers/box/rootfs/output.tar",
        "box",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot copy a directory into itself"));
    assert!(
        !fixture
            .path("store/containers/box/rootfs/output.tar")
            .exists()
    );
}

#[test]
fn diff_reports_added_changed_and_deleted_paths_against_the_base_image() {
    use std::fs::{File, FileTimes};

    let fixture = Fixture::new();
    let context = fixture.path("context");
    let source = context.join("source");
    fs::create_dir_all(source.join("remove-tree")).unwrap();
    fs::write(source.join("remove-tree/item"), b"removed with its parent").unwrap();
    fs::write(source.join("changed"), b"aaaa").unwrap();
    fs::write(source.join("metadata"), b"same contents").unwrap();
    fs::write(source.join("unchanged"), b"untouched").unwrap();
    fs::write(fixture.path("host-secret"), b"outside the container").unwrap();
    symlink(fixture.path("host-secret"), source.join("external")).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY source /original\nCMD [\"/original/changed\"]\n",
    )
    .unwrap();
    fixture.ok(&["build", "-t", "original", context.to_str().unwrap()]);
    fixture.ok(&["create", "--name", "diffbox", "original"]);
    assert!(fixture.ok(&["diff", "diffbox"]).is_empty());

    let original = fixture.path("store/containers/diffbox/rootfs/original");
    let changed = original.join("changed");
    let stamp = fs::metadata(&changed).unwrap().modified().unwrap();
    fs::write(&changed, b"bbbb").unwrap();
    File::open(&changed)
        .unwrap()
        .set_times(FileTimes::new().set_modified(stamp))
        .unwrap();
    fs::set_permissions(original.join("metadata"), fs::Permissions::from_mode(0o751)).unwrap();
    fs::remove_dir_all(original.join("remove-tree")).unwrap();
    fs::remove_file(original.join("external")).unwrap();
    symlink("/nonexistent", original.join("external")).unwrap();
    fs::create_dir(original.join("new")).unwrap();
    fs::write(original.join("new/child"), b"new file").unwrap();

    let changes = String::from_utf8(fixture.ok(&["container", "diff", "diffbox"])).unwrap();
    assert_eq!(
        changes,
        concat!(
            "C /original\n",
            "C /original/changed\n",
            "C /original/external\n",
            "C /original/metadata\n",
            "A /original/new\n",
            "A /original/new/child\n",
            "D /original/remove-tree\n",
        )
    );
}

#[test]
fn diff_uses_the_original_image_even_after_its_tag_moves() {
    let fixture = Fixture::new();
    let context = fixture.path("context");
    fs::write(context.join("payload"), b"replacement image").unwrap();
    fixture.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
    assert!(fixture.ok(&["diff", "box"]).is_empty());
    fs::remove_file(fixture.path("store/containers/box/rootfs/payload")).unwrap();
    assert_eq!(fixture.ok(&["diff", "box"]), b"D /payload\n");
}

#[test]
fn commit_preserves_layers_deletions_and_effective_configuration() {
    let f = Fixture::new();
    f.ok(&[
        "create",
        "--name",
        "edit",
        "-e",
        "KEY=old",
        "-e",
        "KEEP=yes",
        "--entrypoint",
        "/new",
        "fixture",
        "arg",
    ]);
    let root = f.path("store/containers/edit/rootfs");
    fs::remove_file(root.join("payload")).unwrap();
    fs::write(root.join("new"), b"edited").unwrap();
    let id = String::from_utf8(f.ok(&[
        "commit",
        "-a",
        "Tester",
        "-m",
        "revision",
        "-c",
        "ENV KEY=new",
        "-c",
        "LABEL release=one",
        "edit",
        "snapshot",
    ]))
    .unwrap();
    assert!(id.starts_with("sha256:"));
    let image: serde_json::Value =
        serde_json::from_slice(&f.ok(&["image", "inspect", "snapshot"])).unwrap();
    assert_eq!(image[0]["Id"], id.trim());
    assert_eq!(image[0]["RootFS"]["Layers"].as_array().unwrap().len(), 2);
    let config = &image[0]["Config"];
    assert_eq!(image[0]["Author"], "Tester");
    assert_eq!(image[0]["Comment"], "revision");
    assert_eq!(config["Labels"]["release"], "one");
    assert_eq!(config["Entrypoint"], serde_json::json!(["/new"]));
    f.ok(&["create", "--name", "copy", "snapshot"]);
    let copy = f.path("store/containers/copy/rootfs");
    assert!(!copy.join("payload").exists());
    assert_eq!(fs::read(copy.join("new")).unwrap(), b"edited");
    let record: serde_json::Value =
        serde_json::from_slice::<serde_json::Value>(&f.ok(&["inspect", "copy"])).unwrap()[0]
            .clone();
    assert_eq!(record["Path"], "/new");
    assert_eq!(record["Args"], serde_json::json!(["arg"]));
    let env = record["Config"]["Env"].as_array().unwrap();
    assert!(
        env.iter().any(|v| v == "KEY=new")
            && env.iter().any(|v| v == "KEEP=yes")
            && !env.iter().any(|v| v == "KEY=old")
    );
    assert!(f.ok(&["diff", "copy"]).is_empty());
    assert_eq!(
        fs::read(f.path("store/containers/box/rootfs/payload")).unwrap(),
        b"image"
    );
}

#[test]
fn commit_supports_untagged_images_and_rejects_invalid_snapshots_atomically() {
    let f = Fixture::new();
    let id = String::from_utf8(f.ok(&["container", "commit", "--pause=false", "box"])).unwrap();
    f.ok(&["create", "--name", "copy", id.trim()]);
    let before = fs::read(f.path("store/images.json")).unwrap();
    assert!(
        !f.run(&["commit", "-c", "RUN echo no", "box", "fixture"])
            .status
            .success()
    );
    fs::write(f.path("store/containers/box/rootfs/.wh.payload"), b"bad").unwrap();
    let error = f.run(&["commit", "box", "fixture"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("whiteout"));
    assert_eq!(fs::read(f.path("store/images.json")).unwrap(), before);
}

#[test]
fn images_keep_special_modes_and_files_in_closed_directories() {
    let fixture = Fixture::new();
    let mut archive = tar::Builder::new(Vec::new());
    for (path, mode, content) in [
        ("bin/", 0o755, None),
        ("bin/su", 0o4755, Some("su")),
        ("bin/wall", 0o2755, Some("wall")),
        ("tmp/", 0o1777, None),
        ("mail/", 0o2775, None),
        // Each file comes after the directory that is closed to writing.
        ("ro/", 0o555, None),
        ("ro/d/", 0o500, None),
        ("ro/d/f", 0o444, Some("f")),
        ("ro/g", 0o644, Some("g")),
    ] {
        let content = content.map(str::as_bytes);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(match content {
            Some(_) => tar::EntryType::Regular,
            None => tar::EntryType::Directory,
        });
        header.set_mode(mode);
        header.set_size(content.unwrap_or_default().len() as u64);
        let content = content.unwrap_or_default();
        archive.append_data(&mut header, path, content).unwrap();
    }
    let imported = fixture.stdin(&["import", "-", "base:1"], &archive.into_inner().unwrap());
    let stderr = String::from_utf8_lossy(&imported.stderr);
    assert!(imported.status.success(), "{stderr}");

    // Later steps and layers can still change what is in there, as root can.
    let context = fixture.path("context");
    fs::write(
        context.join("Dockerfile"),
        "FROM base:1 AS one\nCOPY payload /ro/d/new\nWORKDIR /ro/work\nFROM one\nCMD [\"/x\"]\n",
    )
    .unwrap();
    let context = context.to_str().unwrap();
    fixture.ok(&["build", "-t", "next:1", context]);
    // The same again, unpacked from the cache.
    fixture.ok(&["rmi", "next:1"]);
    fixture.ok(&["build", "-t", "next:1", context]);
    fixture.ok(&["create", "--name", "a", "-v", "data:/ro", "next:1"]);
    let root = fixture.path("store/containers/a/rootfs");
    let mode = |path: &str| fs::metadata(root.join(path)).unwrap().permissions().mode() & 0o7777;
    for (path, expected) in [
        ("bin/su", 0o4755),
        ("bin/wall", 0o2755),
        ("tmp", 0o1777),
        ("mail", 0o2775),
        ("ro", 0o555),
        ("ro/d", 0o500),
        ("ro/d/f", 0o444),
    ] {
        assert_eq!(mode(path), expected, "{path}: {:o}", mode(path));
    }
    assert_eq!(fs::read(root.join("ro/d/new")).unwrap(), b"image");
    assert!(root.join("ro/work").is_dir());
    let changed = String::from_utf8(fixture.ok(&["diff", "a"])).unwrap();
    assert_eq!(changed, "");

    // A layer that removes a closed directory.
    fs::set_permissions(root.join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(root.join("ro/d"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(root.join("ro/d")).unwrap();
    fs::set_permissions(root.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();
    fixture.ok(&["commit", "a", "less:1"]);
    fixture.ok(&["create", "--name", "b", "less:1"]);
    let less = fixture.path("store/containers/b/rootfs/ro");
    assert!(!less.join("d").exists() && less.join("g").exists());

    // Everything can be removed again, and nothing is left behind.
    fixture.ok(&["rm", "a", "b"]);
    fixture.ok(&["volume", "rm", "data"]);
    let left: Vec<_> = ["store", "store/containers", "store/volumes"]
        .iter()
        .flat_map(|path| fs::read_dir(fixture.path(path)).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            [".tmp", ".bocker-", ".removed-", "build-"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && name != "build-cache"
        })
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

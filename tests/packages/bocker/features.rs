use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Output},
    thread,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn cli(home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .args(args)
        .output()
        .unwrap()
}

fn output(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn builds_a_scratch_image_from_the_context() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nWORKDIR /app\nCOPY . .\nENV EXAMPLE=one\nCMD [\"/app/program\"]\n",
    )
    .unwrap();
    fs::write(context.join(".dockerignore"), "private\n").unwrap();
    fs::write(context.join("program"), "executable fixture").unwrap();
    fs::write(context.join("private"), "excluded").unwrap();
    output(cli(
        &home,
        &["build", "-t", "local:latest", context.to_str().unwrap()],
    ));
    output(cli(&home, &["create", "--name", "check", "local:latest"]));
    let bundle = home.join("containers/check");
    assert_eq!(
        fs::read_to_string(bundle.join("rootfs/app/program")).unwrap(),
        "executable fixture"
    );
    assert!(!bundle.join("rootfs/app/private").exists());
    let spec: Value =
        serde_json::from_slice(&fs::read(bundle.join("config.json")).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/app/program"]));
    assert!(
        spec["process"]["env"]
            .as_array()
            .unwrap()
            .contains(&json!("EXAMPLE=one"))
    );
}

/// The image's runtime settings (`Config`), from `bocker image inspect`.
fn image_config(home: &std::path::Path, reference: &str) -> Value {
    let inspected: Value =
        serde_json::from_str(&output(cli(home, &["image", "inspect", reference]))).unwrap();
    inspected[0]["Config"].clone()
}

#[test]
fn build_args_and_variables_follow_docker() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nENV BASEVAR=from-base\n",
    )
    .unwrap();
    output(cli(
        &home,
        &["build", "-t", "base:1", context.to_str().unwrap()],
    ));

    fs::write(
        context.join("Dockerfile"),
        r#"# Global arguments only reach FROM, or a stage that declares them again.
ARG BASE=base:missing
ARG GLOBAL=global
FROM ${BASE} AS first
ARG ONLY_FIRST=1
FROM $BASE
ARG BASE
ARG DIR=/srv
ARG NAME
ARG SPACED="two words"
ARG EMPTY=
ARG FILE=archive.tar.gz
LABEL ext=${FILE##*.} stem=${FILE%%.*} renamed=${FILE/tar/zip}
ENV HOME_DIR=$DIR/home GREETING="hello ${NAME:-nobody}"
WORKDIR ${DIR}
COPY ${SOURCE:-program} ./bin/
LABEL name=$NAME spaced=$SPACED kept='$NAME' escaped=\$NAME alt=${NAME:+set} \
      unset_alt=${MISSING:+set} empty=${EMPTY-unset} empty_colon=${EMPTY:-unset} \
      base=$BASE global=${GLOBAL:-hidden} only_first=${ONLY_FIRST:-hidden} \
      from_base=$BASEVAR quoted="${SPACED} here"
ARG UID
USER ${UID:-0}
EXPOSE ${PORT:-8080}
VOLUME ["${DIR}/data"]
STOPSIGNAL ${SIGNAL:-SIGTERM}
ENV DIR=/override
LABEL env_wins=$DIR
CMD ["echo", "$NAME"]
"#,
    )
    .unwrap();
    output(cli(
        &home,
        &[
            "build",
            "-t",
            "args:1",
            "--build-arg",
            "BASE=base:1",
            "--build-arg",
            "NAME=app",
            "--build-arg",
            "UID=4321",
            context.to_str().unwrap(),
        ],
    ));
    let config = image_config(&home, "args:1");
    let env: Vec<&str> = config["Env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for expected in [
        "BASEVAR=from-base",
        "HOME_DIR=/srv/home",
        "GREETING=hello app",
        "DIR=/override",
    ] {
        assert!(env.contains(&expected), "{expected}: {env:?}");
    }
    // Build arguments are not kept in the image.
    assert!(!env.iter().any(|e| e.starts_with("NAME=")), "{env:?}");
    assert_eq!(config["WorkingDir"], "/srv");
    assert_eq!(config["User"], "4321");
    assert_eq!(config["ExposedPorts"], json!({"8080/tcp": {}}));
    assert_eq!(config["Volumes"], json!({"/srv/data": {}}));
    assert_eq!(config["StopSignal"], "SIGTERM");
    // Exec-form CMD is not substituted.
    assert_eq!(config["Cmd"], json!(["echo", "$NAME"]));
    let labels = &config["Labels"];
    for (key, value) in [
        ("name", "app"),
        ("spaced", "two words"),
        ("kept", "$NAME"),
        ("escaped", "$NAME"),
        ("alt", "set"),
        ("unset_alt", ""),
        ("empty", ""),
        ("empty_colon", "unset"),
        ("base", "base:1"),
        ("global", "hidden"),
        ("only_first", "hidden"),
        ("from_base", "from-base"),
        ("quoted", "two words here"),
        ("env_wins", "/override"),
        ("ext", "gz"),
        ("stem", "archive"),
        ("renamed", "archive.zip.gz"),
    ] {
        assert_eq!(labels[key], value, "{key}: {labels}");
    }
    // Check the copied file as root (the image runs as a numeric user).
    fs::write(context.join("Dockerfile"), "FROM args:1\nUSER 0\n").unwrap();
    output(cli(
        &home,
        &["build", "-t", "check:1", context.to_str().unwrap()],
    ));
    output(cli(&home, &["create", "--name", "check", "check:1"]));
    assert_eq!(
        fs::read_to_string(home.join("containers/check/rootfs/srv/bin/program")).unwrap(),
        "fixture"
    );

    // ${VAR:?message} fails the build when VAR is unset or empty.
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nARG NEEDED\nLABEL x=${NEEDED:?set NEEDED}\n",
    )
    .unwrap();
    let failed = cli(
        &home,
        &["build", "-t", "fails:1", context.to_str().unwrap()],
    );
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("NEEDED: set NEEDED"),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
}

/// Serves `body` once at `path` with `Last-Modified`, returning the URL.
fn serve_file(path: &'static str, body: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(
            String::from_utf8_lossy(&request).starts_with(&format!("GET {path} ")),
            "{}",
            String::from_utf8_lossy(&request)
        );
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\
             Last-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    (format!("http://{addr}{path}"), server)
}

#[test]
fn build_options_and_add_follow_docker() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    fs::write(context.join("plain.txt"), "plain").unwrap();
    // A gzipped tar archive, which ADD unpacks.
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let mut header = tar::Header::new_gnu();
    header.set_size(6);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "inner/file.txt", &b"packed"[..])
        .unwrap();
    fs::write(
        context.join("archive.tar.gz"),
        archive.into_inner().unwrap().finish().unwrap(),
    )
    .unwrap();
    let (first_url, first) = serve_file("/download/remote.txt", "remote");
    let (second_url, second) = serve_file("/download/remote.txt", "remote");
    fs::write(
        context.join("Dockerfile"),
        format!(
            "FROM scratch AS base\nCOPY program /base-program\nLABEL stage=base\n\
             FROM base AS Final\nADD archive.tar.gz /unpacked/\nADD plain.txt /files/\n\
             ADD {first_url} /files/\nADD {second_url} /named.txt\nLABEL stage=final\n\
             FROM scratch\nLABEL stage=last\n"
        ),
    )
    .unwrap();
    let dir = context.to_str().unwrap();

    // Several tags, a target stage (case-insensitive) and labels that win
    // over the Dockerfile's.
    let built = output(cli(
        &home,
        &[
            "build",
            "-t",
            "one:1",
            "-t",
            "one:2",
            "--target",
            "final",
            "--label",
            "extra=yes",
            "--label",
            "stage=cli",
            dir,
        ],
    ));
    first.join().unwrap();
    second.join().unwrap();
    assert!(built.contains("one:1"), "{built}");
    let labels = image_config(&home, "one:1")["Labels"].clone();
    assert_eq!(labels, json!({"stage": "cli", "extra": "yes"}));
    assert_eq!(image_config(&home, "one:2"), image_config(&home, "one:1"));
    output(cli(
        &home,
        &["create", "--name", "check", "one:1", "/base-program"],
    ));
    let rootfs = home.join("containers/check/rootfs");
    let read = |path: &str| fs::read_to_string(rootfs.join(path)).unwrap();
    assert_eq!(read("base-program"), "fixture");
    assert_eq!(read("unpacked/inner/file.txt"), "packed");
    assert!(!rootfs.join("unpacked/archive.tar.gz").exists());
    assert_eq!(read("files/plain.txt"), "plain");
    assert_eq!(read("files/remote.txt"), "remote");
    assert_eq!(read("named.txt"), "remote");
    let downloaded = fs::metadata(rootfs.join("named.txt")).unwrap();
    assert_eq!(downloaded.permissions().mode() & 0o777, 0o600);
    assert_eq!(downloaded.mtime(), 1445412480);

    // Without -t the image is stored untagged; the build prints its ID.
    let images = |home| {
        output(cli(home, &["images", "-aq", "--no-trunc"]))
            .lines()
            .count()
    };
    let before = images(&home);
    let untagged = output(cli(&home, &["build", "--target", "base", dir]));
    let id = untagged.trim().rsplit(' ').next().unwrap().to_owned();
    assert!(id.starts_with("sha256:"), "{untagged}");
    assert_eq!(images(&home), before + 1);
    assert_eq!(image_config(&home, &id)["Labels"], json!({"stage": "base"}));

    let missing = cli(&home, &["build", "--target", "missing", dir]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr)
            .contains("failed to reach build target missing in Dockerfile"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
}

/// Each path in the last layer of a saved image, with its owner and mode.
fn layer_entries(
    home: &std::path::Path,
    image: &str,
) -> std::collections::BTreeMap<String, (u64, u64, u32)> {
    let saved = home.with_file_name(format!("{}.tar", image.replace([':', '/'], "_")));
    output(cli(home, &["save", "-o", saved.to_str().unwrap(), image]));
    let bytes = fs::read(&saved).unwrap();
    let mut files = std::collections::BTreeMap::new();
    for entry in tar::Archive::new(bytes.as_slice()).entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().to_string_lossy().into_owned();
        let mut body = Vec::new();
        entry.read_to_end(&mut body).unwrap();
        files.insert(name, body);
    }
    let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    let layer = manifest[0]["Layers"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap();
    let mut entries = std::collections::BTreeMap::new();
    for entry in tar::Archive::new(files[layer].as_slice())
        .entries()
        .unwrap()
    {
        let entry = entry.unwrap();
        let header = entry.header();
        let path = entry
            .path()
            .unwrap()
            .to_string_lossy()
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned();
        entries.insert(
            path,
            (
                header.uid().unwrap(),
                header.gid().unwrap(),
                header.mode().unwrap() & 0o7777,
            ),
        );
    }
    entries
}

/// Disk images are mostly holes. The layer holds them in full, as Docker's
/// do: Docker refuses the sparse entries of GNU tar.
#[test]
fn builds_copy_files_with_holes() {
    use std::os::unix::fs::FileExt;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    const SIZE: u64 = 4 << 20;
    let empty = fs::File::create(context.join("empty.img")).unwrap();
    empty.set_len(SIZE).unwrap();
    let disk = fs::File::create(context.join("disk.img")).unwrap();
    disk.set_len(SIZE).unwrap();
    disk.write_all_at(b"data", SIZE / 2).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch AS one\nCOPY . /disks/\nFROM scratch\nCOPY --from=one /disks /disks\n",
    )
    .unwrap();
    let result = cli(
        &home,
        &["build", "-t", "disks:1", context.to_str().unwrap()],
    );
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(!stderr.contains("[Warning]"), "{stderr}");
    output(result);

    let saved = root.path().join("saved.tar");
    output(cli(
        &home,
        &["save", "-o", saved.to_str().unwrap(), "disks:1"],
    ));
    let mut kinds = Vec::new();
    for entry in tar::Archive::new(fs::File::open(&saved).unwrap())
        .entries()
        .unwrap()
    {
        let mut bytes = Vec::new();
        entry.unwrap().read_to_end(&mut bytes).unwrap();
        for file in tar::Archive::new(bytes.as_slice()).entries().unwrap() {
            let Ok(file) = file else { break }; // not a layer
            if file.path().unwrap().extension().is_some_and(|e| e == "img") {
                kinds.push((file.header().entry_type(), file.size()));
            }
        }
    }
    assert_eq!(kinds, [(tar::EntryType::Regular, SIZE); 2]);

    output(cli(&home, &["create", "--name", "check", "disks:1", "/x"]));
    let disks = home.join("containers/check/rootfs/disks");
    for name in ["empty.img", "disk.img"] {
        let copy = fs::read(disks.join(name)).unwrap();
        assert!(copy == fs::read(context.join(name)).unwrap(), "{name}");
    }
}

/// The warning comes before the build reads the files, which can take hours.
#[test]
fn builds_warn_about_a_very_large_context_first() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir_all(context.join("vm")).unwrap();
    let disk = fs::File::create(context.join("vm/disk.img")).unwrap();
    disk.set_len(64 << 30).unwrap();
    fs::write(context.join("Dockerfile"), "FROM scratch\nCOPY . /all/\n").unwrap();
    // Ends the build at the first file, before the disk.
    fs::write(context.join("a"), "").unwrap();
    fs::set_permissions(context.join("a"), fs::Permissions::from_mode(0o000)).unwrap();
    let build = || {
        let result = cli(&home, &["build", context.to_str().unwrap()]);
        assert!(!result.status.success());
        String::from_utf8(result.stderr).unwrap()
    };
    let stderr = build();
    assert!(
        stderr.starts_with(
            "[Warning] COPY . /all/ reads 68.7GB from the build context, most of it in vm (68.7GB)."
        ),
        "{stderr}"
    );
    fs::write(context.join(".dockerignore"), "vm\n").unwrap();
    let stderr = build();
    assert!(!stderr.contains("[Warning]"), "{stderr}");
}

#[test]
fn builds_store_hard_links_once() {
    // BusyBox has one program with 400 names. A copy for each name turned an
    // image of 2 MB into one of 417 MB.
    let program = vec![b'x'; 100_000];
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir_all(context.join("tree")).unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(program.len() as u64);
    header.set_mode(0o755);
    header.set_uid(7);
    archive
        .append_data(&mut header, "bin/busybox", program.as_slice())
        .unwrap();
    header.set_entry_type(tar::EntryType::Link);
    header.set_size(0);
    for name in ["bin/cat", "bin/sh"] {
        archive
            .append_link(&mut header, name, "bin/busybox")
            .unwrap();
    }
    let base = root.path().join("base.tar");
    fs::write(&base, archive.into_inner().unwrap()).unwrap();
    output(cli(&home, &["import", base.to_str().unwrap(), "base:1"]));
    fs::write(context.join("tree/one"), &program).unwrap();
    fs::hard_link(context.join("tree/one"), context.join("tree/two")).unwrap();
    fs::write(context.join("small"), "small").unwrap();

    let dir = context.to_str().unwrap();
    // Builds an image, checks that two names are one file in its
    // containers, and returns the size of the image.
    let build = |dockerfile: &str, one: &str, two: &str| {
        use std::os::unix::fs::MetadataExt;
        fs::write(context.join("Dockerfile"), dockerfile).unwrap();
        output(cli(&home, &["build", "--no-cache", "-t", "linked:1", dir]));
        output(cli(
            &home,
            &["create", "--name", "check", "linked:1", "/program"],
        ));
        let rootfs = home.join("containers/check/rootfs");
        let inode = |name: &str| fs::metadata(rootfs.join(name)).unwrap().ino();
        assert_eq!(fs::read(rootfs.join(two)).unwrap(), program);
        assert_eq!(inode(one), inode(two), "{dockerfile}: {one}, {two}");
        output(cli(&home, &["rm", "check"]));
        let image = output(cli(&home, &["image", "inspect", "linked:1"]));
        let image: Value = serde_json::from_str(&image).unwrap();
        image[0]["Size"].as_u64().unwrap()
    };

    let size = build("FROM base:1\nCOPY small /small\n", "bin/busybox", "bin/cat");
    assert!(size < 150_000, "one COPY onto the base: {size}");
    let owners = layer_entries(&home, "linked:1");
    for name in ["bin/busybox", "bin/cat", "bin/sh"] {
        assert_eq!((owners[name].0, owners[name].2), (7, 0o755), "{name}");
    }

    let size = build(
        "FROM base:1 AS one\nFROM scratch\nCOPY --from=one /bin /bin\n",
        "bin/busybox",
        "bin/sh",
    );
    assert!(size < 150_000, "COPY --from: {size}");

    let size = build(
        "FROM scratch\nCOPY --chown=5 --chmod=755 tree /tree\n",
        "tree/one",
        "tree/two",
    );
    assert!(size < 150_000, "COPY from the context: {size}");
    let owners = layer_entries(&home, "linked:1");
    assert_eq!(owners["tree/one"], (5, 5, 0o755));
    assert_eq!(owners["tree/two"], (5, 5, 0o755));

    // Files that share a name in turn: the last one wins, and a link to the
    // first must not get its content.
    fs::create_dir_all(context.join("a")).unwrap();
    fs::create_dir_all(context.join("b")).unwrap();
    fs::write(context.join("a/f"), &program).unwrap();
    fs::hard_link(context.join("a/f"), context.join("a/g")).unwrap();
    fs::write(context.join("b/f"), "other").unwrap();
    build("FROM scratch\nCOPY a/f b/f a/g /d/\n", "d/g", "d/g");
}

#[test]
fn copy_options_set_owners_and_modes_in_the_layer() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir_all(context.join("tree/sub")).unwrap();
    fs::write(context.join("tree/a"), "a").unwrap();
    fs::write(context.join("tree/sub/b"), "b").unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    fs::write(context.join("plain.txt"), "plain").unwrap();
    fs::write(
        context.join("passwd"),
        "root:x:0:0:root:/root:/bin/sh\napp:x:1000:1000::/home/app:/bin/sh\n",
    )
    .unwrap();
    fs::write(context.join("group"), "root:x:0:\nstaff:x:50:app\n").unwrap();
    // COPY keeps the context's modes, so don't let the umask choose them.
    for file in [
        "tree/a",
        "tree/sub/b",
        "program",
        "plain.txt",
        "passwd",
        "group",
    ] {
        fs::set_permissions(
            context.join(file),
            std::os::unix::fs::PermissionsExt::from_mode(0o644),
        )
        .unwrap();
    }
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(6);
    header.set_mode(0o644);
    header.set_uid(77);
    header.set_cksum();
    archive
        .append_data(&mut header, "inner/file.txt", &b"packed"[..])
        .unwrap();
    fs::write(context.join("archive.tar"), archive.into_inner().unwrap()).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY passwd group /etc/\n\
         COPY --chown=app:staff --chmod=640 program /owned/program\n\
         COPY --chown=1234 tree /tree/\n\
         ADD --chown=app --chmod=0700 archive.tar /unpacked/\n\
         COPY --link plain.txt /linked.txt\n\
         COPY --link=false --chmod=755 plain.txt /exec.txt\n",
    )
    .unwrap();
    let dir = context.to_str().unwrap();
    output(cli(&home, &["build", "-t", "owned:1", dir]));
    let entries = layer_entries(&home, "owned:1");
    let at = |path: &str| {
        *entries
            .get(path)
            .unwrap_or_else(|| panic!("{path}: {entries:?}"))
    };
    assert_eq!(at("etc/passwd"), (0, 0, 0o644));
    assert_eq!(at("owned/program"), (1000, 50, 0o640));
    assert_eq!(at("tree/a").0, 1234);
    assert_eq!(at("tree/a").1, 1234);
    assert_eq!(at("tree/sub").0, 1234);
    assert_eq!(at("tree/sub/b").1, 1234);
    // As in Docker, `--chmod` is not for the files of an archive.
    assert_eq!(at("unpacked/inner/file.txt"), (1000, 1000, 0o644));
    assert_eq!(at("linked.txt").0, 0);
    assert_eq!(at("exec.txt"), (0, 0, 0o755));

    // Owners carry through an image used as a base.
    fs::write(
        context.join("Dockerfile"),
        "FROM owned:1\nCOPY plain.txt /again.txt\n",
    )
    .unwrap();
    output(cli(&home, &["build", "-t", "child:1", dir]));
    let entries = layer_entries(&home, "child:1");
    assert_eq!(entries["owned/program"], (1000, 50, 0o640));
    assert_eq!(entries["again.txt"].0, 0);

    for (dockerfile, message) in [
        (
            "FROM owned:1\nCOPY --chown=nobody plain.txt /x\n",
            "unable to find user nobody",
        ),
        (
            "FROM owned:1\nCOPY --chown=app:nogroup plain.txt /x\n",
            "nogroup",
        ),
        (
            "FROM scratch\nCOPY --chmod=9z plain.txt /x\n",
            "invalid --chmod",
        ),
        (
            "FROM scratch\nCOPY --bogus plain.txt /x\n",
            "unsupported COPY option --bogus",
        ),
    ] {
        fs::write(context.join("Dockerfile"), dockerfile).unwrap();
        let failed = cli(&home, &["build", "-t", "fails:1", dir]);
        assert!(!failed.status.success(), "{dockerfile}");
        let stderr = String::from_utf8_lossy(&failed.stderr);
        assert!(stderr.contains(message), "{dockerfile}: {stderr}");
    }
}

#[test]
fn onbuild_triggers_run_in_the_child_build() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("context");
    fs::create_dir_all(&context).unwrap();
    fs::write(context.join("plain.txt"), "plain").unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nENV NAME=world\n\
         ONBUILD COPY plain.txt /triggered.txt\n\
         onbuild label greeting=hello-$NAME\n",
    )
    .unwrap();
    let dir = context.to_str().unwrap();
    output(cli(&home, &["build", "-t", "base:1", dir]));
    let config = image_config(&home, "base:1");
    assert_eq!(
        config["OnBuild"],
        serde_json::json!([
            "COPY plain.txt /triggered.txt",
            "LABEL greeting=hello-$NAME"
        ])
    );
    // The triggers do not run in the image that declares them.
    assert!(config["Labels"]["greeting"].is_null(), "{config}");
    assert!(!layer_entries(&home, "base:1").contains_key("triggered.txt"));

    fs::write(context.join("Dockerfile"), "FROM base:1\nENV AFTER=1\n").unwrap();
    output(cli(&home, &["build", "-t", "child:1", dir]));
    let config = image_config(&home, "child:1");
    assert_eq!(config["Labels"]["greeting"], "hello-world");
    // Docker does not pass triggers on to grandchildren.
    assert!(
        config["OnBuild"].is_null() || config["OnBuild"] == serde_json::json!([]),
        "{config}"
    );
    assert!(layer_entries(&home, "child:1").contains_key("triggered.txt"));

    // A stage built from a stage with triggers runs them too.
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch AS first\nONBUILD COPY plain.txt /from-stage.txt\n\
         FROM first\nENV DONE=1\n",
    )
    .unwrap();
    output(cli(&home, &["build", "-t", "staged:1", dir]));
    assert!(layer_entries(&home, "staged:1").contains_key("from-stage.txt"));

    for (dockerfile, message) in [
        (
            "FROM scratch\nONBUILD ONBUILD COPY plain.txt /x\n",
            "Chaining ONBUILD via `ONBUILD ONBUILD` isn't allowed",
        ),
        (
            "FROM scratch\nONBUILD FROM scratch\n",
            "FROM isn't allowed as an ONBUILD trigger",
        ),
        (
            "FROM scratch\nONBUILD MAINTAINER someone\n",
            "MAINTAINER isn't allowed as an ONBUILD trigger",
        ),
        ("FROM scratch\nONBUILD\n", "ONBUILD requires"),
    ] {
        fs::write(context.join("Dockerfile"), dockerfile).unwrap();
        let stderr = failure(cli(&home, &["build", "-t", "fails:1", dir]));
        assert!(stderr.contains(message), "{dockerfile}: {stderr}");
    }
}

#[test]
fn compose_config_preserves_service_options_and_rejects_cycles() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let file = root.path().join("compose.yaml");
    fs::write(&file, "services:\n  web:\n    image: example:latest\n    ports: ['127.0.0.1:8080:80']\n    environment: { MODE: dev }\n    depends_on: [db]\n  db:\n    image: example:latest\n").unwrap();
    let result = output(cli(
        &home,
        &["compose", "-f", file.to_str().unwrap(), "config"],
    ));
    assert!(result.contains("host_ip: 127.0.0.1"));
    assert!(result.contains("published: '8080'"));
    assert!(result.contains("MODE"));
    fs::write(
        &file,
        "services:\n  db: { image: example, volumes: ['data:/data'] }\nvolumes:\n  data: {}\n",
    )
    .unwrap();
    assert!(
        output(cli(
            &home,
            &["compose", "-f", file.to_str().unwrap(), "config"]
        ))
        .contains("source: data")
    );
    fs::write(&file, "services:\n  web: { image: example, depends_on: [db] }\n  db: { image: example, depends_on: [web] }\n").unwrap();
    let error = cli(&home, &["compose", "-f", file.to_str().unwrap(), "config"]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("cycle"));
}

#[test]
fn compose_keeps_restart_policies_and_health_checks_and_validates_them() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let file = root.path().join("compose.yaml");
    let config = |text: &str| {
        fs::write(&file, text).unwrap();
        cli(&home, &["compose", "-f", file.to_str().unwrap(), "config"])
    };
    let result = output(config(
        "services:\n  web:\n    image: example\n    restart: on-failure:3\n    healthcheck:\n      test: [CMD, probe, --quick]\n      interval: 5s\n      timeout: 2s\n      retries: 4\n      start_period: 1m\n",
    ));
    for expected in ["on-failure:3", "probe", "interval: 5s", "start_period: 1m"] {
        assert!(result.contains(expected), "{expected}: {result}");
    }
    output(config(
        "services:\n  web: { image: example, healthcheck: { disable: true } }\n",
    ));
    for (text, message) in [
        (
            "services:\n  web: { image: example, restart: sometimes }\n",
            "invalid restart policy",
        ),
        (
            "services:\n  web: { image: example, healthcheck: { test: probe, interval: soon } }\n",
            "invalid health interval",
        ),
        (
            "services:\n  web: { image: example, healthcheck: { test: [RUN, probe] } }\n",
            "healthcheck test must start with CMD, CMD-SHELL or NONE",
        ),
    ] {
        let error = config(text);
        assert!(!error.status.success(), "{text}");
        let stderr = String::from_utf8_lossy(&error.stderr);
        assert!(stderr.contains(message), "{text}: {stderr}");
    }
}

#[test]
fn invalid_publish_mapping_fails_before_image_lookup() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let result = cli(&home, &["create", "-p", "80:bad", "missing"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid container port"));
}

fn registry(commands: &[&str]) -> (String, thread::JoinHandle<()>) {
    let configurations = commands
        .iter()
        .map(|command| {
            let architecture = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                other => other,
            };
            let config = serde_json::to_vec(&json!({
                "os": "linux", "architecture": architecture,
                "rootfs": {"type": "layers", "diff_ids": []},
                "config": {"Cmd": [command]}
            }))
            .unwrap();
            let digest = format!("sha256:{:x}", Sha256::digest(&config));
            let manifest = serde_json::to_vec(&json!({
                "schemaVersion": 2, "config": {"digest": digest, "size": config.len()}, "layers": []
            }))
            .unwrap();
            (digest, manifest, config)
        })
        .collect::<Vec<_>>();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for (digest, manifest, config) in configurations {
            for (expected, body) in [
                (String::from("/v2/test/manifests/latest"), manifest),
                (format!("/v2/test/blobs/{digest}"), config),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                assert!(String::from_utf8_lossy(&request).starts_with(&format!("GET {expected} ")));
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(&body).unwrap();
            }
        }
    });
    (format!("{addr}/test"), server)
}

#[test]
fn pulls_a_digest_verified_linux_image_from_a_registry() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/program"]);
    output(cli(
        &home,
        &["image", "pull", "--insecure-registry", &image],
    ));
    server.join().unwrap();
    assert!(output(cli(&home, &["images"])).contains(&format!("{image}:latest")));
}

#[test]
fn create_pulls_missing_images_and_reuses_the_local_copy() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/program"]);
    output(cli(
        &home,
        &["create", "--insecure-registry", "--name", "first", &image],
    ));
    server.join().unwrap();
    output(cli(
        &home,
        &["create", "--insecure-registry", "--name", "cached", &image],
    ));
    let bundle = home.join("containers/cached/config.json");
    let spec: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/program"]));
}

#[test]
fn always_refreshes_an_image_and_pull_never_uses_only_local_data() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/original", "/refreshed"]);
    let missing = cli(
        &home,
        &["run", "--pull=never", "--insecure-registry", &image],
    );
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("not loaded"));
    assert!(!output(cli(&home, &["images"])).contains(&image));

    output(cli(&home, &["pull", "--insecure-registry", &image]));
    output(cli(
        &home,
        &[
            "create",
            "--pull=always",
            "--insecure-registry",
            "--name",
            "fresh",
            &image,
        ],
    ));
    server.join().unwrap();
    output(cli(
        &home,
        &["create", "--pull=never", "--name", "local", &image],
    ));
    let bundle = home.join("containers/local/config.json");
    let spec: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    assert_eq!(spec["process"]["args"], json!(["/refreshed"]));
}

fn serve_archive(body: Vec<u8>, response: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        assert!(request.starts_with(b"GET /rootfs.tar HTTP/1.1\r\n"));
        write!(
            socket,
            "HTTP/1.1 {response}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        socket.write_all(&body).unwrap();
    });
    (format!("http://{addr}/rootfs.tar"), server)
}

#[test]
fn imports_an_http_archive_and_preserves_tags_on_download_errors() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("store");
    let mut archive = tar::Builder::new(Vec::new());
    let data = b"downloaded filesystem";
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, "message", &data[..])
        .unwrap();
    let archive = archive.into_inner().unwrap();
    let (url, server) = serve_archive(archive, "200 OK");
    output(cli(
        &home,
        &["import", "-c", "CMD /sample", &url, "local/downloaded"],
    ));
    server.join().unwrap();
    let history = output(cli(
        &home,
        &["history", "--format", "json", "local/downloaded"],
    ));
    let row: Value = serde_json::from_str(history.trim()).unwrap();
    assert_eq!(row["Comment"], format!("Imported from {url}"));
    output(cli(
        &home,
        &[
            "create",
            "--pull=never",
            "--name",
            "downloaded",
            "local/downloaded",
        ],
    ));
    assert_eq!(
        fs::read(home.join("containers/downloaded/rootfs/message")).unwrap(),
        data
    );

    let before = fs::read(home.join("images.json")).unwrap();
    for (body, status, expected) in [
        (b"not found".to_vec(), "404 Not Found", "404"),
        (
            b"invalid tar".to_vec(),
            "200 OK",
            "invalid root filesystem archive",
        ),
    ] {
        let (url, server) = serve_archive(body, status);
        let result = cli(&home, &["import", &url, "local/downloaded"]);
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "{error}"
        );
        server.join().unwrap();
        assert_eq!(fs::read(home.join("images.json")).unwrap(), before);
    }
}

/// A loopback HTTP server answering request targets from fixed routes.
/// Unknown targets get 404. Records every request target it receives.
struct Routes {
    address: String,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

type Route = (u16, Vec<(String, String)>, Vec<u8>);

impl Routes {
    fn new(routes: Vec<(String, Route)>) -> Self {
        use std::sync::{Arc, Mutex, atomic::AtomicBool, atomic::Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (worker_seen, worker_stop) = (seen.clone(), stop.clone());
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Relaxed) {
                let mut socket = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(2));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let line = String::from_utf8_lossy(&request).into_owned();
                let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
                worker_seen.lock().unwrap().push(target.clone());
                let (status, headers, body) = routes
                    .iter()
                    .find(|(path, _)| *path == target)
                    .map(|(_, route)| route.clone())
                    .unwrap_or((404, Vec::new(), b"{}".to_vec()));
                let mut head = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (name, value) in headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                head.push_str("\r\n");
                socket.write_all(head.as_bytes()).unwrap();
                socket.write_all(&body).unwrap();
            }
        });
        Self {
            address,
            seen,
            stop,
            worker: Some(worker),
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn json_route(path: &str, body: Value) -> (String, Route) {
    (
        path.to_owned(),
        (200, Vec::new(), serde_json::to_vec(&body).unwrap()),
    )
}

const ALPINE: &str = "A minimal Docker image based on Alpine Linux with a complete package index";

fn search_results() -> Value {
    json!({"num_results": 2, "query": "alp", "results": [
        {"name": "alpine", "description": ALPINE, "star_count": 11000, "is_official": true, "is_automated": false},
        {"name": "someone/alp-tools", "description": "tools\nfor alp", "star_count": 3, "is_official": false, "is_automated": false}
    ]})
}

#[test]
fn search_lists_registry_results_in_a_truncated_table() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let server = Routes::new(vec![json_route("/v1/search?q=alp&n=25", search_results())]);
    let term = format!("{}/alp", server.address);
    let table = output(cli(&home, &["search", "--insecure-registry", &term]));
    let lines: Vec<_> = table.lines().collect();
    assert_eq!(lines.len(), 3, "{table}");
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["NAME", "DESCRIPTION", "STARS", "OFFICIAL"]
    );
    assert!(lines[1].starts_with("alpine "), "{table}");
    assert!(
        lines[1].contains("A minimal Docker image based on Alpine Linux…"),
        "{table}"
    );
    assert!(lines[1].ends_with("11000     [OK]"), "{table}");
    assert!(lines[2].contains("tools for alp"), "{table}");
    assert_eq!(lines[2].split_whitespace().last(), Some("3"), "{table}");
    assert_eq!(server.seen(), ["/v1/search?q=alp&n=25"]);
}

#[test]
fn search_filters_limits_and_formats_results() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let server = Routes::new(vec![json_route("/v1/search?q=alp&n=5", search_results())]);
    let term = format!("{}/alp", server.address);
    let format = "{{.Name}}|{{.StarCount}}|{{.IsOfficial}}|{{.Description}}";
    let args = [
        "search",
        "--insecure-registry",
        "--limit",
        "5",
        "--no-trunc",
        "--filter",
        "stars=10",
        "--filter",
        "is-official=true",
        "--format",
        format,
        &term,
    ];
    assert_eq!(
        output(cli(&home, &args)),
        format!("alpine|11000|[OK]|{ALPINE}\n")
    );
}

#[test]
fn search_validates_limits_and_filters_before_contacting_a_registry() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    for (args, message) in [
        (&["search", "--limit", "0", "alp"][..], "[1, 100]"),
        (&["search", "--limit", "101", "alp"][..], "[1, 100]"),
        (
            &["search", "--filter", "colour=blue", "alp"][..],
            "invalid filter",
        ),
        (
            &["search", "--filter", "stars=many", "alp"][..],
            "invalid filter",
        ),
    ] {
        let result = cli(&home, args);
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }
}

#[test]
fn search_falls_back_to_the_paginated_registry_catalog() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let next = "</v2/_catalog?last=team%2Fbusybox&n=100>; rel=\"next\"".to_owned();
    let server = Routes::new(vec![
        (
            "/v2/_catalog?n=100".to_owned(),
            (
                200,
                vec![("Link".to_owned(), next)],
                serde_json::to_vec(&json!({"repositories": ["team/alpine", "team/busybox"]}))
                    .unwrap(),
            ),
        ),
        json_route(
            "/v2/_catalog?last=team%2Fbusybox&n=100",
            json!({"repositories": ["zeta/alpha"]}),
        ),
    ]);
    let term = format!("{}/alp", server.address);
    let format = "{{.Name}}|{{.StarCount}}|{{.IsOfficial}}";
    let listed = output(cli(
        &home,
        &["search", "--insecure-registry", "--format", format, &term],
    ));
    let address = &server.address;
    assert_eq!(
        listed,
        format!("{address}/team/alpine|0|\n{address}/zeta/alpha|0|\n")
    );
    assert_eq!(server.seen()[0], "/v1/search?q=alp&n=25");
}

/// An image index with linux/amd64, linux/arm64 and linux/arm/v7 entries.
/// Returns the server and each platform's config digest, which is its image ID.
fn platform_registry() -> (Routes, Vec<(&'static str, String)>) {
    let mut routes = Vec::new();
    let mut entries = Vec::new();
    let mut ids = Vec::new();
    for (name, architecture, variant) in [
        ("linux/amd64", "amd64", None),
        ("linux/arm64", "arm64", None),
        ("linux/arm/v7", "arm", Some("v7")),
    ] {
        let mut config = json!({"os": "linux", "architecture": architecture,
            "rootfs": {"type": "layers", "diff_ids": []}, "config": {"Cmd": [name]}});
        let mut platform = json!({"os": "linux", "architecture": architecture});
        if let Some(variant) = variant {
            config["variant"] = json!(variant);
            platform["variant"] = json!(variant);
        }
        let config = serde_json::to_vec(&config).unwrap();
        let config_digest = format!("sha256:{:x}", Sha256::digest(&config));
        let manifest = serde_json::to_vec(&json!({"schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"mediaType": "application/vnd.oci.image.config.v1+json",
                "digest": config_digest, "size": config.len()},
            "layers": []}))
        .unwrap();
        let manifest_digest = format!("sha256:{:x}", Sha256::digest(&manifest));
        entries.push(
            json!({"mediaType": "application/vnd.oci.image.manifest.v1+json",
            "digest": manifest_digest, "size": manifest.len(), "platform": platform}),
        );
        routes.push((
            format!("/v2/multi/manifests/{manifest_digest}"),
            (200, Vec::new(), manifest),
        ));
        routes.push((
            format!("/v2/multi/blobs/{config_digest}"),
            (200, Vec::new(), config),
        ));
        ids.push((name, config_digest));
    }
    let index = json!({"schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json", "manifests": entries});
    routes.push(json_route("/v2/multi/manifests/latest", index));
    let single = ids[0].1.clone();
    let config = routes
        .iter()
        .find(|(path, _)| path.ends_with(&single))
        .unwrap()
        .1
        .2
        .clone();
    routes.push((
        "/v2/single/manifests/latest".to_owned(),
        (
            200,
            Vec::new(),
            serde_json::to_vec(&json!({"schemaVersion": 2,
                "config": {"digest": single, "size": config.len()}, "layers": []}))
            .unwrap(),
        ),
    ));
    routes.push((
        format!("/v2/single/blobs/{single}"),
        (200, Vec::new(), config),
    ));
    (Routes::new(routes), ids)
}

fn image_id(home: &std::path::Path, image: &str) -> String {
    let inspected: Value =
        serde_json::from_str(&output(cli(home, &["image", "inspect", image]))).unwrap();
    inspected[0]["Id"].as_str().unwrap().to_owned()
}

#[test]
fn pull_selects_the_requested_platform_from_an_index() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (server, ids) = platform_registry();
    let image = format!("{}/multi", server.address);
    let pull = |command: &[&str], platform: &str| {
        let mut args = command.to_vec();
        args.extend(["--platform", platform, "--insecure-registry", &image]);
        output(cli(&home, &args));
        image_id(&home, &image)
    };
    assert_eq!(pull(&["pull"], "linux/arm64"), ids[1].1);
    assert_eq!(pull(&["image", "pull"], "linux/arm/v7"), ids[2].1);
    assert_eq!(pull(&["pull"], "amd64"), ids[0].1);
}

#[test]
fn pull_reports_missing_platforms_and_mismatched_single_manifests() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (server, _) = platform_registry();
    let pull = |image: &str, platform: &str| {
        let image = format!("{}/{image}", server.address);
        let args = [
            "pull",
            "--platform",
            platform,
            "--insecure-registry",
            &image,
        ];
        let result = cli(&home, &args);
        assert!(!result.status.success());
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    let missing = pull("multi", "linux/s390x");
    assert!(missing.contains("no linux/s390x manifest"), "{missing}");
    let mismatched = pull("single", "linux/arm64");
    assert!(mismatched.contains("is not linux/arm64"), "{mismatched}");
    let invalid = pull("multi", "linux/arm64/v8/extra");
    assert!(invalid.contains("invalid platform"), "{invalid}");
}

#[test]
fn create_uses_the_requested_platform_and_pulls_when_the_local_image_differs() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (server, ids) = platform_registry();
    let image = format!("{}/multi", server.address);
    let host = match std::env::consts::ARCH {
        "aarch64" => "linux/arm64",
        _ => "linux/amd64",
    };
    let foreign = if host == "linux/amd64" {
        "linux/arm64"
    } else {
        "linux/amd64"
    };
    let id = |platform: &str| ids.iter().find(|(p, _)| *p == platform).unwrap().1.clone();
    let create = |name: &str, extra: &[&str]| {
        let mut args = vec!["create", "--insecure-registry", "--name", name];
        args.extend(extra);
        args.push(&image);
        cli(&home, &args)
    };
    output(cli(
        &home,
        &["pull", "--insecure-registry", "--platform", foreign, &image],
    ));
    assert_eq!(image_id(&home, &image), id(foreign));

    let never = create("never", &["--pull=never", "--platform", host]);
    assert!(!never.status.success());
    let stderr = String::from_utf8_lossy(&never.stderr);
    assert!(
        stderr.contains("does not match the specified platform")
            && stderr.contains(&format!("wanted {host}, actual: {foreign}")),
        "{stderr}"
    );

    output(create("first", &["--platform", host]));
    assert_eq!(image_id(&home, &image), id(host));
    let requests = server.seen().len();
    output(create("again", &["--platform", host]));
    assert_eq!(
        server.seen().len(),
        requests,
        "a matching local image was pulled again"
    );
}

#[test]
fn run_rejects_an_invalid_platform_before_pulling() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let result = cli(
        &home,
        &["run", "--platform", "linux/arm64/v8/x", "127.0.0.1:9/none"],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("invalid platform"), "{stderr}");
}

fn scratch_image(root: &std::path::Path, home: &std::path::Path) {
    let context = root.join("limits-context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY program /program\nCMD [\"/program\"]\n",
    )
    .unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    output(cli(
        home,
        &["build", "-t", "limits", context.to_str().unwrap()],
    ));
}

fn spec(home: &std::path::Path, name: &str) -> Value {
    serde_json::from_slice(
        &fs::read(home.join("containers").join(name).join("config.json")).unwrap(),
    )
    .unwrap()
}

fn mount_options(spec: &Value, destination: &str) -> Vec<String> {
    let mount = spec["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["destination"] == destination)
        .unwrap();
    serde_json::from_value(mount["options"].clone()).unwrap()
}

#[test]
fn create_applies_resource_limits_and_security_options() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "limits",
            "--cap-drop",
            "ALL",
            "-m",
            "64m",
            "--memory-reservation",
            "32m",
            "--memory-swap",
            "128m",
            "--cpus",
            "0.5",
            "--cpu-shares",
            "512",
            "--cpuset-cpus",
            "0",
            "--pids-limit",
            "50",
            "--ulimit",
            "nofile=1024:2048",
            "--ulimit",
            "nproc=64",
            "--shm-size",
            "128m",
            "--read-only",
            "--cap-add",
            "net_bind_service",
            "--cap-add",
            "CAP_CHOWN",
            "--security-opt",
            "no-new-privileges=false",
            "limits",
        ],
    ));
    let spec = spec(&home, "limits");
    let resources = &spec["linux"]["resources"];
    assert_eq!(
        resources["memory"],
        json!({"limit": 67108864, "reservation": 33554432, "swap": 134217728})
    );
    assert_eq!(
        resources["cpu"],
        json!({"quota": 50000, "period": 100000, "shares": 512, "cpus": "0"})
    );
    assert_eq!(resources["pids"], json!({"limit": 50}));
    assert_eq!(
        spec["process"]["rlimits"],
        json!([
            {"type": "RLIMIT_NOFILE", "soft": 1024, "hard": 2048},
            {"type": "RLIMIT_NPROC", "soft": 64, "hard": 64}
        ])
    );
    assert!(mount_options(&spec, "/dev/shm").contains(&"size=134217728".to_owned()));
    assert_eq!(spec["root"]["readonly"], true);
    let caps = json!(["CAP_CHOWN", "CAP_NET_BIND_SERVICE"]);
    for set in ["bounding", "permitted", "effective"] {
        assert_eq!(spec["process"]["capabilities"][set], caps, "{set}");
    }
    assert_eq!(spec["process"]["capabilities"]["ambient"], json!([]));
    assert_eq!(spec["process"]["noNewPrivileges"], false);
    assert!(spec["linux"]["seccomp"].is_object());
    let record: Value =
        serde_json::from_str::<serde_json::Value>(&output(cli(&home, &["inspect", "limits"])))
            .unwrap()[0]
            .clone();
    assert_eq!(record["HostConfig"]["PidsLimit"], 50);

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "unlimited",
            "-m",
            "64m",
            "--memory-swap",
            "-1",
            "--pids-limit",
            "-1",
            "limits",
        ],
    ));
    let spec = self::spec(&home, "unlimited");
    assert_eq!(
        spec["linux"]["resources"]["memory"],
        json!({"limit": 67108864, "swap": -1})
    );
    assert!(spec["linux"]["resources"]["pids"].is_null());
}

/// What containers get without `--cap-add`, in the order of the spec.
const DEFAULT_CAPABILITIES: [&str; 7] = [
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_FOWNER",
    "CAP_KILL",
    "CAP_NET_BIND_SERVICE",
    "CAP_SETGID",
    "CAP_SETUID",
];

#[test]
fn create_keeps_strict_defaults_without_runtime_options() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["create", "--name", "plain", "limits"]));
    let spec = spec(&home, "plain");
    assert!(spec["linux"]["resources"].is_null());
    assert!(spec["process"]["rlimits"].is_null());
    assert_eq!(spec["root"]["readonly"], false);
    // Enough to listen on port 80, take over folders and switch users.
    for set in ["bounding", "permitted", "effective"] {
        assert_eq!(
            spec["process"]["capabilities"][set],
            json!(DEFAULT_CAPABILITIES),
            "{set}"
        );
    }
    for set in ["inheritable", "ambient"] {
        assert_eq!(spec["process"]["capabilities"][set], json!([]), "{set}");
    }
    assert_eq!(spec["process"]["noNewPrivileges"], true);
    assert!(spec["linux"]["seccomp"].is_object());
    assert!(mount_options(&spec, "/dev/shm").contains(&"size=65536k".to_owned()));
}

#[test]
fn cap_add_and_cap_drop_adjust_the_default_capabilities() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let without = |dropped: &str| -> Vec<&str> {
        DEFAULT_CAPABILITIES
            .into_iter()
            .filter(|cap| *cap != dropped)
            .collect()
    };
    let mut added = vec!["CAP_AUDIT_WRITE"];
    added.extend(DEFAULT_CAPABILITIES);
    for (name, flags, expected) in [
        (
            "dropped",
            &["--cap-drop", "net_bind_service"][..],
            without("CAP_NET_BIND_SERVICE"),
        ),
        ("all-dropped", &["--cap-drop", "ALL"], vec![]),
        ("other-dropped", &["--cap-drop", "CAP_SYSLOG"], without("")),
        ("added", &["--cap-add", "AUDIT_WRITE"], added),
        (
            "only-one",
            &["--cap-add", "CHOWN", "--cap-drop", "ALL"],
            vec!["CAP_CHOWN"],
        ),
        // As in Docker, an explicit add wins over a drop.
        (
            "both",
            &["--cap-add", "KILL", "--cap-drop", "KILL"],
            without(""),
        ),
    ] {
        let mut args = vec!["create", "--name", name];
        args.extend_from_slice(flags);
        args.push("limits");
        output(cli(&home, &args));
        let spec = spec(&home, name);
        for set in ["bounding", "permitted", "effective"] {
            assert_eq!(
                spec["process"]["capabilities"][set],
                json!(expected),
                "{name}: {set}"
            );
        }
    }
}

#[test]
fn every_container_user_can_listen_on_low_ports_unless_it_is_dropped() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["network", "create", "app"]));
    let setting = json!({"net.ipv4.ip_unprivileged_port_start": "0"});
    for (name, flags, expected) in [
        ("plain", &[][..], setting.clone()),
        ("member", &["--network", "app"], setting.clone()),
        ("privileged", &["--privileged"], setting),
        // The host's own network is not the container's to change.
        ("hosted", &["--network", "host"], Value::Null),
        ("dropped", &["--cap-drop", "NET_BIND_SERVICE"], Value::Null),
        ("none", &["--cap-drop", "ALL"], Value::Null),
    ] {
        let mut args = vec!["create", "--name", name];
        args.extend_from_slice(flags);
        args.push("limits");
        output(cli(&home, &args));
        assert_eq!(spec(&home, name)["linux"]["sysctl"], expected, "{name}");
    }
}

#[test]
fn rm_deletes_folders_that_the_container_locked() {
    use std::os::unix::fs::PermissionsExt;
    // Files of other container users can't be deleted from outside either.
    // A folder without write permission fails in the same way.
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let lock = |folder: &std::path::Path| {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("file"), "kept").unwrap();
        fs::set_permissions(folder, fs::Permissions::from_mode(0o000)).unwrap();
    };
    output(cli(
        &home,
        &["create", "--name", "locked", "-v", "data:/data", "limits"],
    ));
    lock(&home.join("containers/locked/rootfs/cache"));
    lock(&home.join("volumes/data/_data/cache"));
    output(cli(&home, &["rm", "locked"]));
    assert!(!home.join("containers/locked").exists());
    output(cli(&home, &["volume", "rm", "data"]));
    assert!(!home.join("volumes/data").exists());
}

#[test]
fn sizes_and_prune_handle_folders_that_the_container_locked() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["create", "--name", "locked", "limits"]));
    let rootfs = home.join("containers/locked/rootfs");
    fs::write(rootfs.join("open"), "12345").unwrap();
    // 0o000 can't be listed. 0o400 can, but its files can't be opened.
    for (name, mode) in [("closed", 0o000), ("listed", 0o400)] {
        fs::create_dir(rootfs.join(name)).unwrap();
        fs::write(rootfs.join(name).join("file"), "hidden").unwrap();
        fs::set_permissions(rootfs.join(name), fs::Permissions::from_mode(mode)).unwrap();
    }
    let size = output(cli(&home, &["ps", "-a", "--format", "{{.Size}}"]));
    output(cli(&home, &["system", "df"]));
    // A listing or an archive with missing files would be wrong. So these have
    // all files as root of a user namespace, and fail where there is none.
    let namespaces = Command::new("unshare").args(["-U", "true"]).output();
    let namespaces = namespaces.unwrap().status.success();
    let changes = cli(&home, &["diff", "locked"]);
    let image = cli(&home, &["commit", "locked", "copy:1"]);
    assert_eq!(changes.status.success(), namespaces);
    assert_eq!(image.status.success(), namespaces);
    // Root of a user namespace with other users also finds the hidden files.
    assert!(
        size.starts_with("5B ") || namespaces && size.starts_with("17B "),
        "{size}"
    );
    if namespaces {
        assert_eq!(
            output(changes),
            "A /closed\nA /closed/file\nA /listed\nA /listed/file\nA /open\n"
        );
        output(cli(&home, &["create", "--name", "copy", "copy:1"]));
        for path in ["closed", "listed"] {
            let archive = cli(&home, &["cp", &format!("copy:/{path}/file"), "-"]);
            assert!(String::from_utf8_lossy(&archive.stdout).contains("hidden"));
        }
    }
    output(cli(&home, &["container", "prune", "-f"]));
    assert!(!home.join("containers/locked").exists());
}

#[test]
fn privileged_and_capability_sets_follow_docker_rules() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(
        &home,
        &["create", "--name", "privileged", "--privileged", "limits"],
    ));
    let spec = spec(&home, "privileged");
    let bounding = spec["process"]["capabilities"]["bounding"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        bounding.contains(&json!("CAP_SYS_ADMIN")) && bounding.len() > 30,
        "{bounding:?}"
    );
    assert!(spec["linux"]["seccomp"].is_null());
    assert_eq!(spec["linux"]["maskedPaths"], json!([]));
    assert_eq!(spec["linux"]["readonlyPaths"], json!([]));
    assert_eq!(spec["process"]["noNewPrivileges"], false);

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "most",
            "--cap-add",
            "ALL",
            "--cap-drop",
            "sys_admin",
            "--security-opt",
            "seccomp=unconfined",
            "limits",
        ],
    ));
    let spec = self::spec(&home, "most");
    let bounding = spec["process"]["capabilities"]["bounding"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        bounding.len() + 1,
        self::spec(&home, "privileged")["process"]["capabilities"]["bounding"]
            .as_array()
            .unwrap()
            .len()
    );
    assert!(!bounding.contains(&json!("CAP_SYS_ADMIN")));
    assert!(spec["linux"]["seccomp"].is_null());
    assert_eq!(spec["process"]["noNewPrivileges"], true);

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "none",
            "--cap-add",
            "chown",
            "--cap-drop",
            "ALL",
            "limits",
        ],
    ));
    assert_eq!(
        self::spec(&home, "none")["process"]["capabilities"]["bounding"],
        json!(["CAP_CHOWN"])
    );
}

#[test]
fn invalid_runtime_options_fail_before_a_container_is_created() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    for (args, message) in [
        (vec!["-m", "4m"], "minimum memory limit allowed is 6MB"),
        (vec!["-m", "1q"], "invalid size"),
        (
            vec!["--memory-swap", "128m"],
            "you should always set the memory limit when using memoryswap limit",
        ),
        (
            vec!["-m", "64m", "--memory-swap", "32m"],
            "minimum memoryswap limit should be larger than memory limit",
        ),
        (
            vec!["-m", "32m", "--memory-reservation", "64m"],
            "minimum memory limit can not be less than memory reservation limit",
        ),
        (
            vec!["--cpus", "0.5", "--cpu-quota", "1000"],
            "conflicting options: nano CPUs and CPU period/quota cannot both be set",
        ),
        (vec!["--cpus", "100000"], "range of CPUs is from 0.01 to"),
        (
            vec!["--cpuset-cpus", "1-a"],
            "invalid value 1-a for cpuset cpus",
        ),
        (
            vec!["--ulimit", "nofile=2048:1024"],
            "ulimit soft limit must be less than or equal to hard limit",
        ),
        (vec!["--ulimit", "bogus=1"], "invalid ulimit type: bogus"),
        (
            vec!["--cap-add", "CAP_FLY"],
            "unknown capability: \"CAP_FLY\"",
        ),
        (
            vec!["--security-opt", "apparmor=x"],
            "unsupported --security-opt: apparmor=x",
        ),
        (vec!["--shm-size", "0"], "invalid shm size"),
    ] {
        let mut command = vec!["create", "--name", "bad"];
        command.extend(&args);
        command.push("limits");
        let result = cli(&home, &command);
        assert!(!result.status.success(), "{args:?} was accepted");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{args:?}: {stderr}");
        assert!(!home.join("containers/bad").exists(), "{args:?}");
    }
}

#[test]
fn compose_keeps_runtime_limits_and_security_settings_and_validates_them() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let file = root.path().join("compose.yaml");
    let config = |text: &str| {
        fs::write(&file, text).unwrap();
        cli(&home, &["compose", "-f", file.to_str().unwrap(), "config"])
    };
    let result = output(config(
        "services:\n  web:\n    image: example\n    mem_limit: 64m\n    cpus: 0.5\n    pids_limit: 50\n    read_only: true\n    cap_add: [CHOWN]\n    cap_drop: [ALL]\n    privileged: false\n    security_opt: [no-new-privileges:true]\n",
    ));
    for expected in [
        "mem_limit: '67108864'",
        "cpus: 0.5",
        "pids_limit: 50",
        "read_only: true",
        "CHOWN",
        "no-new-privileges:true",
    ] {
        assert!(result.contains(expected), "{expected}: {result}");
    }
    for (text, message) in [
        (
            "services:\n  web: { image: example, mem_limit: 1m }\n",
            "minimum memory limit allowed is 6MB",
        ),
        (
            "services:\n  web: { image: example, cap_add: [FLY] }\n",
            "unknown capability",
        ),
        (
            "services:\n  web: { image: example, security_opt: [label=x] }\n",
            "unsupported --security-opt",
        ),
    ] {
        let error = config(text);
        assert!(!error.status.success(), "{text}");
        let stderr = String::from_utf8_lossy(&error.stderr);
        assert!(stderr.contains(message), "{text}: {stderr}");
    }
}

struct Users {
    root: tempfile::TempDir,
    home: std::path::PathBuf,
    ids: std::path::PathBuf,
}

impl Users {
    /// A store with `users` and `as-app` images that ship passwd and group files,
    /// and a subordinate ID range for the invoking user.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("store");
        let context = root.path().join("users-context");
        fs::create_dir(&context).unwrap();
        fs::write(
            context.join("passwd"),
            "root:x:0:0:root:/root:/bin/sh\napp:x:1000:1000:App:/home/app:/bin/sh\n",
        )
        .unwrap();
        fs::write(
            context.join("group"),
            "root:x:0:\napp:x:1000:\naudio:x:29:app\nvideo:x:44:\n",
        )
        .unwrap();
        fs::write(context.join("program"), "fixture").unwrap();
        fs::write(
            context.join("Dockerfile"),
            "FROM scratch\nCOPY passwd /etc/passwd\nCOPY group /etc/group\nCOPY program /program\nCMD [\"/program\"]\n",
        )
        .unwrap();
        output(cli(
            &home,
            &["build", "-t", "users", context.to_str().unwrap()],
        ));
        fs::write(context.join("Dockerfile"), "FROM users\nUSER app\n").unwrap();
        output(cli(
            &home,
            &["build", "-t", "as-app", context.to_str().unwrap()],
        ));
        let ids = root.path().join("ids");
        fs::create_dir(&ids).unwrap();
        let uid = unsafe { libc::geteuid() };
        fs::write(ids.join("subuid"), format!("{uid}:100000:65536\n")).unwrap();
        fs::write(ids.join("subgid"), format!("{uid}:200000:65536\n")).unwrap();
        let bin = ids.join("bin");
        fs::create_dir(&bin).unwrap();
        for tool in ["newuidmap", "newgidmap"] {
            fs::write(bin.join(tool), "#!/bin/sh\nexit 0\n").unwrap();
            std::os::unix::fs::PermissionsExt::set_mode(
                &mut fs::metadata(bin.join(tool)).unwrap().permissions(),
                0o755,
            );
            fs::set_permissions(
                bin.join(tool),
                std::os::unix::fs::PermissionsExt::from_mode(0o755),
            )
            .unwrap();
        }
        Self { root, home, ids }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bocker"))
            .env("BOCKER_HOME", &self.home)
            .env("BOCKER_SUBUID_PATH", self.ids.join("subuid"))
            .env("BOCKER_SUBGID_PATH", self.ids.join("subgid"))
            .env("PATH", self.ids.join("bin"))
            .args(args)
            .output()
            .unwrap()
    }

    fn spec(&self, name: &str) -> Value {
        spec(&self.home, name)
    }
}

fn env_value(spec: &Value, key: &str) -> Option<String> {
    spec["process"]["env"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|entry| {
            entry
                .as_str()
                .unwrap()
                .strip_prefix(&format!("{key}="))
                .map(str::to_owned)
        })
}

#[test]
fn user_names_resolve_ids_supplementary_groups_home_and_subordinate_mappings() {
    let users = Users::new();
    output(users.run(&[
        "create",
        "--name",
        "app",
        "-u",
        "app",
        "--group-add",
        "video",
        "--group-add",
        "50",
        "users",
    ]));
    let spec = users.spec("app");
    assert_eq!(
        spec["process"]["user"],
        // With its own group, as in Docker. An empty list keeps the caller's.
        json!({"uid": 1000, "gid": 1000, "additionalGids": [29, 44, 50, 1000]})
    );
    assert_eq!(env_value(&spec, "HOME").as_deref(), Some("/home/app"));
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    assert_eq!(
        spec["linux"]["uidMappings"],
        json!([{"containerID": 0, "hostID": uid, "size": 1}, {"containerID": 1, "hostID": 100000, "size": 65536}])
    );
    assert_eq!(
        spec["linux"]["gidMappings"],
        json!([{"containerID": 0, "hostID": gid, "size": 1}, {"containerID": 1, "hostID": 200000, "size": 65536}])
    );
    let record: Value =
        serde_json::from_str::<serde_json::Value>(&output(users.run(&["inspect", "app"]))).unwrap()
            [0]
        .clone();
    assert_eq!(record["Config"]["User"], "app");
}

#[test]
fn default_root_skips_image_memberships_but_honors_explicit_groups() {
    let users = Users::new();
    let context = users.root.path().join("users-context");
    // Alpine lists root as a member of several groups even without a USER.
    fs::write(
        context.join("group"),
        "root:x:0:root\nwheel:x:10:root\nvideo:x:44:\n",
    )
    .unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM users\nCOPY group /etc/group\n",
    )
    .unwrap();
    output(users.run(&["build", "-t", "alpine-like", context.to_str().unwrap()]));

    output(users.run(&["create", "--name", "default", "alpine-like"]));
    let spec = users.spec("default");
    assert_eq!(spec["process"]["user"], json!({"uid": 0, "gid": 0}));
    assert_eq!(env_value(&spec, "HOME").as_deref(), Some("/root"));

    output(users.run(&[
        "create",
        "--name",
        "extra",
        "--group-add",
        "video",
        "alpine-like",
    ]));
    assert_eq!(
        users.spec("extra")["process"]["user"],
        json!({"uid": 0, "gid": 0, "additionalGids": [44]})
    );
    output(users.run(&["create", "--name", "named", "--user", "root", "alpine-like"]));
    assert_eq!(
        users.spec("named")["process"]["user"],
        json!({"uid": 0, "gid": 0, "additionalGids": [10]})
    );
}

#[test]
fn image_users_apply_and_explicit_users_override_them() {
    let users = Users::new();
    output(users.run(&["create", "--name", "image-user", "as-app"]));
    assert_eq!(
        users.spec("image-user")["process"]["user"],
        json!({"uid": 1000, "gid": 1000, "additionalGids": [29, 1000]})
    );

    output(users.run(&["create", "--name", "root", "-u", "0", "as-app"]));
    let spec = users.spec("root");
    assert_eq!(spec["process"]["user"], json!({"uid": 0, "gid": 0}));
    // Root can switch to another user, as many images do at startup.
    for key in ["uidMappings", "gidMappings"] {
        assert_eq!(
            spec["linux"][key],
            users.spec("image-user")["linux"][key],
            "{key}"
        );
        assert_eq!(spec["linux"][key][1]["size"], 65536, "{key}");
    }
    assert_eq!(env_value(&spec, "HOME").as_deref(), Some("/root"));

    output(users.run(&["create", "--name", "numeric", "-u", "1234:44", "users"]));
    let spec = users.spec("numeric");
    assert_eq!(
        spec["process"]["user"],
        json!({"uid": 1234, "gid": 44, "additionalGids": [44]})
    );
    assert_eq!(env_value(&spec, "HOME").as_deref(), Some("/"));

    output(users.run(&[
        "create",
        "--name",
        "grouped",
        "-u",
        "app:video",
        "-e",
        "HOME=/data",
        "users",
    ]));
    let spec = users.spec("grouped");
    assert_eq!(
        spec["process"]["user"],
        json!({"uid": 1000, "gid": 44, "additionalGids": [44]})
    );
    assert_eq!(env_value(&spec, "HOME").as_deref(), Some("/data"));
}

#[test]
fn root_containers_start_without_subordinate_ids() {
    // Root needs only the caller's own ID, so a host without the ranges or
    // the tools still runs these containers.
    for missing in ["subuid", "subgid", "bin/newuidmap"] {
        let users = Users::new();
        fs::remove_file(users.ids.join(missing)).unwrap();
        output(users.run(&["create", "--name", "root", "users"]));
        let spec = users.spec("root");
        for key in ["uidMappings", "gidMappings"] {
            assert_eq!(
                spec["linux"][key].as_array().unwrap().len(),
                1,
                "{missing}: {key}"
            );
        }
    }
}

#[test]
fn unknown_users_and_missing_subordinate_ids_fail_before_creation() {
    let users = Users::new();
    let cases: [(&[&str], &str); 4] = [
        (
            &["-u", "nobody"],
            "unable to find user nobody: no matching entries in passwd file",
        ),
        (
            &["-u", "app:nogroup"],
            "unable to find group nogroup: no matching entries in group file",
        ),
        (
            &["--group-add", "nogroup"],
            "unable to find group nogroup: no matching entries in group file",
        ),
        (&["-u", "app:"], "invalid user"),
    ];
    for (args, message) in cases {
        let mut command = vec!["create", "--name", "bad"];
        command.extend(args);
        command.push("users");
        let result = users.run(&command);
        assert!(!result.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }
    fs::write(users.ids.join("subuid"), "someone-else:100000:65536\n").unwrap();
    let stderr = String::from_utf8_lossy(
        &users
            .run(&["create", "--name", "bad", "-u", "app", "users"])
            .stderr,
    )
    .into_owned();
    assert!(
        stderr.contains("user 1000 needs a subordinate UID range"),
        "{stderr}"
    );
    let uid = unsafe { libc::geteuid() };
    fs::write(users.ids.join("subuid"), format!("{uid}:100000:500\n")).unwrap();
    let stderr = String::from_utf8_lossy(
        &users
            .run(&["create", "--name", "bad", "-u", "app", "users"])
            .stderr,
    )
    .into_owned();
    assert!(
        stderr.contains("user 1000 needs a subordinate UID range"),
        "{stderr}"
    );
    fs::write(users.ids.join("subuid"), format!("{uid}:100000:65536\n")).unwrap();
    fs::remove_file(users.ids.join("bin/newgidmap")).unwrap();
    let stderr = String::from_utf8_lossy(
        &users
            .run(&["create", "--name", "bad", "-u", "app", "users"])
            .stderr,
    )
    .into_owned();
    assert!(stderr.contains("newuidmap and newgidmap"), "{stderr}");
    assert!(!users.home.join("containers/bad").exists());
    drop(users.root);
}

#[test]
fn compose_keeps_users_and_added_groups() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let file = root.path().join("compose.yaml");
    fs::write(
        &file,
        "services:\n  web:\n    image: example\n    user: app:video\n    group_add: [audio, 50]\n",
    )
    .unwrap();
    let result = output(cli(
        &home,
        &["compose", "-f", file.to_str().unwrap(), "config"],
    ));
    assert!(
        result.contains("user: app:video") && result.contains("audio"),
        "{result}"
    );
    fs::write(
        &file,
        "services:\n  web: { image: example, user: 'app:' }\n",
    )
    .unwrap();
    let error = cli(&home, &["compose", "-f", file.to_str().unwrap(), "config"]);
    assert!(String::from_utf8_lossy(&error.stderr).contains("invalid user"));
}

fn failure(result: Output) -> String {
    assert!(!result.status.success(), "unexpected success");
    String::from_utf8_lossy(&result.stderr).into_owned()
}

fn find_mount<'a>(spec: &'a Value, destination: &str) -> &'a Value {
    spec["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["destination"] == destination)
        .unwrap_or_else(|| panic!("no mount at {destination}: {}", spec["mounts"]))
}

fn volume_names(home: &std::path::Path, args: &[&str]) -> Vec<String> {
    let mut command = vec!["volume", "ls", "-q"];
    command.extend(args);
    output(cli(home, &command))
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn volume_create_list_inspect_and_remove() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    assert_eq!(output(cli(&home, &["volume", "create", "data"])), "data\n");
    // Creating an existing volume again is not an error.
    assert_eq!(output(cli(&home, &["volume", "create", "data"])), "data\n");
    assert_eq!(
        output(cli(
            &home,
            &[
                "volume", "create", "--label", "env=dev", "-d", "local", "labeled"
            ]
        )),
        "labeled\n"
    );
    let generated = output(cli(&home, &["volume", "create"]));
    let generated = generated.trim();
    assert_eq!(generated.len(), 64, "{generated}");
    assert!(generated.bytes().all(|b| b.is_ascii_hexdigit()));

    let inspected: Value = serde_json::from_str(&output(cli(
        &home,
        &["volume", "inspect", "labeled", "data"],
    )))
    .unwrap();
    let first = &inspected[0];
    assert_eq!(first["Name"], "labeled");
    assert_eq!(first["Driver"], "local");
    assert_eq!(first["Scope"], "local");
    assert_eq!(first["Labels"], json!({"env": "dev"}));
    assert!(first["CreatedAt"].as_str().unwrap().contains('T'));
    let mountpoint = first["Mountpoint"].as_str().unwrap();
    assert!(
        mountpoint.ends_with("volumes/labeled/_data"),
        "{mountpoint}"
    );
    assert!(std::path::Path::new(mountpoint).is_dir());
    assert_eq!(inspected[1]["Name"], "data");
    assert!(failure(cli(&home, &["volume", "inspect", "missing"])).contains("no such volume"));

    let table = output(cli(&home, &["volume", "ls"]));
    let header = table.lines().next().unwrap();
    assert!(
        header.starts_with("DRIVER") && header.contains("VOLUME NAME"),
        "{table}"
    );
    assert!(
        table
            .lines()
            .any(|l| l.starts_with("local") && l.ends_with("data"))
    );
    let mut all = volume_names(&home, &[]);
    all.sort();
    let mut expected = vec!["data".to_owned(), "labeled".into(), generated.into()];
    expected.sort();
    assert_eq!(all, expected);
    assert_eq!(
        volume_names(&home, &["--filter", "label=env=dev"]),
        ["labeled"]
    );
    assert_eq!(volume_names(&home, &["--filter", "label=env"]), ["labeled"]);
    assert_eq!(volume_names(&home, &["--filter", "name=abel"]), ["labeled"]);
    assert_eq!(
        volume_names(
            &home,
            &["--filter", "driver=local", "--filter", "name=data"]
        ),
        ["data"]
    );
    assert_eq!(
        volume_names(&home, &["--filter", "dangling=false"]),
        Vec::<String>::new()
    );
    assert_eq!(volume_names(&home, &["--filter", "dangling=true"]).len(), 3);
    assert!(
        failure(cli(&home, &["volume", "ls", "--filter", "colour=red"])).contains("invalid filter")
    );
    assert_eq!(
        output(cli(
            &home,
            &[
                "volume",
                "ls",
                "--filter",
                "name=labeled",
                "--format",
                "{{.Name}} {{.Driver}} {{.Labels}}"
            ]
        )),
        "labeled local env=dev\n"
    );
    let json_line = output(cli(
        &home,
        &[
            "volume",
            "ls",
            "--filter",
            "name=labeled",
            "--format",
            "json",
        ],
    ));
    let row: Value = serde_json::from_str(json_line.trim()).unwrap();
    assert_eq!(row["Name"], "labeled");
    assert_eq!(row["Driver"], "local");

    assert!(failure(cli(&home, &["volume", "create", "x/y"])).contains("invalid volume name"));
    assert!(failure(cli(&home, &["volume", "create", "a"])).contains("invalid volume name"));
    assert!(
        failure(cli(
            &home,
            &["volume", "create", "-o", "type=tmpfs", "opts"]
        ))
        .contains("only host-folder volumes are supported")
    );
    assert!(
        failure(cli(&home, &["volume", "create", "-d", "nfs", "remote"]))
            .contains("unsupported volume driver")
    );
    // A Compose directory without volume metadata is neither listed nor reused.
    fs::create_dir_all(home.join("volumes/legacy/data")).unwrap();
    assert!(!volume_names(&home, &[]).contains(&"legacy".to_owned()));
    assert!(failure(cli(&home, &["volume", "create", "legacy"])).contains("not a volume"));

    assert_eq!(
        output(cli(&home, &["volume", "rm", "data", "labeled"])),
        "data\nlabeled\n"
    );
    assert!(!home.join("volumes/data").exists());
    assert!(failure(cli(&home, &["volume", "rm", "data"])).contains("no such volume"));
    output(cli(&home, &["volume", "rm", "-f", "data"]));
}

#[test]
fn volumes_mount_named_anonymous_and_image_declared_paths() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("volume-context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY seed /seed/file\nCOPY program /program\nVOLUME /state\nCMD [\"/program\"]\n",
    )
    .unwrap();
    fs::write(context.join("seed"), "seeded").unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    output(cli(
        &home,
        &["build", "-t", "vols", context.to_str().unwrap()],
    ));

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "check",
            "-v",
            "data:/data",
            "-v",
            "seeded:/seed:ro",
            "-v",
            "/cache",
            "vols",
        ],
    ));
    let spec = spec(&home, "check");
    let data = find_mount(&spec, "/data");
    assert_eq!(data["type"], "bind");
    assert_eq!(
        data["source"],
        home.join("volumes/data/_data").to_str().unwrap()
    );
    assert!(mount_options(&spec, "/data").contains(&"rw".to_owned()));
    assert!(mount_options(&spec, "/seed").contains(&"ro".to_owned()));
    // An empty volume is filled from the image path it covers.
    assert_eq!(
        fs::read_to_string(home.join("volumes/seeded/_data/file")).unwrap(),
        "seeded"
    );
    let anonymous: Vec<String> = ["/cache", "/state"]
        .iter()
        .map(|target| {
            let source = find_mount(&spec, target)["source"]
                .as_str()
                .unwrap()
                .to_owned();
            let name = std::path::Path::new(&source)
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert_eq!(name.len(), 64, "{source}");
            name
        })
        .collect();
    let labels: Value =
        serde_json::from_str(&output(cli(&home, &["volume", "inspect", &anonymous[0]]))).unwrap();
    assert!(
        labels[0]["Labels"]
            .get("com.docker.volume.anonymous")
            .is_some()
    );

    let inspected: Value =
        serde_json::from_str::<serde_json::Value>(&output(cli(&home, &["inspect", "check"])))
            .unwrap()[0]
            .clone();
    let mounts = inspected["Mounts"].as_array().unwrap();
    assert!(mounts.iter().any(|m| m["Type"] == "volume"
        && m["Name"] == "seeded"
        && m["Destination"] == "/seed"
        && m["RW"] == false));

    // Volumes used by a container cannot be removed and are not dangling.
    let busy = failure(cli(&home, &["volume", "rm", "data"]));
    assert!(busy.contains("volume is in use"), "{busy}");
    assert!(!volume_names(&home, &["--filter", "dangling=true"]).contains(&"data".to_owned()));

    // nocopy leaves a new volume empty.
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "plain",
            "-v",
            "empty:/seed:nocopy",
            "vols",
        ],
    ));
    assert_eq!(
        fs::read_dir(home.join("volumes/empty/_data"))
            .unwrap()
            .count(),
        0
    );
    let duplicate = failure(cli(
        &home,
        &["create", "-v", "a1:/same", "-v", "b1:/same", "vols"],
    ));
    assert!(duplicate.contains("duplicate mount point"), "{duplicate}");
    assert!(
        failure(cli(&home, &["create", "-v", "data:/data:bogus", "vols"])).contains("invalid mode")
    );

    // rm -v removes the container's anonymous volumes and keeps named ones.
    output(cli(&home, &["rm", "-v", "check"]));
    let names = volume_names(&home, &[]);
    assert!(names.contains(&"data".to_owned()));
    assert!(
        anonymous.iter().all(|name| !names.contains(name)),
        "{names:?}"
    );

    // Prune removes only unused anonymous volumes unless -a is given.
    output(cli(
        &home,
        &["create", "--name", "anon", "-v", "/tmpdata", "vols"],
    ));
    output(cli(&home, &["rm", "anon"]));
    let before = volume_names(&home, &[]).len();
    let pruned = output(cli(&home, &["volume", "prune", "-f"]));
    assert!(
        pruned.contains("Deleted Volumes:") && pruned.contains("Total reclaimed space:"),
        "{pruned}"
    );
    // Two anonymous volumes from "anon" (/tmpdata and image /state); "plain" still holds its own.
    assert_eq!(volume_names(&home, &[]).len(), before - 2);
    assert!(volume_names(&home, &[]).contains(&"data".to_owned()));
    output(cli(&home, &["volume", "prune", "-f", "-a"]));
    let left = volume_names(&home, &[]);
    assert!(!left.contains(&"data".to_owned()), "{left:?}");
    assert!(left.contains(&"empty".to_owned()), "{left:?}");
}

#[test]
fn mount_and_tmpfs_flags_and_file_binds() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let config = root.path().join("app.conf");
    fs::write(&config, "setting").unwrap();
    let directory = root.path().join("shared");
    fs::create_dir(&directory).unwrap();
    let bind = format!(
        "type=bind,src={},dst=/etc/app.conf,readonly",
        config.display()
    );
    let dir_bind = format!(
        "type=bind,source={},target=/shared,ro=false",
        directory.display()
    );
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "check",
            "--mount",
            &bind,
            "--mount",
            &dir_bind,
            "--mount",
            "type=volume,source=vol2,target=/v2,volume-nocopy",
            "--mount",
            "type=tmpfs,destination=/scratch,tmpfs-size=1m,tmpfs-mode=1770",
            "--tmpfs",
            "/run:size=2m",
            "--tmpfs",
            "/exec:exec",
            "-v",
            &format!("{}:/single.conf:ro", config.display()),
            "limits",
        ],
    ));
    let spec = spec(&home, "check");
    let file = find_mount(&spec, "/etc/app.conf");
    assert_eq!(file["type"], "bind");
    assert_eq!(
        file["source"],
        config.canonicalize().unwrap().to_str().unwrap()
    );
    assert!(mount_options(&spec, "/etc/app.conf").contains(&"ro".to_owned()));
    let target = home.join("containers/check/rootfs/etc/app.conf");
    assert!(target.is_file(), "the runtime needs a file to bind over");
    assert!(home.join("containers/check/rootfs/single.conf").is_file());
    assert!(mount_options(&spec, "/shared").contains(&"rw".to_owned()));
    assert_eq!(
        find_mount(&spec, "/v2")["source"],
        home.join("volumes/vol2/_data").to_str().unwrap()
    );
    let scratch = find_mount(&spec, "/scratch");
    assert_eq!(scratch["type"], "tmpfs");
    let options = mount_options(&spec, "/scratch");
    for expected in ["size=1048576", "mode=1770", "noexec", "nosuid", "nodev"] {
        assert!(
            options.contains(&expected.to_owned()),
            "{expected}: {options:?}"
        );
    }
    let run = mount_options(&spec, "/run");
    assert!(
        run.contains(&"size=2m".to_owned()) && run.contains(&"noexec".to_owned()),
        "{run:?}"
    );
    let exec = mount_options(&spec, "/exec");
    assert!(
        exec.contains(&"exec".to_owned()) && !exec.contains(&"noexec".to_owned()),
        "{exec:?}"
    );

    for (mount, message) in [
        (
            "type=bind,src=/definitely/missing,dst=/x",
            "bind source path does not exist",
        ),
        ("type=volume,dst=/x,bogus=1", "unexpected key 'bogus'"),
        ("type=volume,src=named", "target is required"),
        ("type=nfs,dst=/x", "invalid mount type"),
        (
            "type=tmpfs,src=x,dst=/x",
            "source is not supported for tmpfs",
        ),
        ("type=tmpfs,dst=/proc/x", "outside /proc, /dev and /sys"),
        ("type=volume,dst=relative", "must be absolute"),
    ] {
        let error = failure(cli(&home, &["create", "--mount", mount, "limits"]));
        assert!(error.contains(message), "{mount}: {error}");
    }
    let error = failure(cli(&home, &["create", "--tmpfs", "relative", "limits"]));
    assert!(error.contains("must be absolute"), "{error}");
    assert!(!home.join("volumes/named").exists());
}

fn publish_rules(home: &std::path::Path, name: &str) -> Vec<Value> {
    serde_json::from_slice(
        &fs::read(home.join("containers").join(name).join("publish.json")).unwrap(),
    )
    .unwrap()
}

fn rule(rules: &[Value], target: u64, protocol: &str) -> Value {
    rules
        .iter()
        .find(|r| r["target"] == target && r["protocol"] == protocol)
        .unwrap_or_else(|| panic!("no {target}/{protocol} rule: {rules:?}"))
        .clone()
}

#[test]
fn publish_accepts_udp_ranges_expose_and_publish_all() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("expose-context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY program /program\nEXPOSE 80 53/udp 9000-9001\nCMD [\"/program\"]\n",
    )
    .unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    output(cli(
        &home,
        &["build", "-t", "exposed", context.to_str().unwrap()],
    ));
    let image: Value =
        serde_json::from_str(&output(cli(&home, &["image", "inspect", "exposed"]))).unwrap();
    let exposed = &image[0]["Config"]["ExposedPorts"];
    for key in ["80/tcp", "53/udp", "9000/tcp", "9001/tcp"] {
        assert!(exposed.get(key).is_some(), "{key}: {exposed}");
    }

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "check",
            "-p",
            "127.0.0.1:5353:53/udp",
            "-p",
            "8000-8001:80-81",
            "-p",
            "7000-7010:22",
            "-p",
            "6060-6061",
            "-P",
            "--expose",
            "6000/udp",
            "--expose",
            "4000-4001",
            "exposed",
        ],
    ));
    let rules = publish_rules(&home, "check");
    let udp = rule(&rules, 53, "udp");
    assert_eq!(udp["host"], "127.0.0.1");
    assert_eq!(udp["published"], 5353);
    assert_eq!(rule(&rules, 80, "tcp")["published"], 8000);
    assert_eq!(rule(&rules, 81, "tcp")["published"], 8001);
    let ranged = rule(&rules, 22, "tcp");
    assert_eq!(ranged["published"], 7000);
    assert_eq!(ranged["published_end"], 7010);
    assert_eq!(rule(&rules, 6060, "tcp")["published"], 0);
    assert_eq!(rule(&rules, 6061, "tcp")["published"], 0);
    // -P adds every exposed port that no -p already publishes, on a free host port.
    for (target, protocol) in [
        (9000, "tcp"),
        (9001, "tcp"),
        (6000, "udp"),
        (4000, "tcp"),
        (4001, "tcp"),
    ] {
        let added = rule(&rules, target, protocol);
        assert_eq!(added["published"], 0, "{added}");
        assert_eq!(added["host"], "127.0.0.1");
    }
    assert_eq!(rules.iter().filter(|r| r["target"] == 80).count(), 1);
    assert_eq!(rules.iter().filter(|r| r["target"] == 53).count(), 1);
    assert_eq!(rules.len(), 11, "{rules:?}");

    // --expose without -P records ports but publishes nothing.
    output(cli(
        &home,
        &["create", "--name", "quiet", "--expose", "7777", "exposed"],
    ));
    assert!(!home.join("containers/quiet/publish.json").exists());
    // Host networking has nothing to publish, so -P is ignored there as in Docker.
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "host",
            "--network",
            "host",
            "-P",
            "exposed",
        ],
    ));
    assert!(!home.join("containers/host/publish.json").exists());
}

#[test]
fn invalid_publish_ranges_and_protocols_fail_before_creation() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    for (spec, message) in [
        ("8000-8002:80-81", "invalid port range"),
        ("90-80", "invalid port range"),
        ("8000:90-80", "invalid port range"),
        ("80/sctp", "unsupported protocol"),
        ("80/icmp", "unsupported protocol"),
        ("0-5:80", "invalid port range"),
    ] {
        let error = failure(cli(
            &home,
            &["create", "--name", "bad", "-p", spec, "limits"],
        ));
        assert!(error.contains(message), "{spec}: {error}");
    }
    let error = failure(cli(
        &home,
        &["create", "--name", "bad", "--expose", "x/tcp", "limits"],
    ));
    assert!(error.contains("invalid exposed port"), "{error}");
    assert!(!home.join("containers/bad").exists());

    let file = root.path().join("compose.yaml");
    fs::write(
        &file,
        "services:\n  dns: { image: limits, ports: ['5353:53/udp', '8000-8001:80-81'] }\n",
    )
    .unwrap();
    let config = output(cli(
        &home,
        &["compose", "-f", file.to_str().unwrap(), "config"],
    ));
    assert!(
        config.contains("published: '5353'") && config.contains("protocol: udp"),
        "{config}"
    );
    fs::write(
        &file,
        "services:\n  dns: { image: limits, ports: ['8000-8002:80-81'] }\n",
    )
    .unwrap();
    let error = failure(cli(
        &home,
        &["compose", "-f", file.to_str().unwrap(), "config"],
    ));
    assert!(error.contains("invalid port range"), "{error}");
}

fn cli_with_env(home: &std::path::Path, env: (&str, &str), args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .env(env.0, env.1)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn publish_address_setting_changes_the_default_listen_address() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("address-context");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY program /program\nEXPOSE 90\nCMD [\"/program\"]\n",
    )
    .unwrap();
    fs::write(context.join("program"), "fixture").unwrap();
    output(cli(
        &home,
        &["build", "-t", "addressed", context.to_str().unwrap()],
    ));
    let all = ("BOCKER_PUBLISH_ADDRESS", "0.0.0.0");
    output(cli_with_env(
        &home,
        all,
        &[
            "create",
            "--name",
            "open",
            "-p",
            "8080:80",
            "-p",
            "127.0.0.1:81:81",
            "-P",
            "addressed",
        ],
    ));
    let rules = publish_rules(&home, "open");
    assert_eq!(rule(&rules, 80, "tcp")["host"], "0.0.0.0");
    assert_eq!(
        rule(&rules, 90, "tcp")["host"],
        "0.0.0.0",
        "-P follows the setting"
    );
    assert_eq!(
        rule(&rules, 81, "tcp")["host"],
        "127.0.0.1",
        "an explicit IP wins"
    );
    output(cli_with_env(
        &home,
        ("BOCKER_PUBLISH_ADDRESS", "::"),
        &["create", "--name", "six", "-p", "8080:80", "addressed"],
    ));
    assert_eq!(rule(&publish_rules(&home, "six"), 80, "tcp")["host"], "::");
    // Without the setting, loopback stays the default.
    output(cli(
        &home,
        &["create", "--name", "closed", "-P", "addressed"],
    ));
    assert_eq!(
        rule(&publish_rules(&home, "closed"), 90, "tcp")["host"],
        "127.0.0.1"
    );

    let error = failure(cli_with_env(
        &home,
        ("BOCKER_PUBLISH_ADDRESS", "everywhere"),
        &["create", "--name", "bad", "-p", "8080:80", "addressed"],
    ));
    assert!(error.contains("invalid BOCKER_PUBLISH_ADDRESS"), "{error}");
    let error = failure(cli_with_env(
        &home,
        ("BOCKER_PUBLISH_ADDRESS", "everywhere"),
        &["create", "--name", "bad", "-P", "addressed"],
    ));
    assert!(error.contains("invalid BOCKER_PUBLISH_ADDRESS"), "{error}");
    assert!(!home.join("containers/bad").exists());
}

fn network(home: &std::path::Path, name: &str) -> Value {
    let inspected: Value =
        serde_json::from_str(&output(cli(home, &["network", "inspect", name]))).unwrap();
    inspected[0].clone()
}

fn lines(text: String) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

#[test]
fn network_create_list_inspect_remove_and_prune() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let names = |args: &[&str]| {
        let mut all = vec!["network", "ls", "--format", "{{.Name}}"];
        all.extend(args);
        lines(output(cli(&home, &all)))
    };
    assert_eq!(names(&[]), ["host", "none"]);

    let id = output(cli(&home, &["network", "create", "front"]));
    let id = id.trim();
    assert_eq!(id.len(), 64, "{id}");
    let duplicate = failure(cli(&home, &["network", "create", "front"]));
    assert!(
        duplicate.contains("network with name front already exists"),
        "{duplicate}"
    );
    assert!(failure(cli(&home, &["network", "create", "host"])).contains("already exists"));
    output(cli(
        &home,
        &[
            "network",
            "create",
            "--subnet",
            "10.10.0.0/24",
            "--gateway",
            "10.10.0.254",
            "--label",
            "env=dev",
            "--internal",
            "--attachable",
            "back",
        ],
    ));
    output(cli(&home, &["network", "create", "-d", "bridge", "third"]));

    let front = network(&home, "front");
    assert_eq!(front["Name"], "front");
    assert_eq!(front["Id"], id);
    assert_eq!(front["Driver"], "bridge");
    assert_eq!(front["Scope"], "local");
    assert_eq!(front["Internal"], false);
    assert_eq!(front["EnableIPv6"], false);
    assert_eq!(front["IPAM"]["Config"][0]["Subnet"], "172.18.0.0/16");
    assert_eq!(front["IPAM"]["Config"][0]["Gateway"], "172.18.0.1");
    assert_eq!(front["Containers"], json!({}));
    assert!(front["Created"].as_str().unwrap().contains('T'));
    // Inspect accepts an ID prefix.
    assert_eq!(network(&home, &id[..12])["Name"], "front");
    let back = network(&home, "back");
    assert_eq!(back["IPAM"]["Config"][0]["Subnet"], "10.10.0.0/24");
    assert_eq!(back["IPAM"]["Config"][0]["Gateway"], "10.10.0.254");
    assert_eq!(back["Internal"], true);
    assert_eq!(back["Attachable"], true);
    assert_eq!(back["Labels"], json!({"env": "dev"}));
    assert_eq!(
        network(&home, "third")["IPAM"]["Config"][0]["Subnet"],
        "172.19.0.0/16"
    );
    let host = network(&home, "host");
    assert_eq!(host["Driver"], "host");
    assert_eq!(network(&home, "none")["Driver"], "null");

    for (args, message) in [
        (vec!["-d", "overlay", "x1"], "unsupported network driver"),
        (
            vec!["-o", "mtu=1400", "x2"],
            "network driver options are not supported",
        ),
        (vec!["--subnet", "10.20.0.0/33", "x3"], "invalid subnet"),
        (
            vec!["--subnet", "fd00::/64", "x4"],
            "IPv6 networks are not supported",
        ),
        (
            vec!["--subnet", "10.30.0.0/24", "--gateway", "10.40.0.1", "x5"],
            "no matching subnet for gateway 10.40.0.1",
        ),
        (
            vec!["--gateway", "10.40.0.1", "x6"],
            "every ip-range or gateway must have a corresponding subnet",
        ),
        (vec!["--subnet", "10.10.0.128/25", "x7"], "overlaps"),
        (vec!["bad/name"], "invalid network name"),
    ] {
        let mut all = vec!["network", "create"];
        all.extend(&args);
        let error = failure(cli(&home, &all));
        assert!(error.contains(message), "{args:?}: {error}");
    }

    let table = output(cli(&home, &["network", "ls"]));
    let header = table.lines().next().unwrap();
    for column in ["NETWORK ID", "NAME", "DRIVER", "SCOPE"] {
        assert!(header.contains(column), "{table}");
    }
    assert!(table.contains(&id[..12]) && !table.contains(id), "{table}");
    assert!(output(cli(&home, &["network", "ls", "--no-trunc"])).contains(id));
    let quiet = lines(output(cli(
        &home,
        &["network", "ls", "-q", "--filter", "name=front"],
    )));
    assert_eq!(quiet, [&id[..12]]);
    assert_eq!(names(&["--filter", "label=env=dev"]), ["back"]);
    assert_eq!(
        names(&["--filter", "driver=bridge"]),
        ["back", "front", "third"]
    );
    assert_eq!(names(&["--filter", "type=builtin"]), ["host", "none"]);
    assert_eq!(
        names(&["--filter", "type=custom", "--filter", "name=r"]),
        ["front", "third"]
    );
    assert_eq!(names(&["--filter", &format!("id={}", &id[..6])]), ["front"]);
    assert!(
        failure(cli(&home, &["network", "ls", "--filter", "colour=red"]))
            .contains("invalid filter")
    );
    let row: Value = serde_json::from_str(
        output(cli(
            &home,
            &["network", "ls", "--filter", "name=back", "--format", "json"],
        ))
        .trim(),
    )
    .unwrap();
    assert_eq!(row["Name"], "back");
    assert_eq!(row["Internal"], "true");

    let builtin = failure(cli(&home, &["network", "rm", "host"]));
    assert!(builtin.contains("pre-defined network"), "{builtin}");
    assert_eq!(output(cli(&home, &["network", "rm", "third"])), "third\n");
    assert!(failure(cli(&home, &["network", "rm", "third"])).contains("network third not found"));
    output(cli(&home, &["network", "rm", "-f", "third"]));

    let pruned = output(cli(
        &home,
        &["network", "prune", "-f", "--filter", "label=env=dev"],
    ));
    assert!(
        pruned.contains("Deleted Networks:") && pruned.contains("back"),
        "{pruned}"
    );
    assert_eq!(names(&[]), ["front", "host", "none"]);
    output(cli(&home, &["network", "prune", "-f"]));
    assert_eq!(names(&[]), ["host", "none"]);
}

fn endpoint(home: &std::path::Path, container: &str, network: &str) -> Value {
    let inspected: Value =
        serde_json::from_str::<serde_json::Value>(&output(cli(home, &["inspect", container])))
            .unwrap()[0]
            .clone();
    inspected["NetworkSettings"]["Networks"][network].clone()
}

#[test]
fn containers_join_networks_with_aliases_and_addresses() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["network", "create", "app"]));
    output(cli(
        &home,
        &["network", "create", "--subnet", "10.30.0.0/24", "fixed"],
    ));

    output(cli(
        &home,
        &[
            "create",
            "--name",
            "web",
            "--network",
            "app",
            "--network-alias",
            "www",
            "limits",
        ],
    ));
    let web = endpoint(&home, "web", "app");
    assert_eq!(web["IPAddress"], "172.18.0.2");
    assert_eq!(web["IPPrefixLen"], 16);
    assert_eq!(web["Gateway"], "172.18.0.1");
    assert_eq!(web["Aliases"], json!(["www"]));
    assert_eq!(web["NetworkID"], network(&home, "app")["Id"]);
    let inspected: Value =
        serde_json::from_str::<serde_json::Value>(&output(cli(&home, &["inspect", "web"])))
            .unwrap()[0]
            .clone();
    assert_eq!(inspected["HostConfig"]["NetworkMode"], "app");
    // Until shared network namespaces exist, a member still gets its own namespace.
    assert!(
        spec(&home, "web")["linux"]["namespaces"]
            .as_array()
            .unwrap()
            .contains(&json!({"type": "network"}))
    );
    output(cli(
        &home,
        &["create", "--name", "api", "--net", "app", "limits"],
    ));
    assert_eq!(endpoint(&home, "api", "app")["IPAddress"], "172.18.0.3");
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "db",
            "--network",
            "fixed",
            "--ip",
            "10.30.0.10",
            "limits",
        ],
    ));
    assert_eq!(endpoint(&home, "db", "fixed")["IPAddress"], "10.30.0.10");

    let members = &network(&home, "app")["Containers"];
    let web_id = inspected["Id"].as_str().unwrap();
    assert_eq!(members[web_id]["Name"], "web");
    assert_eq!(members[web_id]["IPv4Address"], "172.18.0.2/16");
    assert_eq!(members.as_object().unwrap().len(), 2);
    let none = &network(&home, "none")["Containers"];
    assert_eq!(none.as_object().unwrap().len(), 0, "{none}");
    output(cli(&home, &["create", "--name", "plain", "limits"]));
    let none = &network(&home, "none")["Containers"];
    assert_eq!(none.as_object().unwrap().len(), 1, "{none}");

    for (args, message) in [
        (
            vec!["--network", "app", "--ip", "172.18.0.9"],
            "user configured subnets",
        ),
        (
            vec!["--network", "fixed", "--ip", "10.31.0.5"],
            "is not in subnet",
        ),
        (
            vec!["--network", "fixed", "--ip", "10.30.0.10"],
            "already in use",
        ),
        (
            vec!["--network", "fixed", "--ip", "10.30.0.1"],
            "already in use",
        ),
        (vec!["--network-alias", "x"], "user-defined networks"),
        (
            vec!["--network", "host", "--network-alias", "x"],
            "user-defined networks",
        ),
        (vec!["--network", "missing"], "network missing not found"),
        (
            vec!["--network", "container:web"],
            "unsupported network mode",
        ),
    ] {
        let mut all = vec!["create", "--name", "bad"];
        all.extend(&args);
        all.push("limits");
        let error = failure(cli(&home, &all));
        assert!(error.contains(message), "{args:?}: {error}");
        assert!(!home.join("containers/bad").exists());
    }

    let busy = failure(cli(&home, &["network", "rm", "app"]));
    assert!(busy.contains("has active endpoints"), "{busy}");
    let pruned = output(cli(&home, &["network", "prune", "-f"]));
    assert!(
        !pruned.contains("app") && !pruned.contains("fixed"),
        "{pruned}"
    );
    assert!(
        lines(output(cli(
            &home,
            &["network", "ls", "--format", "{{.Name}}"]
        )))
        .contains(&"app".to_owned())
    );
    assert_eq!(
        lines(output(cli(
            &home,
            &[
                "network",
                "ls",
                "--format",
                "{{.Name}}",
                "--filter",
                "dangling=true"
            ]
        ))),
        Vec::<String>::new()
    );

    // connect and disconnect
    output(cli(
        &home,
        &["network", "connect", "--alias", "api", "fixed", "web"],
    ));
    let joined = endpoint(&home, "web", "fixed");
    assert_eq!(joined["IPAddress"], "10.30.0.2");
    assert_eq!(joined["Aliases"], json!(["api"]));
    assert_eq!(endpoint(&home, "web", "app")["IPAddress"], "172.18.0.2");
    let again = failure(cli(&home, &["network", "connect", "fixed", "web"]));
    assert!(again.contains("already exists in network fixed"), "{again}");
    output(cli(
        &home,
        &["network", "connect", "--ip", "10.30.0.20", "fixed", "plain"],
    ));
    assert_eq!(endpoint(&home, "plain", "fixed")["IPAddress"], "10.30.0.20");
    output(cli(
        &home,
        &["create", "--name", "hosted", "--network", "host", "limits"],
    ));
    let hosted = failure(cli(&home, &["network", "connect", "app", "hosted"]));
    assert!(hosted.contains("host networking"), "{hosted}");
    assert!(
        failure(cli(&home, &["network", "connect", "host", "web"])).contains("host networking")
    );
    assert!(failure(cli(&home, &["network", "connect", "app", "ghost"])).contains("ghost"));

    output(cli(&home, &["network", "disconnect", "fixed", "web"]));
    assert!(endpoint(&home, "web", "fixed").is_null());
    let not = failure(cli(&home, &["network", "disconnect", "fixed", "web"]));
    assert!(not.contains("is not connected to network fixed"), "{not}");
    output(cli(&home, &["network", "disconnect", "-f", "fixed", "web"]));
    // Leaving the primary network falls back to an isolated container.
    output(cli(&home, &["network", "disconnect", "app", "api"]));
    let inspected: Value =
        serde_json::from_str::<serde_json::Value>(&output(cli(&home, &["inspect", "api"])))
            .unwrap()[0]
            .clone();
    assert_eq!(inspected["HostConfig"]["NetworkMode"], "none");

    output(cli(&home, &["rm", "web"]));
    let error = failure(cli(&home, &["network", "rm", "fixed"]));
    assert!(error.contains("has active endpoints"), "{error}");
    output(cli(&home, &["rm", "db", "plain"]));
    output(cli(&home, &["network", "rm", "app", "fixed"]));
}

#[test]
fn privileged_containers_cannot_join_user_defined_networks() {
    // Members of user-defined networks share one user namespace, so a
    // container with power over it could reach the others' endpoints.
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["network", "create", "app"]));
    for flags in [
        &["--privileged"][..],
        &["--cap-add", "SYS_ADMIN"],
        &["--cap-add", "cap_net_admin"],
        &["--cap-add", "ALL"],
    ] {
        let mut args = vec!["create", "--name", "bad", "--network", "app"];
        args.extend_from_slice(flags);
        args.push("limits");
        let error = failure(cli(&home, &args));
        assert!(
            error.contains("shared user namespace"),
            "{flags:?}: {error}"
        );
        assert!(error.contains("network app"), "{error}");
        assert!(!home.join("containers/bad").exists());
    }
    // Other added capabilities, and privileged containers without a
    // user-defined network, are allowed.
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "ok",
            "--network",
            "app",
            "--cap-add",
            "NET_RAW",
            "limits",
        ],
    ));
    output(cli(
        &home,
        &["create", "--name", "alone", "--privileged", "limits"],
    ));
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "hosted",
            "--network",
            "host",
            "--privileged",
            "limits",
        ],
    ));
    let error = failure(cli(&home, &["network", "connect", "app", "alone"]));
    assert!(error.contains("shared user namespace"), "{error}");
    assert!(endpoint(&home, "alone", "app").is_null());
    output(cli(&home, &["rm", "ok", "alone", "hosted"]));
}

fn holder(home: &std::path::Path, body: Value) -> Value {
    serde_json::from_str(&output(cli(
        home,
        &["internal-network-request", &body.to_string()],
    )))
    .unwrap()
}

#[test]
fn network_connect_and_disconnect_hot_plug_attached_containers() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    output(cli(&home, &["network", "create", "app"]));
    output(cli(&home, &["network", "create", "other"]));
    output(cli(
        &home,
        &["create", "--name", "web", "--network", "app", "limits"],
    ));
    output(cli(&home, &["create", "--name", "idle", "limits"]));

    // With no holder running, connect only changes the record and starts none.
    output(cli(&home, &["network", "connect", "app", "idle"]));
    assert!(!home.join("network/holder.sock").exists());

    let inspected: Value =
        serde_json::from_str::<Value>(&output(cli(&home, &["inspect", "web"]))).unwrap()[0].clone();
    let id = inspected["Id"].as_str().unwrap().to_owned();
    let primary = endpoint(&home, "web", "app");
    let attachment = |endpoint: &Value| {
        json!({
            "network_id": endpoint["NetworkID"], "address": endpoint["IPAddress"],
            "prefix_len": endpoint["IPPrefixLen"], "gateway": endpoint["Gateway"],
        })
    };
    // Stands in for a running container, which the holder has attached.
    let reply = holder(
        &home,
        json!({"op": "attach", "container": id, "endpoints": [attachment(&primary)]}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let pid = holder(&home, json!({"op": "status"}))["pid"]
        .as_i64()
        .unwrap();
    let links = |home: &std::path::Path| {
        holder(home, json!({"op": "status"}))["containers"][&id]["links"].clone()
    };
    let outcome = std::panic::catch_unwind(|| {
        output(cli(&home, &["network", "connect", "other", "web"]));
        assert_eq!(links(&home).as_array().unwrap().len(), 2);
        output(cli(&home, &["network", "disconnect", "app", "web"]));
        assert_eq!(links(&home).as_array().unwrap().len(), 1);
        // A container the holder does not know is only recorded.
        output(cli(&home, &["network", "connect", "other", "idle"]));
        assert!(!endpoint(&home, "idle", "other").is_null());
    });
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    outcome.unwrap();
}

#[test]
fn bind_mounts_are_recursive_and_volume_flags_create_missing_host_directories() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let shared = root.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let missing = root.path().join("made/deep");
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "binds",
            "-v",
            &format!("{}:/made", missing.display()),
            "-v",
            &format!("{}:/shared:ro", shared.display()),
            "-v",
            "data:/data",
            "--mount",
            &format!(
                "type=bind,src={},dst=/flat,bind-recursive=disabled",
                shared.display()
            ),
            "--mount",
            &format!(
                "type=bind,src={},dst=/deep,bind-recursive=enabled",
                shared.display()
            ),
            "limits",
        ],
    ));
    // Like Docker, `-v` creates a missing host directory; `--mount` does not.
    assert!(missing.is_dir());
    let spec = spec(&home, "binds");
    for destination in ["/made", "/shared", "/data", "/deep"] {
        let options = mount_options(&spec, destination);
        assert!(
            options.contains(&"rbind".to_owned()),
            "{destination}: {options:?}"
        );
        assert!(
            !options.contains(&"bind".to_owned()),
            "{destination}: {options:?}"
        );
    }
    let flat = mount_options(&spec, "/flat");
    assert!(flat.contains(&"bind".to_owned()) && !flat.contains(&"rbind".to_owned()));
    let error = failure(cli(
        &home,
        &[
            "create",
            "--mount",
            &format!(
                "type=bind,src={},dst=/x,bind-recursive=sometimes",
                shared.display()
            ),
            "limits",
        ],
    ));
    assert!(error.contains("bind-recursive"), "{error}");
    let error = failure(cli(
        &home,
        &[
            "create",
            "--mount",
            "type=volume,dst=/x,bind-recursive=disabled",
            "limits",
        ],
    ));
    assert!(error.contains("unexpected key 'bind-recursive'"), "{error}");
}

#[test]
fn dns_options_and_extra_hosts_are_validated_and_recorded() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    for (args, expected) in [
        (
            &["--dns", "not-an-ip"][..],
            "not-an-ip is not an ip address",
        ),
        (
            &["--add-host", "nocolon"][..],
            "bad format for add-host: \"nocolon\"",
        ),
        (
            &["--add-host", ":10.0.0.1"][..],
            "bad format for add-host: \":10.0.0.1\"",
        ),
        (
            &["--add-host", "db:10.0.0"][..],
            "invalid IP address in add-host: \"10.0.0\"",
        ),
    ] {
        let mut all = vec!["create"];
        all.extend_from_slice(args);
        all.push("missing-image");
        let error = failure(cli(&home, &all));
        assert!(error.contains(expected), "{args:?}: {error}");
    }

    scratch_image(root.path(), &home);
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "web",
            "--dns",
            "192.0.2.53",
            "--dns",
            "2001:db8::53",
            "--dns-search",
            "corp.example",
            "--dns-opt",
            "timeout:2",
            "--dns-option",
            "attempts:3",
            "--add-host",
            "db:10.0.0.9",
            "--add-host",
            "v6=[2001:db8::9]",
            "--add-host",
            "gw:host-gateway",
            "limits",
        ],
    ));
    let inspected: Value = serde_json::from_str(&output(cli(&home, &["inspect", "web"]))).unwrap();
    let container = &inspected[0]["HostConfig"];
    assert_eq!(container["Dns"], json!(["192.0.2.53", "2001:db8::53"]));
    assert_eq!(container["DnsSearch"], json!(["corp.example"]));
    assert_eq!(container["DnsOptions"], json!(["timeout:2", "attempts:3"]));
    assert_eq!(
        container["ExtraHosts"],
        json!(["db:10.0.0.9", "v6:2001:db8::9", "gw:host-gateway"])
    );
}

// Host-folder volumes: Docker's local driver with `type=none`, `o=bind` and
// `device=PATH` mounts PATH wherever the volume is used.
#[test]
fn host_folder_volumes_bind_their_device() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("ctx");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY seed /seed/file\n",
    )
    .unwrap();
    fs::write(context.join("seed"), "seeded").unwrap();
    output(cli(
        &home,
        &["build", "-t", "seedimg", context.to_str().unwrap()],
    ));
    let folder = root.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let device = format!("device={}", folder.display());
    assert_eq!(
        output(cli(
            &home,
            &[
                "volume",
                "create",
                "--opt",
                "type=none",
                "-o",
                "o=bind",
                "-o",
                &device,
                "hostdir"
            ]
        )),
        "hostdir\n"
    );
    let inspected: Value =
        serde_json::from_str(&output(cli(&home, &["volume", "inspect", "hostdir"]))).unwrap();
    assert_eq!(
        inspected[0]["Options"],
        serde_json::json!({"type": "none", "o": "bind", "device": folder.display().to_string()})
    );
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "user",
            "-v",
            "hostdir:/seed",
            "seedimg",
            "/x",
        ],
    ));
    let spec = spec(&home, "user");
    assert_eq!(
        find_mount(&spec, "/seed")["source"],
        folder.to_str().unwrap()
    );
    // An empty folder is filled from the image, as an empty volume is.
    assert_eq!(fs::read_to_string(folder.join("file")).unwrap(), "seeded");
    let mounts: Value = serde_json::from_str(&output(cli(&home, &["inspect", "user"]))).unwrap();
    let mount = &mounts[0]["Mounts"][0];
    assert_eq!(mount["Type"], "volume");
    assert_eq!(mount["Name"], "hostdir");
    output(cli(&home, &["rm", "user"]));
    output(cli(&home, &["volume", "rm", "hostdir"]));
    assert_eq!(
        fs::read_to_string(folder.join("file")).unwrap(),
        "seeded",
        "removing the volume leaves the folder"
    );
}

#[test]
fn host_folder_volumes_refuse_what_they_cannot_mount() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    assert!(
        failure(cli(&home, &["volume", "create", "-o", "type=nfs", "-o", "device=:/x", "n"]))
            .contains("only host-folder volumes are supported: --opt type=none --opt o=bind --opt device=/PATH")
    );
    assert!(
        failure(cli(
            &home,
            &[
                "volume",
                "create",
                "-o",
                "type=none",
                "-o",
                "device=/x",
                "n"
            ]
        ))
        .contains("only host-folder volumes are supported")
    );
    assert!(
        failure(cli(
            &home,
            &[
                "volume",
                "create",
                "-o",
                "type=none",
                "-o",
                "o=bind",
                "-o",
                "device=rel",
                "n"
            ]
        ))
        .contains("volume device must be an absolute path, not \"rel\"")
    );
    assert!(
        failure(cli(&home, &["volume", "create", "-o", "colour=red", "n"]))
            .contains("invalid option key: \"colour\"")
    );
    assert!(
        failure(cli(&home, &["volume", "create", "-o", "novalue", "n"]))
            .contains("invalid option \"novalue\": use KEY=VALUE")
    );
    // A missing folder fails where the volume is mounted, as in Docker.
    let gone = root.path().join("gone");
    output(cli(
        &home,
        &[
            "volume",
            "create",
            "-o",
            "type=none",
            "-o",
            "o=bind",
            "-o",
            &format!("device={}", gone.display()),
            "lost",
        ],
    ));
    let context = root.path().join("ctx");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("Dockerfile"), "FROM scratch\nCOPY f /f\n").unwrap();
    fs::write(context.join("f"), "x").unwrap();
    output(cli(
        &home,
        &["build", "-t", "tiny", context.to_str().unwrap()],
    ));
    let error = failure(cli(&home, &["create", "-v", "lost:/data", "tiny", "/f"]));
    assert!(
        error.contains(&format!(
            "mount volume lost: device {}: No such file or directory",
            gone.display()
        )),
        "{error}"
    );
}

// Volume options at container create: `--mount type=volume,volume-opt=…`
// creates the volume with those options, as Docker does, when the mount
// creates it (an existing volume keeps its own).
#[test]
fn mount_volume_opts_create_host_folder_volumes() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("ctx");
    fs::create_dir(&context).unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY seed /seed/file\n",
    )
    .unwrap();
    fs::write(context.join("seed"), "seeded").unwrap();
    output(cli(
        &home,
        &["build", "-t", "seedimg", context.to_str().unwrap()],
    ));
    let folder = root.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let opts = format!(
        "volume-driver=local,volume-opt=type=none,volume-opt=o=bind,volume-opt=device={}",
        folder.display()
    );
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "named",
            "--mount",
            &format!("type=volume,source=viamount,target=/seed,{opts}"),
            "seedimg",
            "/x",
        ],
    ));
    let inspected: Value =
        serde_json::from_str(&output(cli(&home, &["volume", "inspect", "viamount"]))).unwrap();
    assert_eq!(inspected[0]["Options"]["device"], folder.to_str().unwrap());
    assert_eq!(
        find_mount(&spec(&home, "named"), "/seed")["source"],
        folder.to_str().unwrap()
    );
    assert_eq!(fs::read_to_string(folder.join("file")).unwrap(), "seeded");

    // An anonymous volume with options binds the folder too.
    let other = root.path().join("other");
    fs::create_dir(&other).unwrap();
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "anon",
            "--mount",
            &format!(
                "type=volume,target=/data,volume-opt=type=none,volume-opt=o=bind,volume-opt=device={}",
                other.display()
            ),
            "seedimg",
            "/x",
        ],
    ));
    assert_eq!(
        find_mount(&spec(&home, "anon"), "/data")["source"],
        other.to_str().unwrap()
    );

    // The volume exists now, so new options are ignored, as in Docker.
    output(cli(
        &home,
        &[
            "create",
            "--name",
            "again",
            "--mount",
            &format!(
                "type=volume,source=viamount,target=/seed,volume-opt=type=none,volume-opt=o=bind,volume-opt=device={}",
                other.display()
            ),
            "seedimg",
            "/x",
        ],
    ));
    assert_eq!(
        find_mount(&spec(&home, "again"), "/seed")["source"],
        folder.to_str().unwrap()
    );
}

#[test]
fn mount_volume_opts_are_checked() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let context = root.path().join("ctx");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("Dockerfile"), "FROM scratch\nCOPY f /f\n").unwrap();
    fs::write(context.join("f"), "x").unwrap();
    output(cli(
        &home,
        &["build", "-t", "img", context.to_str().unwrap()],
    ));
    let check = |mount: &str, want: &str| {
        let error = failure(cli(&home, &["create", "--mount", mount, "img", "/x"]));
        assert!(error.contains(want), "{mount}: {error}");
    };
    check(
        "type=bind,source=/tmp,target=/x,volume-opt=type=none",
        "unexpected key 'volume-opt' for mount type \"bind\"",
    );
    check(
        "type=tmpfs,target=/x,volume-driver=local",
        "unexpected key 'volume-driver' for mount type \"tmpfs\"",
    );
    check(
        "type=volume,target=/x,volume-driver=nfs",
        "unsupported volume driver \"nfs\"",
    );
    check(
        "type=volume,target=/x,volume-opt=type=nfs",
        "only host-folder volumes are supported",
    );
    check(
        "type=volume,target=/x,volume-opt=junk",
        "invalid option \"junk\": use KEY=VALUE",
    );
}

/// The image and three containers, oldest first, that the `ps` tests list.
fn listed_containers(root: &std::path::Path) -> std::path::PathBuf {
    let home = root.join("store");
    scratch_image(root, &home);
    output(cli(
        &home,
        &["volume", "create", "a-rather-long-volume-name"],
    ));
    for args in [
        &[
            "--name",
            "first",
            "-l",
            "com.example.env-kind=prod,blue",
            "limits",
        ][..],
        &[
            "--name",
            "second",
            "-l",
            "tier=web",
            "-v",
            "a-rather-long-volume-name:/data",
            "limits",
            "sh",
            "-c",
            "echo something long enough",
        ],
        &["--name", "third", "limits"],
    ] {
        output(cli(&home, &[&["create"], args].concat()));
    }
    home
}

fn names(home: &std::path::Path, args: &[&str]) -> Vec<String> {
    let all = [&["ps", "--format", "{{.Names}}"], args].concat();
    lines(output(cli(home, &all)))
}

/// The error text of a command that must exit with `code` and print nothing.
fn refused(home: &std::path::Path, args: &[&str], code: i32) -> String {
    let result = cli(home, args);
    let error = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(code), "{args:?}: {error}");
    assert!(result.stdout.is_empty(), "{args:?}");
    error
}

#[test]
fn ps_filters_containers_like_the_engine_api() {
    let root = tempfile::tempdir().unwrap();
    let home = listed_containers(root.path());
    let id = output(cli(&home, &["ps", "-aq", "--filter", "name=second"]));
    let id_filter = format!("id={}", id.trim());
    let everything = ["third", "second", "first"];
    for (filters, expected) in [
        (vec!["name=ir"], vec!["third", "first"]),
        (vec!["name=^/first$"], vec!["first"]),
        // Values of one key are alternatives; every key must match.
        (vec!["name=first", "name=second"], vec!["second", "first"]),
        (vec!["name=first", "label=tier"], vec![]),
        (vec!["label=tier=web"], vec!["second"]),
        (vec!["label=com.example.env-kind"], vec!["first"]),
        (vec![id_filter.as_str()], vec!["second"]),
        (vec!["ancestor=limits"], everything.to_vec()),
        (vec!["volume=/data"], vec!["second"]),
        (vec!["before=second"], vec!["first"]),
        (vec!["since=second"], vec!["third"]),
        (vec!["exited=0"], vec![]),
        (vec!["health=none"], everything.to_vec()),
        // Docker trims the key and value, and ignores an empty filter.
        (vec![" Name = second "], vec!["second"]),
        (vec![""], everything.to_vec()),
    ] {
        let mut args = vec!["-a"];
        for filter in &filters {
            args.extend(["-f", filter]);
        }
        assert_eq!(names(&home, &args), expected, "{filters:?}");
    }
    // A status filter looks at every container, others only at running ones.
    assert_eq!(names(&home, &["--filter", "status=created"]), everything);
    assert!(names(&home, &["--filter", "name=first"]).is_empty());
    assert_eq!(
        output(cli(&home, &["container", "ls", "-aq", "-f", "name=second"])),
        id
    );

    for (filter, message) in [
        ("bogus=x", "invalid filter 'bogus'"),
        ("bogus", "invalid filter 'bogus': expected KEY=VALUE"),
        ("status=sleeping", "invalid filter 'status=sleeping'"),
        ("exited=soon", "invalid filter 'exited=soon'"),
        ("publish=99999", "invalid filter 'publish=99999'"),
        ("name=(", "invalid filter 'name=('"),
        ("before=nope", "No such container: nope"),
    ] {
        assert_eq!(
            refused(&home, &["ps", "-a", "-f", filter], 1),
            format!("bocker: {message}\n")
        );
    }
}

#[test]
fn ps_lists_the_last_created_containers_in_any_state() {
    let root = tempfile::tempdir().unwrap();
    let home = listed_containers(root.path());
    for (args, expected) in [
        (&["-l"][..], &["third"][..]),
        (&["--latest"], &["third"]),
        (&["-n", "2"], &["third", "second"]),
        (&["--last", "9"], &["third", "second", "first"]),
        (&["--last=2", "-l"], &["third", "second"]),
        // The limit counts containers the filters matched.
        (&["-l", "-f", "label=tier"], &["second"]),
        // Without a positive count only running containers are listed.
        (&["-n", "0"], &[]),
        (&["-n", "-1"], &[]),
        (&["-a", "-n", "-1"], &["third", "second", "first"]),
    ] {
        assert_eq!(names(&home, args), expected, "{args:?}");
    }
}

#[test]
fn ps_formats_tables_json_and_templates() {
    let root = tempfile::tempdir().unwrap();
    let home = listed_containers(root.path());
    let list = |args: &[&str]| output(cli(&home, &[&["ps", "-a"], args].concat()));

    // The ages, and with them the column widths, change between two calls.
    let without_ages = |table: String| -> Vec<String> {
        let start = table.find("CREATED").unwrap();
        let end = table.find("STATUS").unwrap();
        table
            .lines()
            .map(|line| {
                let line: Vec<char> = line.chars().collect();
                line[..start].iter().chain(&line[end..]).collect()
            })
            .collect()
    };
    assert_eq!(
        without_ages(list(&["--format", "table"])),
        without_ages(list(&[]))
    );
    let sized = list(&["-s"]);
    assert!(sized.lines().next().unwrap().ends_with("NAMES     SIZE"));
    assert!(sized.contains("0B (virtual 7B)"), "{sized}");

    let rows: Vec<Value> = lines(list(&["--format", "json"]))
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    let row = &rows[1];
    let keys: Vec<_> = row.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "Command",
            "CreatedAt",
            "ID",
            "Image",
            "Labels",
            "LocalVolumes",
            "Mounts",
            "Names",
            "Networks",
            "Ports",
            "RunningFor",
            "Size",
            "State",
            "Status",
        ]
    );
    assert_eq!(row["Command"], "\"sh -c 'echo somethi…\"");
    assert_eq!(row["ID"].as_str().unwrap().len(), 12);
    assert_eq!(row["Image"], "limits");
    assert_eq!(row["Labels"], "tier=web");
    assert_eq!(row["LocalVolumes"], "1");
    assert_eq!(row["Mounts"], "a-rather-long-…");
    assert_eq!(row["Names"], "second");
    assert_eq!(row["Ports"], "");
    assert_eq!(row["State"], "created");
    assert_eq!(row["Status"], "Created");
    // Sizes are measured only when asked for.
    assert_eq!(row["Size"], "0B");
    assert!(row["RunningFor"].as_str().unwrap().ends_with(" ago"));
    assert!(row["CreatedAt"].as_str().unwrap().ends_with(" +0000 UTC"));
    let whole = list(&["--format", "{{json .}}", "-f", "name=second"]);
    assert_eq!(&serde_json::from_str::<Value>(&whole).unwrap(), row);
    let full = list(&["--no-trunc", "--format", "{{.Mounts}} {{.ID}}", "-n", "2"]);
    let full = full.lines().nth(1).unwrap();
    let (mount, id) = full.split_once(' ').unwrap();
    assert_eq!((mount, id.len()), ("a-rather-long-volume-name", 64));

    // An escaped tab or newline in a template is a real one.
    assert_eq!(
        list(&["--format", r"{{.Names}}\t{{upper .State}}", "-l"]),
        "third\tCREATED\n"
    );
    assert_eq!(list(&["--format", "{{.Size}}", "-l"]), "0B (virtual 7B)\n");
    for label in [
        r#"{{.Label "com.example.env-kind"}}"#,
        r#"{{"com.example.env-kind" | .Label}}"#,
        r#"{{if (.Label "com.example.env-kind")}}{{$.Label "com.example.env-kind"}}{{end}}"#,
        r#"{{with .Names}}{{$.Label `com.example.env-kind`}}{{end}}"#,
    ] {
        assert_eq!(list(&["--format", label]), "\n\nprod,blue\n", "{label}");
    }
    assert_eq!(
        list(&["--format", r#"text .Label "x" {{print ".Label x"}}"#, "-l"]),
        "text .Label \"x\" .Label x\n"
    );
    assert_eq!(
        list(&[
            "--format",
            r#"table {{.Names}}\t{{.Label "com.example.env-kind"}}\t{{.CreatedAt}}\t{{.LocalVolumes}}"#,
        ])
        .lines()
        .next()
        .unwrap(),
        "NAMES     env kind    CREATED AT                      LOCAL VOLUMES"
    );
    assert_eq!(
        lines(list(&["--format", r"table {{.ID}}\t{{.Names}}"]))[0],
        "CONTAINER ID   NAMES"
    );

    // Docker keeps quiet output and warns about the ignored format.
    let quiet = cli(&home, &["ps", "-aq", "--format", "{{.Names}}"]);
    assert_eq!(
        String::from_utf8_lossy(&quiet.stderr),
        "WARNING: Ignoring custom format, because both --format and --quiet are set.\n"
    );
    assert_eq!(output(quiet), list(&["-q"]));

    for template in ["{{.Names", "{{.Names}} {{.Nope}}", "{{.Label}}"] {
        let error = refused(&home, &["ps", "-a", "--format", template], 1);
        assert!(error.contains("ps template"), "{error}");
        assert!(error.len() < 200, "{error}");
    }
}

#[test]
fn inspect_formats_containers_with_templates() {
    let root = tempfile::tempdir().unwrap();
    let home = listed_containers(root.path());
    let inspect = |format: &str, names: &[&str]| {
        output(cli(&home, &[&["inspect", "-f", format], names].concat()))
    };
    let documents: Value =
        serde_json::from_str(&output(cli(&home, &["inspect", "first", "second"]))).unwrap();
    assert_eq!(
        inspect(
            "{{.Name}} {{.State.Status}} {{.RestartCount}} {{.Config.OpenStdin}}",
            &["first", "second"]
        ),
        "/first created 0 false\n/second created 0 false\n"
    );
    assert_eq!(
        inspect("{{json .Config.Cmd}}", &["second"]),
        "[\"sh\",\"-c\",\"echo something long enough\"]\n"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&inspect("{{json .NetworkSettings}}", &["second"])).unwrap(),
        documents[1]["NetworkSettings"]
    );
    assert_eq!(
        inspect(
            r#"{{index .Config.Labels "com.example.env-kind"}}{{range .Mounts}}{{.Destination}}{{end}}"#,
            &["first"]
        ),
        "prod,blue\n"
    );
    // Templates can range over collections that are null when empty, and
    // optional keys the document leaves out read as Go's missing map keys.
    assert_eq!(
        inspect(
            "{{range .Mounts}}x{{end}}{{range .HostConfig.CapAdd}}x{{end}}{{json .Config.Labels}} {{.Config.Project}} {{.State.Health}}",
            &["third"]
        ),
        "{} <no value> <no value>\n"
    );
    let json = output(cli(
        &home,
        &[
            "container",
            "inspect",
            "--format",
            "json",
            "first",
            "second",
        ],
    ));
    assert_eq!(json.lines().count(), 1);
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), documents);
    // An empty format is no format.
    assert_eq!(
        inspect("", &["first"]),
        output(cli(&home, &["inspect", "first"]))
    );

    let partial = cli(&home, &["inspect", "-f", "{{.Name}}", "ghost", "third"]);
    assert_eq!(partial.status.code(), Some(1));
    assert_eq!(partial.stdout, b"/third\n");
    assert_eq!(partial.stderr, b"bocker: no such object: ghost\n");

    let error = refused(&home, &["inspect", "-f", "{{.Name", "first"], 64);
    assert!(error.contains("template parsing error"), "{error}");
    let nope = cli(&home, &["inspect", "-f", "{{.Nope}}", "first"]);
    assert_eq!(nope.status.code(), Some(1));
    // As in Docker, the line of the text that failed is empty.
    assert_eq!(nope.stdout, b"\n");
    let error = String::from_utf8(nope.stderr).unwrap();
    assert!(error.contains("no field Nope"), "{error}");
    assert!(error.len() < 200, "{error}");
}

#[test]
fn rmi_refuses_images_containers_use_and_force_removes_them() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let id = image_id(&home, "limits");
    let short = &id[7..19];
    output(cli(&home, &["tag", "limits", "copy:v1"]));
    output(cli(&home, &["create", "--name", "user", "limits"]));
    let container = output(cli(&home, &["ps", "-aq"]));
    let container = &container.trim()[..12];
    let refused = |args: &[&str], message: &str| {
        let result = cli(&home, args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        let error = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(error.contains(message), "{args:?}: {error}");
        error
    };

    // An ID that names several tags is ambiguous without force.
    refused(
        &["rmi", short],
        &format!(
            "conflict: unable to delete {short} (must be forced) - image is referenced in multiple repositories"
        ),
    );

    // In a batch, one tag can go; the last one can't while a container uses
    // the image. The other references still go.
    fs::write(root.path().join("limits-context/program"), "other").unwrap();
    let context = root.path().join("limits-context");
    output(cli(
        &home,
        &["build", "-t", "unused", context.to_str().unwrap()],
    ));
    let error = refused(
        &["rmi", "copy:v1", "limits", "missing", "unused"],
        &format!(
            "conflict: unable to remove repository reference \"limits:latest\" (must force) - container {container} is using its referenced image {short}"
        ),
    );
    assert!(error.contains("image missing is not loaded"), "{error}");
    let tags = output(cli(&home, &["images"]));
    assert!(tags.contains(&format!("limits:latest   {short}")), "{tags}");
    assert!(!tags.contains("copy") && !tags.contains("unused"), "{tags}");
    refused(
        &["image", "rm", short],
        &format!(
            "conflict: unable to delete {short} (must be forced) - image is being used by stopped container {container}"
        ),
    );
    assert!(home.join("configs").join(&id[7..]).exists());

    output(cli(&home, &["tag", "limits", "copy:v1"]));
    output(cli(&home, &["image", "rm", "--force", short]));
    assert_eq!(
        output(cli(&home, &["images"])),
        "IMAGE   ID             DISK USAGE   CONTENT SIZE   EXTRA\n"
    );
    assert!(!home.join("configs").join(&id[7..]).exists());

    // As in Docker, force reports a missing image but doesn't fail.
    refused(&["rmi", "limits"], "image limits is not loaded");
    let forced = cli(&home, &["rmi", "-f", "limits"]);
    assert!(forced.status.success());
    assert!(String::from_utf8_lossy(&forced.stderr).contains("image limits is not loaded"));
}

#[test]
fn images_and_inspect_show_the_digests_registries_gave_each_repository() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    let (image, server) = registry(&["/program"]);
    output(cli(&home, &["pull", "--insecure-registry", &image]));
    server.join().unwrap();
    let inspect = |name: &str| -> Value {
        serde_json::from_str::<Value>(&output(cli(&home, &["image", "inspect", name]))).unwrap()[0]
            .clone()
    };
    let inspected = inspect(&image);
    let id = inspected["Id"].as_str().unwrap().to_owned();
    assert!(inspected["Config"].is_object() && inspected["RootFS"]["Layers"].is_array());
    let digests = inspected["RepoDigests"].as_array().unwrap();
    assert_eq!(digests.len(), 1, "{inspected}");
    let digest = digests[0]
        .as_str()
        .unwrap()
        .strip_prefix(&format!("{image}@"))
        .unwrap()
        .to_owned();
    assert!(digest.starts_with("sha256:") && digest.len() == 71);

    // A tag in another repository doesn't take the digest over.
    output(cli(&home, &["tag", &image, "local:1"]));
    output(cli(&home, &["tag", &image, &format!("{image}:2")]));
    let format = "{{.Repository}} {{.Tag}} {{.Digest}}";
    let listed = |args: &[&str]| {
        let mut lines: Vec<_> = output(cli(&home, &[&["images"], args].concat()))
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        lines.sort();
        lines
    };
    let mut expected = vec![
        format!("{image} 2 {digest}"),
        format!("{image} latest {digest}"),
        "local 1 <none>".to_owned(),
    ];
    expected.sort();
    assert_eq!(listed(&["--format", format]), expected);
    assert_eq!(listed(&["--digests", "--format", format]), expected);
    let table = listed(&["--digests"]);
    assert_eq!(table.len(), 4, "{table:?}");
    let row = format!("{image} latest {digest} {}", &id[7..19]);
    assert!(table.iter().any(|line| line.starts_with(&row)), "{table:?}");

    // Each digest has a row; one without a tag shows only its repository.
    let index_path = home.join("images.json");
    let edit = |change: &dyn Fn(&mut Value)| {
        let mut index: Value = serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
        change(&mut index);
        fs::write(&index_path, serde_json::to_vec(&index).unwrap()).unwrap();
    };
    let [a, b, c] = ["a", "b", "c"].map(|digit| format!("sha256:{}", digit.repeat(64)));
    edit(&|index| {
        index["tags"] = json!({"alpha:1": id, "beta:1": id});
        index["digests"][&id] = json!([
            format!("alpha@{a}"),
            format!("alpha@{b}"),
            format!("gamma@{c}")
        ]);
    });
    let all = vec![
        format!("alpha 1 {a}"),
        format!("alpha 1 {b}"),
        "beta 1 <none>".to_owned(),
        format!("gamma <none> {c}"),
    ];
    assert_eq!(listed(&["--digests", "--format", format]), all);
    assert_eq!(listed(&["alpha", "--format", format]), all[..2]);
    assert_eq!(
        listed(&["--filter", "reference=gamma", "--format", format]),
        all[3..]
    );
    // Without digests in the output, each tag has one row.
    let tags = "{{.Repository}} {{.Tag}}";
    assert_eq!(listed(&["--format", tags]), ["alpha 1", "beta 1"]);
    let json_digests = |args: &[&str]| -> Vec<Value> {
        listed(args)
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["Digest"].clone())
            .collect()
    };
    assert_eq!(
        json_digests(&["--format", "json"]),
        [json!("<none>"), json!("<none>")]
    );
    assert!(json_digests(&["--digests", "--format", "json"]).contains(&json!(a)));

    // A repository's digests go with its last tag.
    output(cli(&home, &["rmi", "alpha:1"]));
    assert_eq!(
        inspect("beta:1")["RepoDigests"],
        json!([format!("gamma@{c}")])
    );

    // An untagged image is still dangling, and names what it was pulled as.
    edit(&|index| index["tags"] = json!({}));
    assert_eq!(
        listed(&["--filter", "dangling=true", "--format", format]),
        all[3..]
    );
    edit(&|index| index["digests"] = json!({}));
    assert_eq!(
        listed(&["--all", "--digests", "--format", format]),
        ["<none> <none> <none>"]
    );
    assert_eq!(inspect(&id)["RepoDigests"], json!([]));
}

#[test]
fn an_image_tagged_and_pulled_by_digest_is_one_reference_to_its_repository() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let id = image_id(&home, "limits");
    let digest = format!("app@sha256:{}", "a".repeat(64));
    let index_path = home.join("images.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
    index["tags"] = json!({"app:1": id, digest.as_str(): id});
    index["digests"] = json!({id.as_str(): [digest]});
    let both = serde_json::to_vec(&index).unwrap();
    fs::write(&index_path, &both).unwrap();
    let listed = || output(cli(&home, &["images", "--format", "{{.Tag}} {{.Digest}}"]));
    let pinned = "a".repeat(64);
    assert_eq!(listed(), format!("1 sha256:{pinned}\n"));

    // The digest reference was pulled by name, so it outlives the tag.
    output(cli(&home, &["rmi", "app:1"]));
    assert_eq!(listed(), format!("<none> sha256:{pinned}\n"));
    output(cli(&home, &["rmi", &digest]));
    assert_eq!(listed(), "");

    // The ID names one repository, so it needs no force. The files went with
    // the image, but removing it doesn't read them.
    fs::write(&index_path, &both).unwrap();
    output(cli(&home, &["rmi", &id]));
    assert_eq!(output(cli(&home, &["images", "-q"])), "");
}

/// A Compose project folder, run from inside it with a known environment.
struct ComposeProject {
    root: tempfile::TempDir,
}

impl ComposeProject {
    fn new(files: &[(&str, &str)]) -> Self {
        let project = Self {
            root: tempfile::tempdir().unwrap(),
        };
        for (name, text) in files {
            project.write(name, text);
        }
        project
    }

    fn dir(&self) -> std::path::PathBuf {
        self.root.path().join("app")
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bocker"));
        for name in [
            "COMPOSE_FILE",
            "COMPOSE_PATH_SEPARATOR",
            "COMPOSE_PROJECT_NAME",
            "COMPOSE_PROFILES",
        ] {
            command.env_remove(name);
        }
        command
            .env("BOCKER_HOME", self.root.path().join("store"))
            .envs(env.iter().copied())
            .current_dir(self.dir())
            .arg("compose")
            .args(args)
            .output()
            .unwrap()
    }

    /// The resolved project and anything written to standard error.
    fn config(&self, args: &[&str], env: &[(&str, &str)]) -> (Value, String) {
        let mut all = args.to_vec();
        all.push("config");
        let result = self.run(&all, env);
        let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
        (serde_yaml_ng::from_str(&output(result)).unwrap(), stderr)
    }

    fn error(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let result = self.run(args, env);
        assert!(!result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stderr).unwrap()
    }
}

#[test]
fn compose_interpolates_values_without_changing_their_types() {
    let project = ComposeProject::new(&[(
        "compose.yaml",
        r#"services:
  web:
    image: ${REPO:-example}:${TAG-latest}
    command: run $NAME ${EMPTY:-colon} "${EMPTY-dash}" ${NAME:+alt} ${NONE:+never} ${EMPTY+set} ${NONE:-${NAME:-x}} $$HOME $${LITERAL} $5
    entrypoint: ["${NAME}", "${NUMBER}"]
    ports: ["${PORT}", "127.0.0.1:${PORT}:80"]
    pids_limit: ${NUMBER}
    read_only: ${FLAG}
    mem_limit: ${MEMORY:-64m}
    user: 1000
    healthcheck: { test: "probe $${PORT}", retries: "${RETRIES:-4}", disable: "${NONE:-false}" }
    environment:
      OCTAL: ${OCTAL}
      TRUTH: ${FLAG}
      ${NAME}: key
      INJECT: ${INJECT}
  list:
    image: example
    environment: ["A=${OCTAL}", "SPACED=${INJECT}"]
"#,
    )]);
    let env = [
        ("NAME", "app"),
        ("EMPTY", ""),
        ("PORT", "8080"),
        ("NUMBER", "50"),
        ("FLAG", "true"),
        ("OCTAL", "010"),
        ("INJECT", "x\n  evil: [1] # no"),
    ];
    let (config, stderr) = project.config(&[], &env);
    assert_eq!(stderr, "");
    let web = &config["services"]["web"];
    assert_eq!(web["image"], "example:latest");
    // The output escapes dollar signs, so it is a valid Compose file again.
    assert_eq!(
        web["command"],
        json!([
            "run",
            "app",
            "colon",
            "",
            "alt",
            "set",
            "app",
            "$$HOME",
            "$${LITERAL}",
            "$$5"
        ])
    );
    assert_eq!(web["entrypoint"], json!(["app", "50"]));
    assert_eq!(
        web["ports"],
        json!([{"mode": "ingress", "target": 8080, "protocol": "tcp"}, {"mode": "ingress", "host_ip": "127.0.0.1", "target": 80, "published": "8080", "protocol": "tcp"}])
    );
    assert_eq!(web["pids_limit"], 50);
    assert_eq!(web["read_only"], true);
    assert_eq!(web["mem_limit"], "67108864");
    assert_eq!(web["user"], "1000");
    assert_eq!(web["healthcheck"]["retries"], 4);
    assert_eq!(
        web["healthcheck"]["test"],
        json!(["CMD-SHELL", "probe $${PORT}"])
    );
    assert_eq!(
        web["environment"],
        json!({"OCTAL": "010", "TRUTH": "true", "$${NAME}": "key", "INJECT": "x\n  evil: [1] # no"})
    );
    assert_eq!(
        config["services"]["list"]["environment"],
        json!({"A": "010", "SPACED": "x\n  evil: [1] # no"})
    );
}

#[test]
fn compose_warns_once_about_an_unset_variable_and_locates_bad_ones() {
    let project = ComposeProject::new(&[(
        "compose.yaml",
        "services:\n  web:\n    image: example\n    command: a${GONE}b $GONE\n",
    )]);
    let (config, stderr) = project.config(&[], &[]);
    assert_eq!(config["services"]["web"]["command"], json!(["ab"]));
    assert_eq!(
        stderr,
        "bocker: warning: The \"GONE\" variable is not set. Defaulting to a blank string.\n"
    );
    for (line, message) in [
        (
            "command: ${GONE:?set it, $$1}",
            "error while interpolating services.web.command: required variable GONE is missing a value: set it, $1",
        ),
        (
            "command: ${GONE?}",
            "error while interpolating services.web.command: required variable GONE is missing a value",
        ),
        (
            "command: ${EMPTY:?blank}",
            "error while interpolating services.web.command: required variable EMPTY is missing a value: blank",
        ),
        (
            "ports: ['80', '${PORT']",
            "invalid interpolation format for services.web.ports.[].\nYou may need to escape any $ with another $.\n${PORT",
        ),
        (
            "command: '${GONE!x}'",
            "invalid interpolation format for services.web.command.",
        ),
        (
            "read_only: ${WORD}",
            "error while interpolating services.web.read_only: failed to cast to expected type: invalid boolean: word",
        ),
        (
            "pids_limit: ${WORD}",
            "error while interpolating services.web.pids_limit: failed to cast to expected type: invalid integer: word",
        ),
    ] {
        project.write(
            "compose.yaml",
            &format!("services:\n  web:\n    image: example\n    {line}\n"),
        );
        let stderr = project.error(&["config"], &[("EMPTY", ""), ("WORD", "word")]);
        assert!(stderr.contains(message), "{line}: {stderr}");
    }
    // Errors about the file itself still give the line of the file.
    project.write(
        "compose.yaml",
        "# a comment\nservices:\n  web:\n    image: example\n    bogus: 1\n",
    );
    let stderr = project.error(&["config"], &[]);
    assert!(
        stderr.contains("unknown field `bogus`") && stderr.contains("line 5"),
        "{stderr}"
    );
}

#[test]
fn compose_reads_variables_from_the_shell_and_env_files() {
    let project = ComposeProject::new(&[
        (
            "compose.yaml",
            "services:\n  web:\n    image: example\n    environment: { V: '$V', W: '${W-unset}', X: '${X-unset}' }\n",
        ),
        (
            ".env",
            "# comment\nV=dotenv\nexport W='lit $V' # comment\nX=\"${V}\\t$V\"\n",
        ),
        ("one.env", "V=one\nW=one\n"),
        ("two.env", "V=two\nX=${W}\n"),
        (
            "sub/compose.yaml",
            "services: { web: { image: 'example:$V' } }\n",
        ),
        ("sub/.env", "V=sub\n"),
    ]);
    let environment = |args: &[&str], env: &[(&str, &str)]| {
        project.config(args, env).0["services"]["web"]["environment"].clone()
    };
    assert_eq!(
        environment(&[], &[]),
        json!({"V": "dotenv", "W": "lit $$V", "X": "dotenv\tdotenv"})
    );
    assert_eq!(
        environment(&[], &[("V", "shell")]),
        json!({"V": "shell", "W": "lit $$V", "X": "shell\tshell"})
    );
    // Later files win, and --env-file replaces the default .env.
    assert_eq!(
        environment(&["--env-file", "one.env", "--env-file", "two.env"], &[]),
        json!({"V": "two", "W": "one", "X": "one"})
    );
    assert_eq!(
        environment(&["--env-file", "one.env"], &[("V", "")]),
        json!({"V": "", "W": "one", "X": "unset"})
    );
    // The default .env sits beside the Compose file.
    let (config, _) = project.config(&["-f", "sub/compose.yaml"], &[]);
    assert_eq!(config["services"]["web"]["image"], "example:sub");
    let stderr = project.error(&["--env-file", "gone.env", "config"], &[]);
    assert!(
        stderr.contains("couldn't find env file: ") && stderr.contains("/app/gone.env"),
        "{stderr}"
    );
    project.write("bad.env", "OK=1\nA B=secret\n");
    let stderr = project.error(&["--env-file", "bad.env", "config"], &[]);
    assert!(
        stderr.contains("/app/bad.env: line 2: key cannot contain a space"),
        "{stderr}"
    );
    assert!(!stderr.contains("secret"), "{stderr}");
}

#[test]
fn compose_file_and_project_name_come_from_the_environment() {
    let project = ComposeProject::new(&[
        (
            "sub/web.yaml",
            "name: ${NAME:-infile}\nservices: { web: { image: 'example:${COMPOSE_PROJECT_NAME}-${WHERE}' } }\n",
        ),
        (".env", "COMPOSE_FILE=sub/web.yaml\nWHERE=cwd\n"),
        ("sub/.env", "WHERE=sub\n"),
    ]);
    let image = |args: &[&str], env: &[(&str, &str)]| {
        project.config(args, env).0["services"]["web"]["image"].clone()
    };
    assert_eq!(image(&[], &[]), "example:infile-cwd");
    assert_eq!(image(&[], &[("NAME", "named")]), "example:named-cwd");
    assert_eq!(
        image(&[], &[("COMPOSE_PROJECT_NAME", "shell")]),
        "example:shell-cwd"
    );
    assert_eq!(
        image(&["-p", "flag"], &[("COMPOSE_PROJECT_NAME", "shell")]),
        "example:flag-cwd"
    );
    assert_eq!(image(&["-f", "sub/web.yaml"], &[]), "example:infile-sub");
    let (config, _) = project.config(&[], &[("COMPOSE_PROJECT_NAME", "shell")]);
    assert_eq!(config["name"], "shell");
    project.write("sub/.env", "WHERE=sub\nCOMPOSE_PROJECT_NAME=dotenv\n");
    assert_eq!(image(&["-f", "sub/web.yaml"], &[]), "example:dotenv-sub");

    let stderr = project.error(&["config"], &[("COMPOSE_FILE", "gone.yaml")]);
    assert!(stderr.contains("open gone.yaml"), "{stderr}");
    // A list, in the order of its entries. Its first file sets the folder.
    project.write(
        "b.yaml",
        "services: { web: { image: 'second:${WHERE}', build: . } }\n",
    );
    for (list, separator) in [("sub/web.yaml:b.yaml", ""), ("sub/web.yaml,b.yaml", ",")] {
        let env = [
            ("COMPOSE_FILE", list),
            ("COMPOSE_PATH_SEPARATOR", separator),
        ];
        assert_eq!(image(&[], &env), "second:cwd");
    }
    for list in ["sub/web.yaml:gone.yaml", "sub/web.yaml:"] {
        project.error(&["config"], &[("COMPOSE_FILE", list)]);
    }
    // A file whose name has the separator still counts as one file.
    project.write("b:c.yaml", "services: { web: { image: colon } }\n");
    assert_eq!(image(&[], &[("COMPOSE_FILE", "b:c.yaml")]), "colon");
}

#[test]
fn compose_merges_several_files() {
    let project = ComposeProject::new(&[
        (
            "sub/base.yaml",
            r#"name: first
x-common: &common { read_only: true }
services:
  web:
    <<: *common
    image: "base:$V"
    build: ./web
    command: [run, base]
    env_file: base.env
    environment: { A: 1, B: base }
    ports: ["80:80"]
    volumes: ["data:/data", "./conf:/conf"]
    depends_on: [db]
    healthcheck: { test: [CMD, base], retries: 3 }
  db: { image: db }
volumes: { data: }
"#,
        ),
        ("sub/base.env", "FROM_FILE=base\n"),
        ("sub/.env", "V=sub\n"),
        (".env", "V=cwd\n"),
        (
            "other/over.yaml",
            r#"name: second-$V
x-common: &common { user: "$V" }
services:
  web:
    <<: *common
    build: { dockerfile: Other }
    command: serve
    environment: ["B=over", "C=3"]
    ports: ["80:80", "81:81"]
    volumes: ["./other:/conf"]
    depends_on: { db: { condition: service_healthy } }
    healthcheck: { test: over }
"#,
        ),
        (
            "last.yaml",
            "services:\n  web:\n    ports: !override ['9:9']\n    healthcheck: !reset null\n  extra: { image: extra }\n",
        ),
    ]);
    let files = ["-f", "sub/base.yaml", "-f", "other/over.yaml"];
    let (config, stderr) = project.config(&files, &[]);
    assert_eq!(stderr, "");
    assert_eq!(config["name"], "second-sub");
    let web = &config["services"]["web"];
    assert_eq!(web["image"], "base:sub");
    assert_eq!(web["read_only"], true);
    assert_eq!(web["user"], "sub");
    assert_eq!(
        web["build"],
        json!({"context": project.dir().join("sub/web"), "dockerfile": "Other"})
    );
    assert_eq!(web["command"], json!(["serve"]));
    assert_eq!(
        web["environment"],
        json!({"A": "1", "B": "over", "C": "3", "FROM_FILE": "base"})
    );
    assert_eq!(
        web["ports"],
        json!([{"mode": "ingress", "target": 80, "published": "80", "protocol": "tcp"}, {"mode": "ingress", "target": 81, "published": "81", "protocol": "tcp"}])
    );
    assert_eq!(
        web["volumes"],
        json!([
{"type": "volume", "source": "data", "target": "/data", "volume": {}},
{"type": "bind", "source": project.dir().join("sub/other"), "target": "/conf", "bind": {}}])
    );
    assert_eq!(web["depends_on"]["db"]["condition"], "service_healthy");
    assert_eq!(
        web["healthcheck"],
        json!({"test": ["CMD-SHELL", "over"], "retries": 3})
    );

    let (config, _) = project.config(&[&files[..], &["--file=last.yaml"]].concat(), &[]);
    let web = &config["services"]["web"];
    assert_eq!(
        web["ports"],
        json!([{"mode": "ingress", "target": 9, "published": "9", "protocol": "tcp"}])
    );
    assert!(web.get("healthcheck").is_none(), "{web}");
    assert_eq!(config["services"]["extra"]["image"], "extra");
}

#[test]
fn compose_errors_name_the_file_among_several() {
    let project = ComposeProject::new(&[
        (
            "a.yaml",
            "# a comment\nservices:\n  web:\n    image: example\n",
        ),
        ("empty.yaml", "# nothing yet\n"),
    ]);
    let files = ["-f", "a.yaml", "-f", "b.yaml", "config"];
    let error = |text: &str| {
        project.write("b.yaml", text);
        project.error(&files, &[])
    };
    for (text, messages) in [
        (
            "services:\n  web:\n    bogus: 1\n",
            ["unknown field `bogus`", "line 3"],
        ),
        (
            "services: { web: { user: '${GONE?}' } }",
            ["required variable GONE", ""],
        ),
        ("services: { web: { image: [", ["line", ""]),
        (
            "services: { web: [] }",
            ["cannot override services.web", ""],
        ),
        ("[]", ["cannot override", ""]),
    ] {
        let stderr = error(text);
        assert!(
            stderr.contains("/app/b.yaml: ")
                && messages.iter().all(|message| stderr.contains(message)),
            "{text}: {stderr}"
        );
    }
    project.write("b.yaml", "services: { web: { user: me } }");
    project.write("a.yaml", "services:\n  web:\n    bogus: 1\n");
    let stderr = project.error(&files, &[]);
    assert!(
        stderr.contains("/app/a.yaml: ") && stderr.contains("line 3"),
        "{stderr}"
    );
    let stderr = project.error(&["-f", "b.yaml", "-f", "gone.yaml", "config"], &[]);
    assert!(stderr.contains("open gone.yaml"), "{stderr}");
    project.write("b.yaml", "services: { web: { image: b } }");
    let (config, _) = project.config(&["-f", "b.yaml", "-f", "empty.yaml"], &[]);
    assert_eq!(config["services"]["web"]["image"], "b");
}

#[test]
fn compose_finds_the_default_files_and_their_override() {
    let service = |image: &str| format!("services: {{ web: {{ image: '{image}' }} }}\n");
    let project = ComposeProject::new(&[]);
    let image =
        |project: &ComposeProject| project.config(&[], &[]).0["services"]["web"]["image"].clone();
    // An override alone is no project.
    project.write("compose.override.yaml", &service("override:yaml"));
    let stderr = project.error(&["config"], &[]);
    assert!(stderr.contains("no Compose file found"), "{stderr}");
    // Each name that comes earlier in Docker's order wins.
    for name in [
        "docker-compose.yaml",
        "docker-compose.yml",
        "compose.yml",
        "compose.yaml",
    ] {
        project.write(name, &service(name));
        fs::remove_file(project.dir().join("compose.override.yaml")).unwrap();
        assert_eq!(image(&project), name);
        project.write("compose.override.yaml", &service("override:yaml"));
        assert_eq!(image(&project), "override:yaml");
    }
    project.write("compose.override.yml", &service("override:$V"));
    let (config, stderr) = project.config(&[], &[("V", "yml")]);
    assert_eq!(config["services"]["web"]["image"], "override:yml");
    assert!(
        stderr.contains("compose.override.yaml") && stderr.contains("docker-compose.yml"),
        "{stderr}"
    );
    // Named files come without the override.
    let (config, _) = project.config(&["-f", "compose.yaml"], &[]);
    assert_eq!(config["services"]["web"]["image"], "compose.yaml");
    // A folder inside the project finds it too, and its .env comes first.
    let nested = ComposeProject {
        root: tempfile::tempdir_in(project.dir()).unwrap(),
    };
    nested.write(".env", "V=here\n");
    let (config, _) = nested.config(&[], &[]);
    assert_eq!(config["services"]["web"]["image"], "override:here");
    assert_eq!(config["name"], "app");
}

#[test]
fn compose_service_env_files_fill_the_environment() {
    let project = ComposeProject::new(&[
        (
            "compose.yaml",
            "services:\n  web:\n    image: example\n    env_file:\n      - one.env\n      - path: ${DIR}/two.env\n      - { path: gone.env, required: false }\n    environment:\n      B: inline\n      FROM_DOTENV:\n      FROM_SHELL:\n      UNSET:\n",
        ),
        (".env", "DIR=conf\nFROM_DOTENV=dotenv\nFROM_SHELL=dotenv\n"),
        (
            "one.env",
            "A=1\nB=file\nC=${A}$DIR\nUNSET=file\nQUOTED=\"a b\" # note\nFROM_SHELL\n",
        ),
        ("conf/two.env", "A=2\nD=$C\n"),
    ]);
    let (config, stderr) = project.config(&[], &[("FROM_SHELL", "shell")]);
    assert_eq!(stderr, "");
    let web = &config["services"]["web"];
    assert_eq!(
        web["environment"],
        json!({"A": "2", "B": "inline", "C": "1conf", "D": "1conf", "QUOTED": "a b",
            "FROM_DOTENV": "dotenv", "FROM_SHELL": "shell", "UNSET": null})
    );
    assert!(web.get("env_file").is_none(), "{web}");

    project.write(
        "compose.yaml",
        "services:\n  web:\n    image: example\n    env_file: gone.env\n",
    );
    let stderr = project.error(&["config"], &[]);
    assert!(
        stderr.contains("env file ") && stderr.contains("/app/gone.env not found"),
        "{stderr}"
    );
    // Only commands that need the values read the files.
    output(project.run(&["ps"], &[]));
}

#[test]
fn compose_checks_dependency_conditions() {
    let project = ComposeProject::new(&[]);
    let write = |options: &str| {
        project.write(
            "compose.yaml",
            &format!("services:\n  web:\n    image: example\n    depends_on: {{ db: {options} }}\n  db: {{ image: example }}\n"),
        );
    };
    for (options, expected) in [
        (
            "{ condition: service_healthy }",
            json!({"condition": "service_healthy", "required": true}),
        ),
        (
            "{ condition: service_completed_successfully, required: false, restart: false }",
            json!({"condition": "service_completed_successfully", "required": false}),
        ),
        (
            "{}",
            json!({"condition": "service_started", "required": true}),
        ),
        (
            "",
            json!({"condition": "service_started", "required": true}),
        ),
    ] {
        write(options);
        let (config, _) = project.config(&[], &[]);
        assert_eq!(
            config["services"]["web"]["depends_on"]["db"], expected,
            "{options}"
        );
    }
    for (options, message) in [
        (
            "{ condition: healthy }",
            "service web: unsupported dependency condition for db: healthy (use service_started, service_healthy or service_completed_successfully)",
        ),
        (
            "{ condition: service_started, restart: true }",
            "service web: depends_on db: restart: true is not supported",
        ),
    ] {
        write(options);
        let stderr = project.error(&["config"], &[]);
        assert!(stderr.contains(message), "{options}: {stderr}");
    }
}

#[test]
fn compose_profiles_select_services() {
    let project = ComposeProject::new(&[(
        "compose.yaml",
        "services:\n  web: { image: example }\n  db: { image: example, profiles: [data, \"${EXTRA:-all}\"] }\n  tool: { image: example, profiles: [tools] }\n",
    )]);
    let services = |args: &[&str], env: &[(&str, &str)]| {
        let (config, _) = project.config(args, env);
        let services = config["services"].as_object().unwrap();
        services.keys().cloned().collect::<Vec<_>>().join(" ")
    };
    assert_eq!(services(&[], &[]), "web");
    assert_eq!(services(&["--profile", "data"], &[]), "db web");
    assert_eq!(
        services(&["--profile", "data", "--profile", "tools"], &[]),
        "db tool web"
    );
    assert_eq!(services(&["--profile", "*"], &[]), "db tool web");
    assert_eq!(services(&["--profile", "unknown"], &[]), "web");
    assert_eq!(
        services(&["--profile", "mine"], &[("EXTRA", "mine")]),
        "db web"
    );
    assert_eq!(
        services(&[], &[("COMPOSE_PROFILES", "data, tools")]),
        "db tool web"
    );
    assert_eq!(services(&[], &[("COMPOSE_PROFILES", "*")]), "db tool web");
    // The option replaces the variable.
    assert_eq!(
        services(&["--profile", "tools"], &[("COMPOSE_PROFILES", "data")]),
        "tool web"
    );
    project.write(".env", "COMPOSE_PROFILES=tools\n");
    assert_eq!(services(&[], &[]), "tool web");
    let (config, _) = project.config(&[], &[]);
    assert_eq!(config["services"]["tool"]["profiles"], json!(["tools"]));
    project.write(".env", "");

    // An active service can't need an inactive one, unless it is optional.
    let write = |options: &str| {
        project.write(
            "compose.yaml",
            &format!("services:\n  web: {{ image: example, depends_on: {options} }}\n  db: {{ image: example, profiles: [data], env_file: gone.env }}\n"),
        );
    };
    let undefined = "service \"web\" depends on undefined service \"db\": invalid compose project";
    write("[db]");
    for args in [&["config"][..], &["up", "-d", "web"], &["up", "-d", "db"]] {
        let stderr = project.error(args, &[]);
        assert!(stderr.contains(undefined), "{args:?}: {stderr}");
    }
    write("{ db: { condition: service_healthy, required: false } }");
    assert_eq!(services(&[], &[]), "web");
    // Optional or not, a dependency must exist somewhere in the file.
    write("{ nope: { condition: service_started, required: false } }");
    let stderr = project.error(&["config"], &[]);
    assert!(
        stderr.contains("service \"web\" depends on undefined service \"nope\""),
        "{stderr}"
    );
    // Without an active service there is nothing to start.
    project.write(
        "compose.yaml",
        "services: { db: { image: example, profiles: [data] } }\n",
    );
    assert_eq!(services(&[], &[]), "");
    let stderr = project.error(&["up", "-d"], &[]);
    assert!(stderr.contains("no service selected"), "{stderr}");
    // Nothing is pulled either; `example` could not be.
    assert_eq!(output(project.run(&["pull"], &[])), "");
}

#[test]
fn rm_succeeds_while_another_command_writes_into_the_container_folder() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("store");
    scratch_image(root.path(), &home);
    let names: Vec<String> = (0..10).map(|n| format!("c{n}")).collect();
    let folders: Vec<_> = names
        .iter()
        .map(|name| {
            output(cli(&home, &["create", "--name", name, "limits"]));
            home.join("containers").join(name)
        })
        .collect();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        // `stop` leaves this mark, for example, without waiting for `rm`.
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                for folder in &folders {
                    let _ = fs::write(folder.join("stopped-by-user"), "");
                }
            }
        });
        let results: Vec<_> = names.iter().map(|name| cli(&home, &["rm", name])).collect();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        for result in results {
            output(result);
        }
    });
    assert!(folders.iter().all(|folder| !folder.exists()));
    let left: Vec<_> = fs::read_dir(&home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(".removed"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn compose_merges_yaml_anchors_and_ignores_extension_fields() {
    let project = ComposeProject::new(&[
        (
            "compose.yaml",
            r#"x-base: &base
  image: example:${TAG}
  pids_limit: ${LIMIT}
  environment: &env { FROM: base, x-kept: "1" }
  x-note: { any: [thing] }
x-more: &more { working_dir: /more, read_only: true }
x-app: &app
  <<: *base
  read_only: false
services:
  web:
    <<: [*app, *more]
    x-owner: team
    environment: { <<: *env, FROM: web }
    env_file: [{ path: web.env, x-e: 1 }]
    build: { context: ., x-b: 1 }
    healthcheck: { test: probe, x-h: 1 }
    networks: { front: { aliases: [w], x-n: 1 } }
    depends_on: { x-db: { condition: service_started, x-d: 1 } }
  x-db: { image: db }
networks: { front: { x-net: 1 } }
volumes: { data: { x-v: 1 } }
"#,
        ),
        ("web.env", ""),
    ]);
    let (config, stderr) = project.config(&[], &[("TAG", "1"), ("LIMIT", "50")]);
    assert_eq!(stderr, "");
    let web = &config["services"]["web"];
    assert_eq!(web["image"], "example:1");
    assert_eq!(web["pids_limit"], 50);
    // Own keys win, then the merged mappings in their order.
    assert_eq!(web["working_dir"], "/more");
    assert_ne!(web["read_only"], true);
    // Only fields are extensions, not names that a user chooses.
    assert_eq!(web["environment"], json!({"FROM": "web", "x-kept": "1"}));
    assert_eq!(config["services"]["x-db"]["image"], "db");
    assert!(web["depends_on"]["x-db"].is_object());
    assert_eq!(web["networks"]["front"], json!({"aliases": ["w"]}));

    for (text, message) in [
        (
            "services: { web: { image: a, xtra: 1 } }",
            "unknown field `xtra`",
        ),
        (
            "services: { web: { <<: text, image: a } }",
            "services.web: << needs a mapping or a list of mappings",
        ),
    ] {
        project.write("compose.yaml", text);
        let stderr = project.error(&["config"], &[]);
        assert!(stderr.contains(message), "{stderr}");
    }
}

/// A store with a tiny image, `init:1`, whose command is `/app/run now`.
fn init_store(root: &std::path::Path) -> std::path::PathBuf {
    let home = root.join("store");
    let context = root.join("context");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("run"), "fixture").unwrap();
    fs::write(
        context.join("Dockerfile"),
        "FROM scratch\nCOPY run /app/run\nENTRYPOINT [\"/app/run\"]\nCMD [\"now\"]\n",
    )
    .unwrap();
    output(cli(
        &home,
        &["build", "-t", "init:1", context.to_str().unwrap()],
    ));
    home
}

fn init_mounts(spec: &Value) -> Vec<Value> {
    spec["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|mount| mount["destination"] == "/sbin/docker-init")
        .cloned()
        .collect()
}

#[test]
fn init_wraps_the_command_and_mounts_bocker_as_docker_init() {
    let root = tempfile::tempdir().unwrap();
    let home = init_store(root.path());
    for (name, flag) in [("plain", None), ("off", Some("--init=false"))] {
        let mut args = vec!["create", "--name", name];
        args.extend(flag);
        args.push("init:1");
        output(cli(&home, &args));
        let spec = spec(&home, name);
        assert_eq!(spec["process"]["args"], json!(["/app/run", "now"]));
        assert_eq!(init_mounts(&spec), Vec::<Value>::new());
    }
    for (name, flag) in [("on", "--init"), ("explicit", "--init=true")] {
        output(cli(&home, &["create", "--name", name, flag, "init:1"]));
        let spec = spec(&home, name);
        assert_eq!(
            spec["process"]["args"],
            json!(["/sbin/docker-init", "--", "/app/run", "now"])
        );
        let binary = fs::canonicalize(env!("CARGO_BIN_EXE_bocker")).unwrap();
        assert_eq!(
            init_mounts(&spec),
            [
                json!({"destination": "/sbin/docker-init", "type": "bind", "source": binary,
                "options": ["bind", "ro", "nosuid", "nodev"]})
            ]
        );
    }
    // The user's command is what is shown and committed.
    let commands = output(cli(
        &home,
        &[
            "ps",
            "-a",
            "--no-trunc",
            "--filter",
            "name=^on$",
            "--format",
            "{{.Command}}",
        ],
    ));
    assert_eq!(commands.trim(), "\"/app/run now\"");
    output(cli(&home, &["commit", "on", "kept:1"]));
    let config = image_config(&home, "kept:1");
    assert_eq!(config["Entrypoint"], json!(["/app/run"]));
    assert_eq!(config["Cmd"], json!(["now"]));
}

#[test]
fn init_binary_comes_from_the_environment_and_must_be_usable() {
    let root = tempfile::tempdir().unwrap();
    let home = init_store(root.path());
    let create = |binary: &std::path::Path, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bocker"))
            .env("BOCKER_HOME", &home)
            .env("BOCKER_INIT_BINARY_PATH", binary)
            .args([&["create", "--init"], extra, &["init:1"]].concat())
            .output()
            .unwrap()
    };
    let stderr = |result: &Output| String::from_utf8_lossy(&result.stderr).into_owned();

    // A script or a static binary runs in any image; a dynamic one may not.
    let script = root.path().join("tini");
    fs::write(&script, "#!/bin/sh\n").unwrap();
    let created = create(&script, &["--name", "script"]);
    assert_eq!(stderr(&created), "");
    assert_eq!(
        init_mounts(&spec(&home, "script"))[0]["source"],
        json!(script)
    );
    let dynamic = std::path::Path::new("/usr/bin/python3")
        .canonicalize()
        .unwrap();
    let created = create(&dynamic, &["--name", "dynamic"]);
    assert!(created.status.success());
    assert!(
        stderr(&created).contains("is dynamically linked")
            && stderr(&created).contains("BOCKER_INIT_BINARY_PATH"),
        "{}",
        stderr(&created)
    );

    let missing = create(&root.path().join("nowhere"), &["--name", "missing"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        stderr(&missing).contains("init binary"),
        "{}",
        stderr(&missing)
    );
    assert!(!home.join("containers/missing").exists());

    // A mount of the user's at the same place would run as the init.
    let bind = format!("{}:/sbin/docker-init", script.display());
    let clash = create(&script, &["--name", "clash", "-v", &bind]);
    assert_eq!(clash.status.code(), Some(1));
    assert!(
        stderr(&clash).contains("--init") && stderr(&clash).contains("/sbin/docker-init"),
        "{}",
        stderr(&clash)
    );
    assert!(!home.join("containers/clash").exists());
}

/// Bocker's binary under the name that makes it a container's init.
fn docker_init(root: &std::path::Path) -> std::path::PathBuf {
    let path = root.join("docker-init");
    if !path.exists() {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_bocker"), &path).unwrap();
    }
    path
}

#[test]
fn init_returns_the_workloads_status_and_reports_commands_it_cannot_run() {
    let root = tempfile::tempdir().unwrap();
    let init = docker_init(root.path());
    let run = |args: &[&str]| {
        Command::new(&init)
            .args(args)
            // A container's environment must not make it a Bocker client.
            .env("BOCKER_HOST", "unix:///nowhere.sock")
            .output()
            .unwrap()
    };
    let done = run(&["--", "sh", "-c", "echo out; echo err >&2; exit 7"]);
    assert_eq!(done.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&done.stdout), "out\n");
    assert_eq!(String::from_utf8_lossy(&done.stderr), "err\n");
    assert_eq!(
        run(&["--", "sh", "-c", "kill -9 $$"]).status.code(),
        Some(137)
    );

    let missing = run(&["--", "/no/such/program"]);
    assert_eq!(missing.status.code(), Some(127));
    assert_eq!(
        String::from_utf8_lossy(&missing.stderr),
        "docker-init: exec /no/such/program: No such file or directory\n"
    );
    let plain = root.path().join("plain");
    fs::write(&plain, "not a program").unwrap();
    let refused = run(&["--", plain.to_str().unwrap()]);
    assert_eq!(refused.status.code(), Some(126));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("Permission denied"));
    let empty = run(&["--"]);
    assert_eq!(empty.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("no command"));
}

#[test]
fn init_forwards_signals_and_leaves_the_workload_default_ones() {
    let root = tempfile::tempdir().unwrap();
    let init = docker_init(root.path());
    let script = "trap 'echo got term; exit 5' TERM; trap 'echo got usr1' USR1; echo ready; \
                  while :; do sleep 0.05; done";
    let mut child = Command::new(&init)
        .args(["--", "sh", "-c", script])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
    let mut line = || lines.next().unwrap().unwrap();
    assert_eq!(line(), "ready");
    unsafe { libc::kill(child.id() as i32, libc::SIGUSR1) };
    assert_eq!(line(), "got usr1");
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    assert_eq!(line(), "got term");
    assert_eq!(child.wait().unwrap().code(), Some(5));

    // Nothing blocked or ignored is left over from the init, and the
    // workload leads its own process group. The workload reads its own state:
    // a shell blocks every signal for a moment whenever it starts a program.
    let status = Command::new("sh")
        // Ignored signals outlive the start of a program, so the workload
        // would also ignore those that the caller of the init ignores.
        .args(["-c", "trap '' HUP INT USR2; exec \"$0\" \"$@\""])
        .arg(&init)
        .args(["--", "cat", "/proc/self/status", "/proc/self/stat"])
        .output()
        .unwrap();
    let text = String::from_utf8(status.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"SigBlk:\t0000000000000000"), "{text}");
    assert!(lines.contains(&"SigIgn:\t0000000000000000"), "{text}");
    let stat: Vec<&str> = lines.last().unwrap().split(' ').collect();
    assert_eq!(stat[0], stat[4], "{text}");
}

#[test]
fn init_reaps_orphans_and_gives_the_workload_the_terminal() {
    let root = tempfile::tempdir().unwrap();
    let init = docker_init(root.path());
    // As PID 1 of a namespace, it inherits the orphan that the inner shell
    // leaves; an unreaped one would stay in state Z.
    let script = "sh -c 'sleep 0.1 & echo $! > \"$0\"' \"$0\"; sleep 0.5; \
                  test -e /proc/$(cat \"$0\") && echo zombie || echo reaped; readlink /proc/1/exe";
    let result = Command::new("unshare")
        .args(["--user", "--pid", "--fork", "--mount-proc"])
        .arg(&init)
        .args(["--", "sh", "-c", script])
        .arg(root.path().join("orphan"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&result.stdout).into_owned();
    assert!(
        text.starts_with("reaped\n") && text.contains("bocker"),
        "{text}{}",
        String::from_utf8_lossy(&result.stderr)
    );

    // On a terminal the workload is the foreground group, so it can read.
    let reader = "import os,pty,sys\n\
        pid, fd = pty.fork()\n\
        if pid == 0: os.execv(sys.argv[1], [sys.argv[1], '--', 'sh', '-c', 'read line; echo \"got $line\"'])\n\
        os.write(fd, b'hello\\n')\n\
        text = b''\n\
        while True:\n\
        \x20   try: chunk = os.read(fd, 1000)\n\
        \x20   except OSError: break\n\
        \x20   if not chunk: break\n\
        \x20   text += chunk\n\
        sys.stdout.write(text.decode())\n\
        sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))\n";
    let result = Command::new("timeout")
        .args(["20", "python3", "-c", reader])
        .arg(&init)
        .output()
        .unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("got hello"),
        "{result:?}"
    );
}

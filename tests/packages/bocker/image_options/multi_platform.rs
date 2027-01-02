//! Images with several platforms under one name: `images --tree`, `pull`,
//! `push`, `save`, `load`, `rmi` and `image prune`.

use std::{collections::BTreeMap, path::Path};

use sha2::{Digest, Sha256};

use super::*;

pub(super) const INDEX: &str = "application/vnd.oci.image.index.v1+json";
const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
pub(super) const HOST: &str = match std::env::consts::ARCH.as_bytes() {
    b"aarch64" => "linux/arm64",
    _ => "linux/amd64",
};
pub(super) const OTHER: &str = match std::env::consts::ARCH.as_bytes() {
    b"aarch64" => "linux/amd64",
    _ => "linux/arm64",
};

pub(super) type Files = BTreeMap<String, Vec<u8>>;

pub(super) fn read_archive(path: &Path) -> Files {
    let mut archive = tar::Archive::new(fs::File::open(path).unwrap());
    let entries = archive.entries().unwrap().map(|entry| {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().to_str().unwrap().to_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        (name, bytes)
    });
    entries.collect()
}

fn write_archive(path: &Path, files: &Files) {
    let mut tar = tar::Builder::new(fs::File::create(path).unwrap());
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, &bytes[..]).unwrap();
    }
    tar.finish().unwrap();
}

/// Adds a blob, and returns its descriptor.
fn blob(files: &mut Files, media_type: &str, bytes: Vec<u8>) -> Value {
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let size = bytes.len();
    files.insert(format!("blobs/sha256/{digest}"), bytes);
    json!({"mediaType": media_type, "digest": format!("sha256:{digest}"), "size": size})
}

fn json_of(files: &Files, name: &str) -> Value {
    serde_json::from_slice(&files[name]).unwrap()
}

fn blob_of<'a>(files: &'a Files, digest: &Value) -> Option<&'a Vec<u8>> {
    files.get(&format!("blobs/sha256/{}", &digest.as_str().unwrap()[7..]))
}

fn platform_of(name: &str) -> Value {
    let (os, architecture) = name.split_once('/').unwrap();
    json!({"os": os, "architecture": architecture})
}

/// An archive `app:1` with an image for this computer and one for another,
/// each with an attestation, and the digests in it.
pub(super) struct Multi {
    pub(super) archive: String,
    pub(super) files: Files,
    pub(super) index: String,
    /// The manifests and the image IDs, for this computer first.
    pub(super) manifests: [String; 2],
    pub(super) ids: [String; 2],
}

impl Scene {
    pub(super) fn multi(&self) -> Multi {
        let mut files = Files::new();
        let mut entries = Vec::new();
        let mut ids = Vec::new();
        for (platform, size) in [(HOST, 1_000_000), (OTHER, 2_000_000)] {
            ids.push(self.image("maker", "part", platform, size));
            let saved = self.path("part.tar");
            let save = ["save", "--format=oci", "-o", saved.to_str().unwrap()];
            self.ok("maker", &[&save[..], &["part"]].concat());
            let part = read_archive(&saved);
            let mut entry = json_of(&part, "index.json")["manifests"][0].clone();
            entry.as_object_mut().unwrap().remove("annotations");
            entry["platform"] = platform_of(platform);
            entries.push(entry);
            files.extend(part);
        }
        let manifests = [0, 1].map(|at| entries[at]["digest"].as_str().unwrap().to_owned());
        for subject in &manifests {
            let statement = format!("{{\"subject\":\"{subject}\"}}").into_bytes();
            let layer = blob(&mut files, "application/vnd.in-toto+json", statement);
            let config = json!({"os": "unknown", "architecture": "unknown", "rootfs": {
                "type": "layers", "diff_ids": [layer["digest"]]}});
            let config = serde_json::to_vec(&config).unwrap();
            let kind = "application/vnd.oci.image.config.v1+json";
            let config = blob(&mut files, kind, config);
            let manifest = json!({"schemaVersion": 2, "mediaType": MANIFEST,
                "config": config, "layers": [layer]});
            let manifest = serde_json::to_vec(&manifest).unwrap();
            let mut entry = blob(&mut files, MANIFEST, manifest);
            entry["platform"] = platform_of("unknown/unknown");
            entry["annotations"] = json!({
                "vnd.docker.reference.type": "attestation-manifest",
                "vnd.docker.reference.digest": subject,
            });
            entries.push(entry);
        }
        // With spaces, so that only the original bytes have the digest.
        let index = json!({"schemaVersion": 2, "mediaType": INDEX, "manifests": entries});
        let index = serde_json::to_vec_pretty(&index).unwrap();
        let mut entry = blob(&mut files, INDEX, index);
        let index = entry["digest"].as_str().unwrap().to_owned();
        entry["annotations"] = json!({
            "io.containerd.image.name": "docker.io/library/app:1",
            "org.opencontainers.image.ref.name": "1",
        });
        let top = json!({"schemaVersion": 2, "mediaType": INDEX, "manifests": [entry]});
        files.insert("index.json".into(), serde_json::to_vec(&top).unwrap());
        let archive = self.path("multi.tar");
        write_archive(&archive, &files);
        Multi {
            archive: archive.to_str().unwrap().to_owned(),
            files,
            index,
            manifests,
            ids: ids.try_into().unwrap(),
        }
    }

    /// The image ID that a name stands for, for a platform if that is given.
    pub(super) fn id(&self, store: &str, name: &str, platform: Option<&str>) -> String {
        let platform = platform.map(|platform| format!("--platform={platform}"));
        let mut args = vec!["image", "inspect", "-f", "{{.Id}}"];
        args.extend(platform.as_deref());
        args.push(name);
        self.ok(store, &args).trim().to_owned()
    }

    /// The names and cells of `images --tree`, without the gaps.
    fn tree(&self, store: &str, args: &[&str]) -> Vec<Vec<String>> {
        let text = self.ok(store, &[&["images", "--tree"], args].concat());
        let lines = text.lines().skip(1);
        lines
            .map(|line| line.split_whitespace().map(str::to_owned).collect())
            .collect()
    }

    /// The names of the files in a directory of a store.
    fn stored(&self, store: &str, directory: &str) -> usize {
        fs::read_dir(self.path(store).join(directory))
            .unwrap()
            .count()
    }
}

pub(super) fn short(digest: &str) -> &str {
    &digest[7..19]
}

#[test]
fn load_keeps_every_platform_under_one_name() {
    let scene = Scene::new();
    let multi = scene.multi();
    let load = ["load", "-i", &multi.archive];
    assert_eq!(scene.ok("store", &load), "Loaded image: app:1\n");
    let [host, other] = &multi.ids;
    assert_eq!(&scene.id("store", "app:1", None), host);
    assert_eq!(&scene.id("store", "app:1", Some(HOST)), host);
    assert_eq!(&scene.id("store", "app:1", Some(OTHER)), other);
    // Digests of the index and of a manifest are names, too.
    assert_eq!(&scene.id("store", &multi.index, None), host);
    assert_eq!(&scene.id("store", short(&multi.manifests[1]), None), other);

    // One row, with the sizes of all platforms.
    let rows = scene.ok("store", &["images", "-a", "--format={{.Tag}} {{.Size}}"]);
    assert_eq!(rows, "1 3MB\n");
    assert_eq!(scene.ok("store", &["images", "-aq"]).lines().count(), 1);
    let table = scene.ok("store", &["images"]);
    assert_eq!(table.lines().count(), 2, "{table}");
    assert!(table.contains("  3MB  "), "{table}");

    // Bocker finds the other platform, and can't run it.
    let create = ["create", "--pull=never", "--name=box", "--platform", OTHER];
    let create = [&create[..], &["app:1", "/file"]].concat();
    scene.refused("store", &create, "this host can run only");

    // A chosen platform comes alone.
    let platform = ["--platform", OTHER];
    scene.ok("one", &[&load[..], &platform].concat());
    assert_eq!(&scene.id("one", "app:1", None), other);
    let missing = ["--platform", "linux/s390x"];
    scene.refused("none", &[&load[..], &missing].concat(), "linux/s390x");
    // Every one of several has to be there.
    let list = format!("{HOST},linux/s390x");
    scene.refused(
        "none",
        &[&load[..], &["--platform", &list]].concat(),
        "linux/s390x",
    );
    assert_eq!(scene.ok("none", &["images", "-aq"]), "");
    let both = format!("{HOST},{OTHER}");
    scene.ok("both", &[&load[..], &["--platform", &both]].concat());
    assert_eq!(&scene.id("both", "app:1", Some(OTHER)), other);
}

#[test]
fn images_shows_the_platforms_as_a_tree() {
    let scene = Scene::new();
    let multi = scene.multi();
    let heading = "IMAGE   ID             DISK USAGE   CONTENT SIZE   EXTRA\n";
    assert_eq!(scene.ok("store", &["images", "--tree"]), heading);
    scene.ok("store", &["load", "-i", &multi.archive]);
    scene.ok("store", &["tag", "app:1", "app:latest"]);
    let plain = scene.image("store", "zed:1", "linux/arm64/v8", 10);
    scene.ok("store", &["create", "--name=box", "app:1", "/file"]);
    let text = scene.ok("store", &["images", "--tree"]);
    let lines: Vec<&str> = text.lines().collect();
    let [host, other] = multi.manifests.each_ref().map(|digest| short(digest));
    // The names of an image come first, and the last one has its cells.
    assert_eq!(lines.len(), 9, "{text}");
    assert!(lines[1].starts_with("app:1  "), "{text}");
    assert_eq!(lines[1].trim_end(), "app:1");
    let row = |line: &str, name: &str, id: &str, used: bool| {
        let cells: Vec<&str> = line.split_whitespace().collect();
        let (name, count) = (name.split(' ').collect::<Vec<_>>(), 3 + usize::from(used));
        assert_eq!(cells[..name.len()], name[..], "{text}");
        assert_eq!(cells[name.len()], id, "{text}");
        assert_eq!(cells.len(), name.len() + count, "{text}");
        cells[name.len() + 1].to_owned()
    };
    assert_eq!(
        row(lines[2], "app:latest", short(&multi.ids[0]), true),
        "3MB"
    );
    assert_eq!(row(lines[3], &format!("├─ {HOST}"), host, true), "1MB");
    assert_eq!(row(lines[4], &format!("└─ {OTHER}"), other, false), "2MB");
    assert_eq!(lines[5], "");
    row(lines[6], "zed:1", short(&plain), false);
    row(lines[7], "└─ linux/arm64/v8", short(&plain), false);

    let one = scene.tree("store", &["zed"]);
    assert_eq!(one.len(), 3);
    assert_eq!(one[0][0], "zed:1");
    assert_eq!(scene.tree("store", &["-f", "reference=app:l*"]).len(), 4);
    for (option, name) in [
        ("-q", "--quiet"),
        ("--no-trunc", "--no-trunc"),
        ("--digests", "--show-digest"),
        ("--format=json", "--format"),
    ] {
        let refusal = format!("{name} is not yet supported with --tree");
        scene.refused("store", &["images", "--tree", option], &refusal);
    }
}

#[test]
fn push_sends_the_whole_image_and_pull_adds_platforms_to_it() {
    let scene = Scene::new();
    let multi = scene.multi();
    let registry = scene.registry(&["source", "target"]);
    let app = format!("{}/team/app:1", registry.host);
    let [host, other] = &multi.ids;
    scene.ok("source", &["load", "-i", &multi.archive]);
    scene.ok("source", &["tag", "app:1", &app]);
    // The index that arrives is the one that was loaded.
    assert_eq!(
        scene.ok("source", &[&PUSH[..], &[&app]].concat()),
        format!("Pushed {app} ({})\n", multi.index)
    );

    let pull = |store: &str, platform: &[&str]| {
        scene.ok(store, &[&PULL[..], platform, &[&app]].concat());
    };
    pull("target", &["--platform", OTHER]);
    assert_eq!(&scene.id("target", &app, None), other);
    let cells = |rows: &[Vec<String>], at: usize| rows[at][2..4].to_vec();
    let rows = scene.tree("target", &[]);
    assert_eq!(cells(&rows, 1), [short(&multi.manifests[0]), "0B"]);
    pull("target", &[]);
    assert_eq!(&scene.id("target", &app, None), host);
    assert_eq!(&scene.id("target", &app, Some(OTHER)), other);
    let rows = scene.tree("target", &["-a"]);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(cells(&rows, 1), [short(&multi.manifests[0]), "1MB"]);
    assert_eq!(cells(&rows, 2), [short(&multi.manifests[1]), "2MB"]);
    // Each came with its attestation, so the image is whole again.
    let saved = scene.path("saved.tar");
    let to = ["save", "-o", saved.to_str().unwrap()];
    scene.ok("target", &[&to[..], &[&app]].concat());
    let saved = read_archive(&saved);
    let mut blobs = multi.files.keys().filter(|name| name.starts_with("blobs/"));
    assert!(blobs.all(|name| saved.contains_key(name)));
}

#[test]
fn push_says_when_it_sends_only_one_platform() {
    let scene = Scene::new();
    let multi = scene.multi();
    let registry = scene.registry(&["part", "source"]);
    let push = |store: &str, args: &[&str], name: &str| {
        scene.ok(store, &[&PUSH[..], args, &[name]].concat())
    };
    scene.ok("part", &["load", "-i", &multi.archive, "--platform", OTHER]);
    let partial = format!("{}/team/partial:1", registry.host);
    scene.ok("part", &["tag", "app:1", &partial]);
    let note = format!(
        "\n Info -> Not all multiplatform-content is present and only the available single-platform image was pushed\n         {} -> {}\n",
        multi.index, multi.manifests[1]
    );
    assert_eq!(
        push("part", &[], &partial),
        format!("Pushed {partial} ({})\n{note}", multi.manifests[1])
    );
    assert_eq!(
        push("part", &["-q"], &partial),
        format!("{partial}\n{note}")
    );

    scene.ok("source", &["load", "-i", &multi.archive]);
    let single = format!("{}/team/single:1", registry.host);
    scene.ok("source", &["tag", "app:1", &single]);
    let text = push("source", &["--platform", OTHER], &single);
    assert!(
        text.starts_with(
            "\n Info -> Using --platform pushes only the specified platform manifest of a multi-platform image index.\n"
        ),
        "{text}"
    );
    assert!(text.ends_with(&format!("Pushed {single} ({})\n", multi.manifests[1])));
    let refusal = format!("{single} was found but does not provide the specified platform");
    let missing = ["--platform", "linux/s390x", single.as_str()];
    scene.refused("source", &[&PUSH[..], &missing].concat(), &refusal);
}

#[test]
fn save_writes_the_original_index_or_the_chosen_platforms() {
    let scene = Scene::new();
    let multi = scene.multi();
    scene.ok("store", &["load", "-i", &multi.archive]);
    let output = scene.path("saved.tar");
    let save = |args: &[&str]| {
        let to = ["save", "-o", output.to_str().unwrap()];
        scene.ok("store", &[&to[..], args, &["app:1"]].concat());
        read_archive(&output)
    };
    for format in ["docker", "oci"] {
        let files = save(&["--format", format]);
        // Everything that was loaded, byte for byte.
        for (name, bytes) in &multi.files {
            if name.starts_with("blobs/") {
                assert!(files.get(name) == Some(bytes), "{format} {name}");
            }
        }
        let entries = json_of(&files, "index.json")["manifests"].clone();
        assert_eq!(entries.as_array().unwrap().len(), 1);
        assert_eq!(entries[0]["digest"], multi.index.as_str());
        assert_eq!(entries[0]["mediaType"], INDEX);
        assert_eq!(
            entries[0]["annotations"]["io.containerd.image.name"],
            "docker.io/library/app:1"
        );
        assert_eq!(files.contains_key("manifest.json"), format == "docker");
    }
    // The Docker manifest has this computer's image, for older programs.
    let manifest = json_of(&save(&[]), "manifest.json");
    assert_eq!(manifest.as_array().unwrap().len(), 1);
    assert_eq!(
        manifest[0]["Config"],
        format!("blobs/sha256/{}", &multi.ids[0][7..])
    );
    assert_eq!(manifest[0]["RepoTags"], json!(["app:1"]));
    scene.ok("copy", &["load", "-i", output.to_str().unwrap()]);
    assert_eq!(scene.id("copy", "app:1", Some(OTHER)), multi.ids[1]);

    // One platform is an image of its own.
    let files = save(&["--platform", OTHER]);
    let entry = &json_of(&files, "index.json")["manifests"][0];
    assert_eq!(entry["digest"], multi.manifests[1].as_str());
    assert!(!files.contains_key(&format!("blobs/sha256/{}", &multi.index[7..])));
    scene.ok("one", &["load", "-i", output.to_str().unwrap()]);
    assert_eq!(scene.id("one", "app:1", None), multi.ids[1]);

    // Several keep the index, and may be fewer than asked for.
    let files = save(&["--platform", &format!("{HOST},linux/s390x")]);
    let entry = &json_of(&files, "index.json")["manifests"][0];
    assert_eq!(entry["digest"], multi.index.as_str());
    assert!(blob_of(&files, &json!(multi.manifests[0])).is_some());
    assert!(blob_of(&files, &json!(multi.manifests[1])).is_none());
    scene.ok("some", &["load", "-i", output.to_str().unwrap()]);
    assert_eq!(scene.id("some", "app:1", None), multi.ids[0]);
    scene.refused(
        "store",
        &["save", "--platform=linux/s390x,linux/386", "app:1"],
        "app:1 was found but does not provide the specified platform (linux/s390x, linux/386)",
    );
}

#[test]
fn removing_the_last_name_removes_every_platform() {
    let scene = Scene::new();
    let multi = scene.multi();
    let load = ["load", "-i", &multi.archive];
    scene.ok("store", &load);
    scene.ok("store", &["tag", "app:1", "other:1"]);
    scene.ok("store", &["rmi", "app:1"]);
    // The other name still has the whole image.
    assert_eq!(scene.id("store", "other:1", Some(OTHER)), multi.ids[1]);
    scene.ok("store", &["create", "--name=box", "other:1", "/file"]);
    scene.refused("store", &["rmi", "other:1"], "container");
    let prune = ["image", "prune", "-af"];
    scene.ok("store", &prune);
    assert_eq!(scene.id("store", "other:1", Some(OTHER)), multi.ids[1]);
    let used = scene.ok("store", &["ps", "-aq", "--filter=ancestor=other:1"]);
    assert_eq!(used.lines().count(), 1);
    assert_eq!(
        scene.ok("store", &["images", "--format={{.Containers}}"]),
        "1\n"
    );
    scene.ok("store", &["rm", "box"]);
    scene.ok("store", &["rmi", "other:1"]);
    let empty = |store: &str| {
        for directory in ["layers", "configs", "blobs"] {
            assert_eq!(scene.stored(store, directory), 0, "{store} {directory}");
        }
    };
    empty("store");

    scene.ok("pruned", &load);
    // Nothing of a tagged image is dangling.
    scene.ok("pruned", &["image", "prune", "-f"]);
    assert_eq!(scene.id("pruned", "app:1", Some(OTHER)), multi.ids[1]);
    scene.ok("pruned", &prune);
    empty("pruned");
}

#[test]
fn rmi_removes_one_platform_and_keeps_the_name() {
    let scene = Scene::new();
    let multi = scene.multi();
    let [host, other] = &multi.ids;
    scene.ok("store", &["load", "-i", &multi.archive]);
    scene.ok("store", &["tag", "app:1", "app:2"]);
    fn rmi<'a>(args: &[&'a str]) -> Vec<&'a str> {
        [&["rmi", "--platform"], args].concat()
    }
    // All names of the image lose the platform, so Docker wants to be sure.
    let sure = "Content will be removed from all images referencing this variant. Use --force to force delete.";
    scene.refused("store", &rmi(&[OTHER, "app:1"]), sure);
    assert_eq!(&scene.id("store", "app:1", Some(OTHER)), other);

    scene.refused("store", &rmi(&["", "-f", "app:1"]), "invalid platform");

    // As in Docker, --force also means that nothing has to be there.
    let missing = scene.run("store", &rmi(&["linux/s390x", "-f", "app:1"]));
    assert!(missing.status.success());
    let error = String::from_utf8(missing.stderr).unwrap();
    assert!(
        error.contains("does not provide the specified platform (linux/s390x)"),
        "{error}"
    );

    let layers = scene.stored("store", "layers");
    scene.ok("store", &rmi(&[OTHER, "-f", "app:1"]));
    assert_eq!(scene.stored("store", "layers"), layers - 1);
    assert_eq!(scene.tags("store"), ["app:1", "app:2"]);
    for name in ["app:1", "app:2"] {
        assert_eq!(&scene.id("store", name, None), host);
        let inspect = ["image", "inspect", "--platform", OTHER, name];
        scene.refused("store", &inspect, "does not provide the specified platform");
    }
    let rows = scene.tree("store", &[]);
    assert_eq!(rows[3][2..4], [short(&multi.manifests[1]), "0B"]);

    // The name stands for the platform that is left.
    scene.ok("store", &["load", "-i", &multi.archive]);
    scene.ok("store", &["create", "--name=box", "app:1", "/file"]);
    scene.ok("store", &rmi(&[HOST, "-f", &multi.index]));
    assert_eq!(&scene.id("store", "app:1", None), other);
    assert_eq!(&scene.id("store", "app:2", None), other);
    scene.refused("store", &["image", "inspect", host], "No such image");

    // The last platform takes the names with it.
    let both = format!("{HOST},{OTHER}");
    scene.ok("one", &["load", "-i", &multi.archive]);
    scene.ok("one", &rmi(&[&both, "--force", "app:1"]));
    scene.ok("store", &rmi(&[OTHER, "-f", "app:2"]));
    for store in ["one", "store"] {
        assert_eq!(scene.ok(store, &["images", "-aq"]), "");
        for directory in ["layers", "configs", "blobs"] {
            assert_eq!(scene.stored(store, directory), 0, "{store} {directory}");
        }
    }
    let plain = scene.image("store", "plain:1", OTHER, 10);
    scene.ok("store", &["tag", "plain:1", "plain:2"]);
    scene.ok("store", &rmi(&[HOST, "-f", "plain:1"]));
    assert_eq!(scene.id("store", "plain:1", None), plain);
    scene.ok("store", &rmi(&[OTHER, "-f", "plain:1"]));
    assert_eq!(scene.ok("store", &["images", "-aq"]), "");
}

#[test]
fn rmi_of_a_platform_keeps_the_digest_of_the_image() {
    let scene = Scene::new();
    let multi = scene.multi();
    let registry = scene.registry(&["source", "target"]);
    let app = format!("{}/team/app:1", registry.host);
    scene.ok("source", &["load", "-i", &multi.archive]);
    scene.ok("source", &["tag", "app:1", &app]);
    scene.ok("source", &[&PUSH[..], &[&app]].concat());
    scene.ok(
        "target",
        &[&PULL[..], &["--platform", OTHER, &app]].concat(),
    );
    scene.ok("target", &[&PULL[..], &[&app]].concat());
    scene.ok("target", &["rmi", "-f", "--platform", HOST, &app]);
    assert_eq!(scene.id("target", &app, None), multi.ids[1]);
    let digests = ["image", "inspect", "-f", "{{json .RepoDigests}}", &app];
    let digest = format!("{}/team/app@{}", registry.host, multi.index);
    let digests: Value = serde_json::from_str(&scene.ok("target", &digests)).unwrap();
    assert_eq!(digests, json!([digest]));
}

#[test]
fn stores_of_older_versions_keep_working() {
    let scene = Scene::new();
    let multi = scene.multi();
    let registry = scene.registry(&["source", "old"]);
    let app = format!("{}/team/app:1", registry.host);
    scene.ok("source", &["load", "-i", &multi.archive]);
    scene.ok("source", &["tag", "app:1", &app]);
    scene.ok("source", &[&PUSH[..], &[&app]].concat());
    scene.ok("old", &[&PULL[..], &[&app]].concat());
    // What an older version wrote: one image, and the digest of the index.
    let path = scene.path("old").join("images.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for field in ["indexes", "index_tags"] {
        assert!(index.as_object_mut().unwrap().remove(field).is_some());
    }
    fs::write(&path, serde_json::to_vec(&index).unwrap()).unwrap();
    fs::remove_dir_all(scene.path("old").join("blobs")).unwrap();

    let rows = scene.tree("old", &[]);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1][..3], ["└─", HOST, short(&multi.ids[0])]);
    let saved = scene.path("old.tar");
    scene.ok("old", &["save", "-o", saved.to_str().unwrap(), &app]);
    assert!(!read_archive(&saved).contains_key("index.json"));
    // Another platform joins the image that is there.
    scene.ok("old", &[&PULL[..], &["--platform", OTHER, &app]].concat());
    assert_eq!(scene.id("old", &app, None), multi.ids[0]);
    assert_eq!(scene.id("old", &app, Some(OTHER)), multi.ids[1]);
    assert_eq!(scene.ok("old", &["images", "-aq"]).lines().count(), 1);
}

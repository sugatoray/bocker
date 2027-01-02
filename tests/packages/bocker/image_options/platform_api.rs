//! The `platform` setting of the Engine API, and the platforms that
//! `docker images --tree` shows.

use std::{
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use super::multi_platform::{HOST, INDEX, Multi, OTHER, short};
use super::*;

struct Api {
    child: Child,
    socket: PathBuf,
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A platform as Docker's client sends it: JSON, percent-encoded.
fn platform(name: &str) -> String {
    let (os, architecture) = name.split_once('/').unwrap();
    encoded(&json!({"os": os, "architecture": architecture}).to_string())
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

impl Api {
    fn start(scene: &Scene, store: &str) -> Self {
        let socket = scene.path(&format!("{store}.sock"));
        let host = format!("unix://{}", socket.display());
        let child = scene
            .command(store, &["system", "service", "-H", &host])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < end, "the service doesn't listen");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { child, socket }
    }

    /// The status and the body of a reply.
    fn send(&self, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut reply = BufReader::new(stream);
        let mut line = String::new();
        reply.read_line(&mut line).unwrap();
        let status = line.split(' ').nth(1).unwrap().parse().unwrap();
        let mut chunked = false;
        loop {
            line.clear();
            reply.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            chunked |= line
                .to_ascii_lowercase()
                .starts_with("transfer-encoding: chunked");
        }
        let mut body = Vec::new();
        while chunked {
            line.clear();
            reply.read_line(&mut line).unwrap();
            let size = u64::from_str_radix(line.trim(), 16).unwrap();
            (&mut reply).take(size).read_to_end(&mut body).unwrap();
            reply.read_line(&mut line).unwrap();
            chunked = size > 0;
        }
        reply.read_to_end(&mut body).unwrap();
        (status, body)
    }

    fn json(&self, method: &str, path: &str) -> Value {
        let (status, body) = self.send(method, path, b"");
        let text = String::from_utf8_lossy(&body);
        assert_eq!(status, 200, "{path}: {text}");
        serde_json::from_slice(&body).unwrap()
    }

    fn refused(&self, method: &str, path: &str, status: u16, message: &str) {
        let (actual, body) = self.send(method, path, b"");
        let body: Value = serde_json::from_slice(&body).unwrap();
        let text = body["message"].as_str().unwrap();
        assert!(
            actual == status && text.contains(message),
            "{path}: {actual} {text}"
        );
    }

    /// The output of the Docker client, or None if there is no such program.
    fn docker(&self, scene: &Scene, args: &[&str]) -> Option<String> {
        let output = Command::new("docker")
            .args(args)
            .env("DOCKER_HOST", format!("unix://{}", self.socket.display()))
            .env("DOCKER_CONFIG", scene.path("docker-config"))
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_API_VERSION")
            .output()
            .ok()?;
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        Some(String::from_utf8(output.stdout).unwrap())
    }
}

fn loaded(scene: &Scene) -> Multi {
    let multi = scene.multi();
    scene.ok("store", &["load", "-i", &multi.archive]);
    multi
}

const MISSING: &str = "image with reference app:1 was found but does not provide the specified platform (linux/s390x)";

#[test]
fn inspect_history_save_and_load_take_a_platform() {
    let scene = Scene::new();
    let multi = loaded(&scene);
    let api = Api::start(&scene, "store");
    let (host, other) = (platform(HOST), platform(OTHER));
    let missing = platform("linux/s390x");
    for (query, id) in [
        (String::new(), &multi.ids[0]),
        (format!("?platform={host}"), &multi.ids[0]),
        (format!("?platform={other}"), &multi.ids[1]),
    ] {
        let image = api.json("GET", &format!("/images/app:1/json{query}"));
        assert_eq!(&image["Id"], id);
        let history = api.json("GET", &format!("/images/app:1/history{query}"));
        assert_eq!(&history[0]["Id"], id);
        assert_eq!(history[0]["Tags"], json!(["app:1"]));
    }
    for path in [
        "/images/app:1/json?",
        "/images/app:1/history?",
        "/images/get?names=app:1&",
    ] {
        api.refused("GET", &format!("{path}platform={missing}"), 404, MISSING);
        let invalid = "failed to parse platform";
        api.refused("GET", &format!("{path}platform=linux/arm64"), 400, invalid);
    }

    let save = |query: &str| {
        let (status, body) = api.send("GET", &format!("/images/app:1/get?{query}"), b"");
        assert_eq!(status, 200);
        body
    };
    let whole = save("");
    let part = save(&format!("platform={other}"));
    assert!(part.len() > 2_000_000 && part.len() < 2_500_000);
    fs::write(scene.path("part.tar"), &part).unwrap();
    let part = scene.path("part.tar");
    scene.ok("part", &["load", "-i", part.to_str().unwrap()]);
    assert_eq!(scene.id("part", "app:1", None), multi.ids[1]);

    let target = Api::start(&scene, "target");
    let load = |query: &str| {
        let (status, body) = target.send("POST", &format!("/images/load?{query}"), &whole);
        (status, String::from_utf8(body).unwrap())
    };
    let (status, text) = load(&format!("platform={missing}"));
    assert!(
        status == 400 && text.contains("linux/s390x"),
        "{status} {text}"
    );
    let (status, text) = load(&format!("platform={other}&quiet=1"));
    assert!(
        status == 200 && text.contains("Loaded image: app:1"),
        "{status} {text}"
    );
    assert_eq!(scene.id("target", "app:1", None), multi.ids[1]);
    load(&format!("platform={other}&platform={host}"));
    assert_eq!(scene.id("target", "app:1", None), multi.ids[0]);
}

#[test]
fn delete_takes_platforms() {
    let scene = Scene::new();
    let multi = loaded(&scene);
    let api = Api::start(&scene, "store");
    let (host, other) = (platform(HOST), platform(OTHER));
    let path = |query: &str| format!("/images/app:1?{query}");
    let sure = "Use --force to force delete.";
    api.refused("DELETE", &path(&format!("platforms={other}")), 400, sure);
    let missing = path(&format!("force=1&platforms={}", platform("linux/s390x")));
    api.refused("DELETE", &missing, 404, MISSING);
    let empty = path("force=1&platforms=");
    api.refused("DELETE", &empty, 400, "failed to parse platform");
    let unknown = format!("/images/nope?force=1&platforms={other}");
    api.refused("DELETE", &unknown, 404, "No such image: nope:latest");
    let deleted = api.json("DELETE", &path(&format!("force=1&platforms={other}")));
    // The digest that the tree shows.
    assert_eq!(deleted, json!([{"Deleted": multi.manifests[1]}]));
    assert_eq!(scene.tags("store"), ["app:1"]);
    let deleted = api.json("DELETE", &path(&format!("force=1&platforms={host}")));
    let expected = json!([{"Untagged": "app:1"}, {"Deleted": multi.manifests[0]}]);
    assert_eq!(deleted, expected);
    assert_eq!(api.json("GET", "/images/json"), json!([]));
}

#[test]
fn push_takes_a_platform() {
    let scene = Scene::new();
    let multi = loaded(&scene);
    let registry = scene.registry(&["store"]);
    let app = format!("{}/team/app", registry.host);
    scene.ok("store", &["tag", "app:1", &format!("{app}:1")]);
    let api = Api::start(&scene, "store");
    let config = scene.path("docker-config");
    fs::create_dir(&config).unwrap();
    // `builder:fixture-password`
    let auth = json!({"auths": {registry.host.as_str():
        {"auth": "YnVpbGRlcjpmaXh0dXJlLXBhc3N3b3Jk"}}});
    fs::write(config.join("config.json"), auth.to_string()).unwrap();
    let tag = format!("{app}:1");
    let Some(text) = api.docker(&scene, &["push", "--platform", OTHER, &tag]) else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    assert!(
        text.contains(&format!("1: digest: {}", multi.manifests[1])),
        "{text}"
    );
    assert!(!text.contains(&multi.index), "{text}");
}

#[test]
fn the_image_list_has_the_platforms() {
    let scene = Scene::new();
    let multi = loaded(&scene);
    let plain = scene.image("store", "zed:1", "linux/arm64/v8", 10);
    scene.ok("store", &["rmi", "-f", "--platform", OTHER, "app:1"]);
    scene.ok("store", &["create", "--name=box", "app:1", "/file"]);
    let api = Api::start(&scene, "store");
    let images = api.json("GET", "/images/json");
    assert!(images[0].get("Manifests").is_none());
    let images = api.json("GET", "/images/json?manifests=1");
    let find = |name: &str| {
        let images = images.as_array().unwrap();
        let named = |image: &&Value| image["RepoTags"] == json!([name]);
        images.iter().find(named).unwrap()["Manifests"].clone()
    };
    let parts = find("app:1");
    assert_eq!(parts.as_array().unwrap().len(), 4);
    let original: Value =
        serde_json::from_slice(&multi.files[&format!("blobs/sha256/{}", &multi.index[7..])])
            .unwrap();
    assert_eq!(original["mediaType"], INDEX);
    for at in 0..4 {
        assert_eq!(parts[at]["Descriptor"], original["manifests"][at]);
        assert_eq!(parts[at]["ID"], original["manifests"][at]["digest"]);
        assert_eq!(parts[at]["Available"], at != 1);
        assert_eq!(
            parts[at]["Kind"],
            if at < 2 { "image" } else { "attestation" }
        );
    }
    let (os, architecture) = HOST.split_once('/').unwrap();
    let data = &parts[0]["ImageData"];
    assert_eq!(
        data["Platform"],
        json!({"os": os, "architecture": architecture})
    );
    assert_eq!(data["Size"]["Unpacked"], 1_000_000);
    assert_eq!(parts[0]["Size"]["Total"], 1_000_000);
    assert!(parts[0]["Size"]["Content"].as_u64().unwrap() > 1_000);
    assert_eq!(data["Containers"].as_array().unwrap().len(), 1);
    assert_eq!(parts[1]["Size"], json!({"Content": 0, "Total": 0}));
    assert_eq!(
        parts[2]["AttestationData"]["For"],
        multi.manifests[0].as_str()
    );
    let parts = find("zed:1");
    assert_eq!(parts.as_array().unwrap().len(), 1);
    assert_eq!(parts[0]["ID"], plain.as_str());
    assert_eq!(parts[0]["ImageData"]["Platform"]["variant"], "v8");

    // Docker's client shows what Bocker shows.
    let Some(docker) = api.docker(&scene, &["images", "--tree"]) else {
        eprintln!("skipping: no docker CLI");
        return;
    };
    // The client doesn't count the index itself, so the sizes of the whole
    // image can differ by some bytes. Docker 28 lists the newest image first
    // and Docker 29 by name, so the images are compared by name.
    let platforms = |text: &str| -> Vec<String> {
        let mut images: Vec<(String, Vec<String>)> = Vec::new();
        for line in text.lines() {
            if line.contains('─') {
                if let Some((_, parts)) = images.last_mut() {
                    parts.push(line.trim_end().to_owned());
                }
            } else if let Some(name) = line.split_whitespace().next() {
                images.push((name.to_owned(), Vec::new()));
            }
        }
        images.sort();
        images.into_iter().flat_map(|(_, parts)| parts).collect()
    };
    let bocker = scene.ok("store", &["images", "--tree"]);
    assert_eq!(platforms(&docker), platforms(&bocker), "{docker}\n{bocker}");
    assert_eq!(platforms(&docker).len(), 3);
    assert!(docker.contains(short(&multi.manifests[0])), "{docker}");
}

#[test]
fn the_docker_cli_sends_platforms() {
    let scene = Scene::new();
    let multi = loaded(&scene);
    let api = Api::start(&scene, "store");
    // Not from `--help`, which leaves out what the service is too old for.
    let version = api.docker(&scene, &["--version"]).unwrap_or_default();
    let major = version
        .trim_start_matches("Docker version ")
        .split('.')
        .next();
    let old = major.and_then(|major| major.parse().ok()).unwrap_or(0) < 29;
    if old {
        eprintln!("skipping: no docker CLI of version 29 or later");
        return;
    }
    let docker = |args: &[&str]| api.docker(&scene, args).unwrap().trim().to_owned();
    let platform = ["--platform", OTHER];
    let inspect = ["image", "inspect", "--format={{.Id}}"];
    let inspect = [&inspect[..], &platform, &["app:1"]].concat();
    assert_eq!(docker(&inspect), multi.ids[1]);
    let history = [&["history", "-q", "--no-trunc"], &platform[..], &["app:1"]].concat();
    assert_eq!(docker(&history), multi.ids[1]);
    let file = scene.path("part.tar");
    let file = file.to_str().unwrap();
    docker(&[&["save", "-o", file], &platform[..], &["app:1"]].concat());
    scene.ok("part", &["load", "-i", file]);
    assert_eq!(scene.id("part", "app:1", None), multi.ids[1]);
    let deleted = docker(&[&["rmi", "-f"], &platform[..], &["app:1"]].concat());
    assert_eq!(deleted, format!("Deleted: {}", multi.manifests[1]));
    let load = ["load", "-i", multi.archive.as_str()];
    let load = [&load[..], &platform].concat();
    assert_eq!(docker(&load), "Loaded image: app:1");
    assert_eq!(scene.id("store", "app:1", Some(OTHER)), multi.ids[1]);
}

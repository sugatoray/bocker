// How Bocker finds rootless BuildKit: `bocker buildkit info`.
// Order: BOCKER_BUILDKITD and BOCKER_ROOTLESSKIT, the npm package the
// launcher found (BOCKER_BUILDKIT_PACKAGE), a checkout's
// native/buildkit-linux-<arch>/, then PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn pins() -> (String, String) {
    let text = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/scripts/buildkit.pins"
    ))
    .unwrap();
    let pin = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .unwrap()
            .to_string()
    };
    (pin("buildkit_version"), pin("rootlesskit_version"))
}

fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "linux-x64",
        "aarch64" => "linux-arm64",
        other => panic!("no Bocker build for {other}"),
    }
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn fake_buildkitd(path: &Path, version: &str) {
    script(
        path,
        &format!("echo \"buildkitd github.com/moby/buildkit {version} 0123abc\""),
    );
}

fn fake_rootlesskit(path: &Path, version: &str) {
    script(
        path,
        &format!(
            "echo \"rootlesskit version {}\"",
            version.trim_start_matches('v')
        ),
    );
}

struct Scene {
    dir: tempfile::TempDir,
}

impl Scene {
    fn new() -> Self {
        let scene = Scene {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(scene.path("bin")).unwrap();
        scene
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    // A platform package laid out as npm installs it.
    fn package(&self, name: &str, version: &str) -> PathBuf {
        let dir = self.path("node_modules/@sugatoray-ai").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            format!(r#"{{"name": "@sugatoray-ai/{name}", "version": "{version}"}}"#),
        )
        .unwrap();
        dir
    }

    fn info(&self, env: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(BOCKER);
        command
            .args(["buildkit", "info"])
            .env_clear()
            .env("HOME", self.path("home"))
            .env("BOCKER_HOME", self.path("store"))
            .env("PATH", self.path("bin"));
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn info_explains_how_to_install_buildkit() {
    let scene = Scene::new();
    let output = scene.info(&[]);
    assert_eq!(output.status.code(), Some(125), "{}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("BuildKit is not installed: no buildkitd found"),
        "{stderr}"
    );
    assert!(
        stderr.contains("npm install --global @sugatoray-ai/bocker-buildkit"),
        "{stderr}"
    );
    assert!(
        stderr.contains("BOCKER_BUILDKITD and BOCKER_ROOTLESSKIT"),
        "{stderr}"
    );
}

#[test]
fn info_uses_the_npm_package_the_launcher_found() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);
    // Binaries on PATH lose to the package.
    fake_buildkitd(&scene.path("bin/buildkitd"), "v0.1.0");
    fake_rootlesskit(&scene.path("bin/rootlesskit"), "v0.1.0");

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let source = format!("@sugatoray-ai/{name} {VERSION}");
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} ({buildkit}, from {source})",
            package.join("buildkitd").display()
        )),
        "{stdout}"
    );
    let bare = rootlesskit.trim_start_matches('v');
    assert!(
        stdout.contains(&format!(
            "rootlesskit: {} ({bare}, from {source})",
            package.join("rootlesskit").display()
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("differs"), "{stdout}");
}

#[test]
fn info_refuses_a_package_for_another_bocker_version() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, "0.0.1");
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&package.join("rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "@sugatoray-ai/{name} is version 0.0.1, but Bocker is {VERSION}"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "npm install --global @sugatoray-ai/bocker-buildkit@{VERSION}"
        )),
        "{stderr}"
    );
}

#[test]
fn info_refuses_a_package_missing_a_binary() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let name = format!("bocker-buildkit-{}", platform());
    let package = scene.package(&name, VERSION);
    fake_buildkitd(&package.join("buildkitd"), &buildkit);
    fake_rootlesskit(&scene.path("bin/rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKIT_PACKAGE", &package)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!("@sugatoray-ai/{name} has no rootlesskit")),
        "{stderr}"
    );
    assert!(
        stderr.contains("npm install --global @sugatoray-ai/bocker-buildkit"),
        "{stderr}"
    );
}

#[test]
fn overrides_and_path_are_used_and_untested_versions_noted() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let own = scene.path("own/buildkitd");
    fake_buildkitd(&own, "v0.30.0");
    fake_rootlesskit(&scene.path("bin/rootlesskit"), &rootlesskit);

    let output = scene.info(&[("BOCKER_BUILDKITD", &own)]);
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} (v0.30.0, from BOCKER_BUILDKITD)",
            own.display()
        )),
        "{stdout}"
    );
    let bare = rootlesskit.trim_start_matches('v');
    assert!(
        stdout.contains(&format!(
            "rootlesskit: {} ({bare}, from PATH)",
            scene.path("bin/rootlesskit").display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "note: buildkitd v0.30.0 differs from the tested {buildkit}"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("note: rootlesskit"), "{stdout}");
}

#[test]
fn info_refuses_an_override_that_is_not_executable() {
    let scene = Scene::new();
    let file = scene.path("plain");
    fs::write(&file, "not a program").unwrap();
    let output = scene.info(&[("BOCKER_ROOTLESSKIT", &file)]);
    assert_eq!(output.status.code(), Some(125));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "BOCKER_ROOTLESSKIT names {}, which is not an executable file",
            file.display()
        )),
        "{stderr}"
    );
}

#[test]
fn a_checkout_uses_native_buildkit_beside_native_bocker() {
    let scene = Scene::new();
    let (buildkit, rootlesskit) = pins();
    let native = scene.path("native");
    let bocker = native.join(platform()).join("bocker");
    fs::create_dir_all(bocker.parent().unwrap()).unwrap();
    fs::copy(BOCKER, &bocker).unwrap();
    let fetched = native.join(format!("buildkit-{}", platform()));
    fake_buildkitd(&fetched.join("buildkitd"), &buildkit);
    fake_rootlesskit(&fetched.join("rootlesskit"), &rootlesskit);

    let output = Command::new(&bocker)
        .args(["buildkit", "info"])
        .env_clear()
        .env("HOME", scene.path("home"))
        .env("BOCKER_HOME", scene.path("store"))
        .env("PATH", scene.path("bin"))
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}{stdout}", text(&output.stderr));
    let source = format!("from native/buildkit-{}", platform());
    assert!(
        stdout.contains(&format!(
            "buildkitd: {} ({buildkit}, {source})",
            fetched.join("buildkitd").display()
        )),
        "{stdout}"
    );
}

#[test]
fn info_replaces_status() {
    let scene = Scene::new();
    let help = Command::new(BOCKER)
        .args(["buildkit", "--help"])
        .env("BOCKER_HOME", scene.path("store"))
        .output()
        .unwrap();
    let help = text(&help.stdout);
    assert!(help.contains("info "), "{help}");
    assert!(!help.contains("status"), "{help}");
}

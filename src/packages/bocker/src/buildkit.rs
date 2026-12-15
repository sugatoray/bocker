//! Rootless BuildKit for `docker build`: finding `buildkitd` and
//! `rootlesskit`, shown by `bocker buildkit info`. Design:
//! docs/design/buildkit.md in the Bocker experiment.
//!
//! Each binary comes from the first of: its override (`BOCKER_BUILDKITD`,
//! `BOCKER_ROOTLESSKIT`); the optional npm package the launcher found
//! (`BOCKER_BUILDKIT_PACKAGE`, which must match Bocker's version); a
//! checkout's `native/buildkit-linux-<arch>/` beside `native/linux-<arch>/`;
//! then `PATH`, as in the guest image.

use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The versions Bocker is tested with, from the same file that pins the
/// npm packages and the guest image.
const PINS: &str = include_str!("../scripts/buildkit.pins");
const INSTALL: &str = "npm install --global @sugatoray-ai/bocker-buildkit";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Subcommand)]
pub enum BuildkitAction {
    /// Show which buildkitd and rootlesskit Bocker uses, and their versions
    Info,
}

pub struct Binary {
    pub path: PathBuf,
    pub source: String,
}

pub struct Binaries {
    pub buildkitd: Binary,
    pub rootlesskit: Binary,
}

struct Package {
    dir: PathBuf,
    label: String,
}

fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "linux-arm64",
        _ => "linux-x64",
    }
}

fn executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn pin(key: &str) -> &'static str {
    PINS.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
}

/// The package the launcher named, checked against this Bocker.
fn package() -> Result<Option<Package>> {
    let Some(dir) = std::env::var_os("BOCKER_BUILDKIT_PACKAGE") else {
        return Ok(None);
    };
    let dir = PathBuf::from(dir);
    let manifest = dir.join("package.json");
    let text = fs::read_to_string(&manifest)
        .with_context(|| format!("read {} (from BOCKER_BUILDKIT_PACKAGE)", manifest.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parse {}", manifest.display()))?;
    let name = json["name"].as_str().unwrap_or_default();
    let version = json["version"].as_str().unwrap_or_default();
    let expected = format!("@sugatoray-ai/bocker-buildkit-{}", platform());
    ensure!(
        name == expected,
        "{} names {name:?}, not {expected} for this machine.\nReinstall it: {INSTALL}",
        manifest.display()
    );
    ensure!(
        version == VERSION,
        "{name} is version {version}, but Bocker is {VERSION}.\nInstall the matching version: {INSTALL}@{VERSION}"
    );
    Ok(Some(Package {
        dir,
        label: format!("{name} {version}"),
    }))
}

/// `native/buildkit-linux-<arch>/` when Bocker runs from `native/linux-<arch>/`.
fn checkout() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    (dir.file_name()? == platform()).then(|| {
        dir.parent()
            .map(|native| native.join(format!("buildkit-{}", platform())))
    })?
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| executable(file))
}

fn find(
    name: &str,
    variable: &str,
    package: &Option<Package>,
    checkout: &Option<PathBuf>,
) -> Result<Option<Binary>> {
    if let Some(path) = std::env::var_os(variable) {
        let path = PathBuf::from(path);
        ensure!(
            executable(&path),
            "{variable} names {}, which is not an executable file",
            path.display()
        );
        return Ok(Some(Binary {
            path,
            source: variable.to_string(),
        }));
    }
    if let Some(package) = package {
        let path = package.dir.join(name);
        ensure!(
            executable(&path),
            "{} has no {name}.\nReinstall it: {INSTALL}",
            package.label.split(' ').next().unwrap_or_default()
        );
        return Ok(Some(Binary {
            path,
            source: package.label.clone(),
        }));
    }
    if let Some(dir) = checkout {
        let path = dir.join(name);
        if executable(&path) {
            return Ok(Some(Binary {
                path,
                source: format!("native/buildkit-{}", platform()),
            }));
        }
    }
    Ok(on_path(name).map(|path| Binary {
        path,
        source: "PATH".to_string(),
    }))
}

/// Find `buildkitd` and `rootlesskit`, or explain how to install them.
pub fn locate() -> Result<Binaries> {
    let package = package()?;
    let checkout = checkout();
    let buildkitd = find("buildkitd", "BOCKER_BUILDKITD", &package, &checkout)?;
    let rootlesskit = find("rootlesskit", "BOCKER_ROOTLESSKIT", &package, &checkout)?;
    match (buildkitd, rootlesskit) {
        (Some(buildkitd), Some(rootlesskit)) => Ok(Binaries {
            buildkitd,
            rootlesskit,
        }),
        (buildkitd, _) => {
            let missing = if buildkitd.is_none() {
                "buildkitd"
            } else {
                "rootlesskit"
            };
            bail!(
                "BuildKit is not installed: no {missing} found.\nInstall it with: {INSTALL}\n\
                 or set BOCKER_BUILDKITD and BOCKER_ROOTLESSKIT to the binaries."
            )
        }
    }
}

/// The version a binary reports with `--version`.
fn version(path: &Path) -> Result<String> {
    let output = Command::new(path)
        .arg("--version")
        .output()
        .with_context(|| format!("run {} --version", path.display()))?;
    ensure!(
        output.status.success(),
        "{} --version failed",
        path.display()
    );
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .find(|word| {
            let digits = word.strip_prefix('v').unwrap_or(word);
            digits.starts_with(|c: char| c.is_ascii_digit()) && digits.contains('.')
        })
        .map(str::to_string)
        .with_context(|| {
            format!(
                "{} --version printed no version: {}",
                path.display(),
                text.trim()
            )
        })
}

pub fn run(action: BuildkitAction) -> Result<()> {
    match action {
        BuildkitAction::Info => info(),
    }
}

fn info() -> Result<()> {
    let binaries = locate()?;
    let mut notes = Vec::new();
    for (name, binary, tested) in [
        ("buildkitd", &binaries.buildkitd, pin("buildkit_version")),
        (
            "rootlesskit",
            &binaries.rootlesskit,
            pin("rootlesskit_version"),
        ),
    ] {
        let found = version(&binary.path)?;
        println!(
            "{name}: {} ({found}, from {})",
            binary.path.display(),
            binary.source
        );
        if found.trim_start_matches('v') != tested.trim_start_matches('v') {
            notes.push(format!(
                "note: {name} {found} differs from the tested {tested}"
            ));
        }
    }
    for note in notes {
        println!("{note}");
    }
    Ok(())
}

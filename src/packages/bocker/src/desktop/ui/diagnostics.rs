//! What the Diagnostics section shows: the text of `bocker info`, and what is
//! known without the engine. People need it most when something doesn't work,
//! so every part that fails becomes a line of the report, and nothing here
//! starts the VM. The page hides the personal details.

use std::process::{Command, Stdio};

use serde_json::{Value, json};

use super::folders;
use super::server::Reply;
use super::upstream::Upstream;
use crate::bridge::client::client_version;
use crate::machine::{self, Driver};
use crate::system;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn report(upstream: &Upstream) -> Reply {
    let (info, problem) = match info(upstream) {
        Ok(info) => (Some(info), None),
        Err(problem) => (None, Some(problem)),
    };
    let engine = info
        .as_ref()
        .and_then(|info| info["ServerVersion"].as_str())
        .unwrap_or_default();
    let outdated = upstream
        .machine()
        .filter(|_| older(engine, VERSION))
        .map(|driver| super::shell::too_old(driver, &format!("is version {engine}")));
    Reply::json(
        200,
        &json!({
            "facts": [
                ["Bocker", client()],
                ["System", operating_system()],
                ["Engine", place(upstream)],
            ],
            "info": info.as_ref().map(text),
            "problem": problem,
            "outdated": outdated,
            "homes": homes(),
        }),
    )
}

/// This program, as `bocker version` names it: `0.36.0 (darwin/arm64)`.
fn client() -> String {
    let version = client_version();
    let (version, platform) = version.split_once(' ').unwrap_or((&version, ""));
    format!("{version} ({})", platform.replace(' ', "/"))
}

/// The Engine API's answer, or why there is none.
fn info(upstream: &Upstream) -> Result<Value, String> {
    let (status, body) = match upstream.ask("GET", "/info", &Value::Null) {
        Ok(answer) => answer,
        Err(Reply::Whole { status, body, .. }) => (status, body),
        Err(Reply::Stream { .. }) => (502, Vec::new()),
    };
    match serde_json::from_slice::<Value>(&body) {
        Ok(info) if status == 200 && info.is_object() => Ok(info),
        Ok(answer) if answer["message"].is_string() => {
            Err(answer["message"].as_str().unwrap_or_default().to_owned())
        }
        _ => Err(format!("The Engine API answered {status} without a reason")),
    }
}

/// What `bocker info` prints, with its warnings.
fn text(info: &Value) -> String {
    let mut text = system::info_text(&system::with_client(info.clone()));
    for warning in info["Warnings"].as_array().into_iter().flatten() {
        text.push_str(warning.as_str().unwrap_or_default());
        text.push('\n');
    }
    text
}

/// Where the containers run.
fn place(upstream: &Upstream) -> String {
    let driver = match upstream {
        #[cfg(engine)]
        Upstream::Here(_) => return "this computer".into(),
        Upstream::At(address) => return address.to_string(),
        Upstream::Machine(driver) => *driver,
    };
    let name = match driver {
        Driver::Vfkit => "Bocker VM (vfkit)",
        Driver::Wsl => "Bocker VM (WSL2)",
    };
    match machine::current(driver) {
        Ok(current) => match current.settings {
            Some(settings) => format!(
                "{name}, {}, {} CPUs, {} MiB memory, {} GiB disk",
                current.state, settings.cpus, settings.memory, settings.disk
            ),
            None => format!("{name}, {}", current.state),
        },
        Err(error) => format!("{name}: {error:#}"),
    }
}

/// The name and version of this computer's system. A browser doesn't tell the
/// real one.
fn operating_system() -> String {
    let said = |program: &str, arguments: &[&str]| {
        let output = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (output.status.success() && !text.is_empty()).then_some(text)
    };
    if cfg!(target_os = "macos") {
        said("/usr/bin/sw_vers", &["-productVersion"]).map(|version| format!("macOS {version}"))
    } else if cfg!(windows) {
        said("cmd.exe", &["/d", "/c", "ver"])
    } else {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                let name = text
                    .lines()
                    .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
                Some(name.trim_matches('"').to_owned())
            })
    }
    .unwrap_or_else(|| std::env::consts::OS.into())
}

/// The user's home folder, and its name before links are resolved. The page
/// takes them out of the text, and the user's name with them.
fn homes() -> Vec<String> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let mut homes: Vec<String> = folders::user_home()
        .into_iter()
        .chain(std::env::var_os(name).map(Into::into))
        .map(|home| home.to_string_lossy().into_owned())
        .collect();
    homes.dedup();
    homes
}

/// Whether `version` comes before `than`. What isn't a version doesn't.
fn older(version: &str, than: &str) -> bool {
    let parts = |version: &str| {
        version
            .split(['.', '-', '+'])
            .take(3)
            .map(|part| part.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()
            .filter(|parts| parts.len() == 3)
    };
    matches!((parts(version), parts(than)), (Some(one), Some(other)) if one < other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_an_older_engine() {
        assert!(older("0.35.0", "0.36.0"));
        assert!(older("0.9.9", "0.10.0"));
        for version in ["0.36.0", "0.36.1", "1.0.0", "", "newer", "0.35"] {
            assert!(!older(version, "0.36.0"), "{version}");
        }
    }
}

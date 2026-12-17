//! Registry credentials from the Docker client configuration.
//!
//! Lookup follows the Docker CLI: a per-registry `credHelpers` entry, then
//! the default `credsStore`, then plaintext `auths`. A selected helper is
//! authoritative, so its "not found" answer means no credentials.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;

use crate::registry::auth::Credentials;

/// The Docker Hub key used by `docker login` and credential helpers.
const DOCKER_HUB: &str = "https://index.docker.io/v1/";
const DOCKER_HUB_HOSTS: [&str; 3] = ["registry-1.docker.io", "index.docker.io", "docker.io"];
/// Helpers report this username when the secret is an OAuth identity token.
const IDENTITY_TOKEN: &str = "<token>";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    auths: BTreeMap<String, AuthEntry>,
    creds_store: Option<String>,
    #[serde(default)]
    cred_helpers: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
struct AuthEntry {
    auth: Option<String>,
    username: Option<String>,
    password: Option<String>,
    identitytoken: Option<String>,
}

#[derive(Deserialize)]
struct HelperCredentials {
    #[serde(rename = "Username")]
    username: String,
    #[serde(rename = "Secret")]
    secret: String,
}

fn config_path() -> Option<PathBuf> {
    match std::env::var_os("DOCKER_CONFIG") {
        Some(directory) => Some(PathBuf::from(directory)),
        None => std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".docker")),
    }
    .map(|directory| directory.join("config.json"))
}

fn read_config() -> Result<Config> {
    let Some(path) = config_path() else {
        return Ok(Config::default());
    };
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("read Docker client configuration {}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(error)
            .with_context(|| format!("open Docker client configuration {}", path.display())),
    }
}

/// Reduces a Docker configuration key such as `https://host:5000/v1/` to its
/// authority, mapping Docker Hub aliases to one name.
fn normalize(key: &str) -> String {
    let key = key
        .strip_prefix("https://")
        .or_else(|| key.strip_prefix("http://"))
        .unwrap_or(key);
    let host = key.split('/').next().unwrap_or(key).to_ascii_lowercase();
    if DOCKER_HUB_HOSTS.contains(&host.as_str()) {
        DOCKER_HUB.to_owned()
    } else {
        host
    }
}

/// Looks up credentials for a registry authority such as `host:5000`.
pub fn credentials(authority: &str) -> Result<Option<Credentials>> {
    lookup(&read_config()?, &normalize(authority))
}

fn lookup(config: &Config, registry: &str) -> Result<Option<Credentials>> {
    let helper = config
        .cred_helpers
        .iter()
        .find(|(key, _)| normalize(key) == registry)
        .map(|(_, helper)| helper)
        .or(config.creds_store.as_ref())
        .filter(|helper| !helper.is_empty());
    if let Some(helper) = helper {
        return run_helper(helper, registry);
    }
    let Some(entry) = config
        .auths
        .iter()
        .find(|(key, _)| normalize(key) == registry)
        .map(|(_, entry)| entry)
    else {
        return Ok(None);
    };
    ensure!(
        entry.identitytoken.as_deref().unwrap_or("").is_empty(),
        "Docker identity tokens are not supported; run bocker login"
    );
    if let Some(auth) = entry.auth.as_deref().filter(|auth| !auth.is_empty()) {
        let decoded = String::from_utf8(
            STANDARD
                .decode(auth)
                .context("invalid credentials in the Docker client configuration")?,
        )?;
        let (username, password) = decoded
            .split_once(':')
            .context("invalid credentials in the Docker client configuration")?;
        return Ok(Some(Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
        }));
    }
    Ok(entry
        .username
        .clone()
        .zip(entry.password.clone())
        .map(|(username, password)| Credentials { username, password }))
}

fn run_helper(helper: &str, registry: &str) -> Result<Option<Credentials>> {
    ensure!(
        helper
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            && !helper.starts_with(['.', '-']),
        "invalid credential helper {helper:?} in the Docker client configuration"
    );
    let program = format!("docker-credential-{helper}");
    let mut child = Command::new(&program)
        .arg("get")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("run credential helper {program}"))?;
    let written = child
        .stdin
        .take()
        .context("missing credential helper input")?
        .write_all(registry.as_bytes());
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stdout).to_string()
            + &String::from_utf8_lossy(&output.stderr);
        if message.contains("credentials not found") {
            return Ok(None);
        }
        bail!("credential helper {program} failed: {}", message.trim());
    }
    written.with_context(|| format!("write to credential helper {program}"))?;
    let found: HelperCredentials = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("read credentials from {program}"))?;
    ensure!(
        found.username != IDENTITY_TOKEN,
        "identity tokens from {program} are not supported; run bocker login"
    );
    Ok(Some(Credentials {
        username: found.username,
        password: found.secret,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_normalize_schemes_paths_and_docker_hub_aliases() {
        assert_eq!(
            normalize("https://Example.com:5000/v1/"),
            "example.com:5000"
        );
        assert_eq!(normalize("http://127.0.0.1:5000"), "127.0.0.1:5000");
        assert_eq!(normalize("registry.example.com"), "registry.example.com");
        for hub in [
            "docker.io",
            "https://index.docker.io/v1/",
            "registry-1.docker.io",
        ] {
            assert_eq!(normalize(hub), DOCKER_HUB);
        }
    }

    #[test]
    fn plaintext_entries_accept_auth_or_separate_fields_and_reject_identity_tokens() {
        let config: Config = serde_json::from_str(
            r#"{"auths": {
                "one.example": {"auth": "dXNlcjpwYTpzcw=="},
                "two.example": {"username": "user", "password": "secret"},
                "token.example": {"identitytoken": "refresh"}
            }}"#,
        )
        .unwrap();
        let one = lookup(&config, "one.example").unwrap().unwrap();
        assert_eq!(
            (one.username.as_str(), one.password.as_str()),
            ("user", "pa:ss")
        );
        let two = lookup(&config, "two.example").unwrap().unwrap();
        assert_eq!(
            (two.username.as_str(), two.password.as_str()),
            ("user", "secret")
        );
        assert!(lookup(&config, "token.example").is_err());
        assert!(lookup(&config, "missing.example").unwrap().is_none());
    }
}

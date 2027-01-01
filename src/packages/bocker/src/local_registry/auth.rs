use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use super::{
    ApiResult, Failure,
    data::{load_json, save_json},
};
use crate::{image::reference::valid_repository, store::Store};

type Users = BTreeMap<String, String>;
type Grants = BTreeMap<String, BTreeMap<String, Role>>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Pull images and view repository metadata
    Read,
    /// Pull and push images
    Write,
    /// Pull, push, and delete tags
    Admin,
}

pub enum Access {
    Unrestricted,
    Restricted(BTreeMap<String, Role>),
}

impl Access {
    pub fn permits(&self, repository: &str, required: Role) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Restricted(grants) => {
                grants.get(repository).is_some_and(|role| *role >= required)
            }
        }
    }

    pub fn require(&self, repository: &str, required: Role) -> ApiResult<()> {
        if self.permits(repository, required) {
            Ok(())
        } else {
            Err(Failure::new(403, "DENIED", "repository access denied"))
        }
    }
}

/// Saves a password from standard input. `existing` refuses a name without an
/// account, so that a mistyped one makes none.
pub fn set_password(
    store: &Store,
    root: &Path,
    username: String,
    password_stdin: bool,
    existing: bool,
) -> Result<()> {
    ensure!(password_stdin, "supply the password with --password-stdin");
    ensure!(
        !username.trim().is_empty()
            && !username.contains(':')
            && !username.chars().any(char::is_control),
        "invalid registry username"
    );
    let mut password = String::new();
    io::stdin().read_to_string(&mut password)?;
    if password.ends_with('\n') {
        password.pop();
        if password.ends_with('\r') {
            password.pop();
        }
    }
    ensure!(!password.is_empty(), "registry password is empty");
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|error| anyhow::anyhow!("hash registry password: {error}"))?;
    let _lock = store.lock()?;
    let path = root.join("users.json");
    let mut users: Users = load_json(&path).context("read registry users")?;
    ensure!(
        !existing || users.contains_key(&username),
        "unknown registry user {username}"
    );
    users.insert(username.clone(), hash.to_string());
    save_json(&path, &users)?;
    println!("Registry user {username} saved");
    Ok(())
}

pub fn change_grant(
    store: &Store,
    root: &Path,
    username: String,
    repository: String,
    role: Option<Role>,
) -> Result<()> {
    ensure!(valid_repository(&repository), "invalid registry repository");
    let _lock = store.lock()?;
    let users: Users = load_json(&root.join("users.json")).context("read registry users")?;
    ensure!(
        users.contains_key(&username),
        "unknown registry user {username}"
    );
    let path = root.join("access.json");
    let mut grants: Grants = load_json(&path).context("read registry grants")?;
    let user_grants = grants.entry(username.clone()).or_default();
    if let Some(role) = role {
        user_grants.insert(repository.clone(), role);
    } else {
        ensure!(
            user_grants.remove(&repository).is_some(),
            "no grant for {username} on {repository}"
        );
        // Preserve the empty map so the account stays restricted after the last revoke.
    }
    save_json(&path, &grants)?;
    println!("Registry access updated for {username} on {repository}");
    Ok(())
}

pub fn authenticate(
    root: &Path,
    header: Option<&str>,
    require_grants: bool,
) -> Result<Option<Access>> {
    let Some((scheme, encoded)) = header.and_then(|value| value.split_once(' ')) else {
        return Ok(None);
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(None);
    }
    let Ok(bytes) = STANDARD.decode(encoded) else {
        return Ok(None);
    };
    let Some((name, password)) = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|value| value.split_once(':'))
    else {
        return Ok(None);
    };
    let users: Users = load_json(&root.join("users.json")).context("read registry users")?;
    let authenticated = users.get(name).is_some_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), hash.as_str())
            .is_ok()
    });
    if !authenticated {
        return Ok(None);
    }
    let mut grants: Grants =
        load_json(&root.join("access.json")).context("read registry grants")?;
    let access = match grants.remove(name) {
        Some(grants) => Access::Restricted(grants),
        None if require_grants => Access::Restricted(BTreeMap::new()),
        None => Access::Unrestricted,
    };
    Ok(Some(access))
}

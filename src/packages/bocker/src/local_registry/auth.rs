use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use base64::{Engine, engine::general_purpose::STANDARD};

use super::data::{load_json, save_json};
use crate::store::Store;

type Users = BTreeMap<String, String>;

pub fn add(store: &Store, root: &Path, username: String, password_stdin: bool) -> Result<()> {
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
    users.insert(username.clone(), hash.to_string());
    save_json(&path, &users)?;
    println!("Registry user {username} saved");
    Ok(())
}

pub fn authorized(root: &Path, header: Option<&str>) -> Result<bool> {
    let Some((scheme, encoded)) = header.and_then(|value| value.split_once(' ')) else {
        return Ok(false);
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(false);
    }
    let Ok(bytes) = STANDARD.decode(encoded) else {
        return Ok(false);
    };
    let Some((name, password)) = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|value| value.split_once(':'))
    else {
        return Ok(false);
    };
    let users: Users = load_json(&root.join("users.json")).context("read registry users")?;
    Ok(users.get(name).is_some_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), hash.as_str())
            .is_ok()
    }))
}

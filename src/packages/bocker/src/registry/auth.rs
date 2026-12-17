use std::{collections::BTreeMap, fs, io};

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use ureq::http::HeaderValue;

use crate::store::Store;

const FILE: &str = "registry-auth.json";

#[derive(Clone, Deserialize, Serialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    pub fn basic_header(&self) -> Result<HeaderValue> {
        let value = STANDARD.encode(format!("{}:{}", self.username, self.password));
        authorization_header("Basic", &value)
    }
}

pub fn authorization_header(scheme: &str, credential: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(&format!("{scheme} {credential}"))
        .context("invalid registry authentication response")?;
    value.set_sensitive(true);
    Ok(value)
}

fn read(store: &Store) -> Result<BTreeMap<String, Credentials>> {
    match fs::File::open(store.root.join(FILE)) {
        Ok(file) => serde_json::from_reader(file).context("read saved registry credentials"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error).context("open saved registry credentials"),
    }
}

pub fn get(store: &Store, endpoint: &str) -> Result<Option<Credentials>> {
    Ok(read(store)?.remove(endpoint))
}

fn write(store: &Store, saved: &BTreeMap<String, Credentials>) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(&store.root)?;
    serde_json::to_writer(file.as_file_mut(), saved)?;
    file.as_file().sync_all()?;
    file.persist(store.root.join(FILE))
        .context("save registry credentials")?;
    Ok(())
}

pub fn set(store: &Store, endpoint: String, credentials: Credentials) -> Result<()> {
    let _lock = store.lock()?;
    let mut saved = read(store)?;
    saved.insert(endpoint, credentials);
    write(store, &saved)
}

pub fn remove(store: &Store, endpoints: &[String]) -> Result<()> {
    let _lock = store.lock()?;
    let mut saved = read(store)?;
    let before = saved.len();
    for endpoint in endpoints {
        saved.remove(endpoint);
    }
    if saved.len() != before {
        write(store, &saved)?;
    }
    Ok(())
}

//! Logins that `bocker login` saves: in this computer's credential store, or
//! as readable text in `registry-auth.json` when there is none.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
};

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use ureq::http::HeaderValue;

use crate::credentials::{self, Problem};
use crate::store::Store;

const FILE: &str = "registry-auth.json";
/// The registries whose login is in the credential store. Without it, each
/// pull from Docker Hub would open the store, which can ask for a password.
const KEPT: &str = "registry-logins.json";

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

fn read<T: Default + DeserializeOwned>(store: &Store, name: &str) -> Result<T> {
    match fs::File::open(store.root.join(name)) {
        Ok(file) => serde_json::from_reader(file).context("read saved registry credentials"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error).context("open saved registry credentials"),
    }
}

fn write(store: &Store, name: &str, saved: &impl Serialize) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(&store.root)?;
    serde_json::to_writer(file.as_file_mut(), saved)?;
    file.as_file().sync_all()?;
    file.persist(store.root.join(name))
        .context("save registry credentials")?;
    Ok(())
}

type Text = BTreeMap<String, Credentials>;
type Kept = BTreeSet<String>;

/// Where the login for a registry is.
pub enum Saved {
    Nowhere,
    Text(Credentials),
    /// In the credential store: see `load`.
    Kept,
}

/// Finds the login for `endpoint` without opening the credential store. A
/// login saved as text is the newer one, because saving to the store removes
/// it.
pub fn find(store: &Store, endpoint: &str) -> Result<Saved> {
    if let Some(credentials) = read::<Text>(store, FILE)?.remove(endpoint) {
        return Ok(Saved::Text(credentials));
    }
    Ok(if read::<Kept>(store, KEPT)?.contains(endpoint) {
        Saved::Kept
    } else {
        Saved::Nowhere
    })
}

/// Reads a login from the credential store. When this session can't reach the
/// store, it says so and gives none, because the image may be public.
pub fn load(endpoint: &str) -> Result<Option<Credentials>> {
    match credentials::load(endpoint) {
        Ok(Some(login)) => serde_json::from_str(&login)
            .map(Some)
            .with_context(|| format!("read the saved login for {endpoint}")),
        Ok(None) => Ok(None),
        Err(Problem::Failed(reason)) => {
            bail!("can't read the login for {endpoint} from the credential store: {reason}")
        }
        Err(problem) => {
            eprintln!(
                "bocker: warning: going on without the saved login for {endpoint}, because the credential store can't be reached: {problem}"
            );
            Ok(None)
        }
    }
}

/// Saves a login in the credential store, or with a warning as text.
pub fn set(store: &Store, endpoint: String, credentials: Credentials) -> Result<()> {
    // Without the store lock, because the system may ask the user first.
    match credentials::save(&endpoint, serde_json::to_string(&credentials)?) {
        Ok(()) => {
            let _lock = store.lock()?;
            let mut kept: Kept = read(store, KEPT)?;
            if kept.insert(endpoint.clone()) {
                write(store, KEPT, &kept)?;
            }
            return remove_text(store, &[endpoint]);
        }
        Err(Problem::Declined) => {}
        Err(Problem::Unavailable(reason)) => {
            let place = if credentials::in_vm() {
                " in the Bocker VM"
            } else {
                ""
            };
            eprintln!(
                "bocker: warning: saving the password as readable text in {}{place}, because there is no credential store to use: {reason}. Set BOCKER_CREDENTIAL_STORE=file to choose this without a warning.",
                store.root.join(FILE).display()
            );
        }
        Err(Problem::Failed(reason)) => bail!(
            "the login is right, but wasn't saved: {reason}. To save it as readable text instead, set BOCKER_CREDENTIAL_STORE=file"
        ),
    }
    let _lock = store.lock()?;
    let mut saved: Text = read(store, FILE)?;
    saved.insert(endpoint, credentials);
    write(store, FILE, &saved)
}

fn remove_text(store: &Store, endpoints: &[String]) -> Result<()> {
    let mut saved: Text = read(store, FILE)?;
    let before = saved.len();
    saved.retain(|endpoint, _| !endpoints.contains(endpoint));
    if saved.len() != before {
        write(store, FILE, &saved)?;
    }
    Ok(())
}

pub fn remove(store: &Store, endpoints: &[String]) -> Result<()> {
    {
        let _lock = store.lock()?;
        remove_text(store, endpoints)?;
    }
    let kept: Kept = read(store, KEPT)?;
    for endpoint in endpoints {
        let forgotten = credentials::forget(endpoint);
        if !kept.contains(endpoint) {
            // Nothing to remove, as far as this store knows: a new Bocker VM
            // doesn't know the logins of the one before.
            continue;
        }
        if let Err(problem) = forgotten {
            bail!("the login for {endpoint} is still in the credential store: {problem}");
        }
        let _lock = store.lock()?;
        let mut kept: Kept = read(store, KEPT)?;
        kept.remove(endpoint);
        write(store, KEPT, &kept)?;
    }
    Ok(())
}

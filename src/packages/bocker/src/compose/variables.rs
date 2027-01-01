//! Where a Compose project's variables come from: the shell, and below it
//! the `.env` file or the `--env-file` files.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

use super::{dotenv, interpolate};

#[derive(Clone, Default)]
pub struct Variables {
    shell: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    warned: RefCell<BTreeSet<String>>,
    /// Leave the variables in the files as they are.
    pub raw: bool,
}

impl Variables {
    pub fn from_shell() -> Self {
        Self {
            shell: std::env::vars_os()
                .filter_map(|(name, value)| {
                    Some((name.into_string().ok()?, value.into_string().ok()?))
                })
                .collect(),
            ..Default::default()
        }
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.shell
            .get(name)
            .or_else(|| self.files.get(name))
            .cloned()
    }

    /// All variables.
    pub fn all(&self) -> BTreeMap<String, String> {
        let mut all = self.files.clone();
        all.extend(self.shell.clone());
        all
    }

    /// Sets a variable over every other source.
    pub fn set(&mut self, name: &str, value: &str) {
        self.shell.insert(name.to_owned(), value.to_owned());
    }

    pub fn expand(&self, text: &str) -> Result<String, interpolate::Failure> {
        let mut unset = Vec::new();
        let result = interpolate::substitute(text, &|name| self.get(name), &mut unset);
        self.warn(unset);
        result
    }

    /// Warns about each unset variable once.
    fn warn(&self, unset: Vec<String>) {
        for name in unset {
            let message = format!(
                "bocker: warning: The {name:?} variable is not set. Defaulting to a blank string."
            );
            if self.warned.borrow_mut().insert(name) {
                eprintln!("{message}");
            }
        }
    }

    /// Reads an environment file whose values may use these variables and
    /// those that `lookup` finds.
    pub fn read(
        &self,
        path: &Path,
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<BTreeMap<String, String>> {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let mut unset = Vec::new();
        let values = dotenv::parse(
            &text,
            &|name| self.get(name).or_else(|| lookup(name)),
            &mut unset,
        );
        self.warn(unset);
        values.with_context(|| format!("failed to read {}", path.display()))
    }

    /// Adds the files given with `--env-file`. Later ones win.
    pub fn add_files(&mut self, files: &[PathBuf]) -> Result<()> {
        for file in files {
            let file = std::path::absolute(file)?;
            ensure!(file.exists(), "couldn't find env file: {}", file.display());
            let values = self.read(&file, &|_| None)?;
            self.files.extend(values);
        }
        Ok(())
    }

    /// Adds the files of an `include` below what is already known. Later ones
    /// win over earlier ones.
    pub fn add_below(&mut self, files: &[PathBuf]) -> Result<()> {
        let mut below = self.clone();
        below.files.clear();
        below.add_files(files)?;
        for (name, value) in below.files {
            self.files.entry(name).or_insert(value);
        }
        Ok(())
    }

    /// Adds a folder's `.env`, if it has one, below what is already known.
    pub fn add_default(&mut self, directory: &Path) -> Result<()> {
        let file = directory.join(".env");
        if file.is_file() {
            for (name, value) in self.read(&file, &|_| None)? {
                self.files.entry(name).or_insert(value);
            }
        }
        Ok(())
    }

    /// The Compose files that `COMPOSE_FILE` names.
    pub fn compose_files(&self) -> Result<Vec<PathBuf>> {
        let Some(value) = self.get("COMPOSE_FILE").filter(|value| !value.is_empty()) else {
            return Ok(Vec::new());
        };
        if Path::new(&value).exists() {
            return Ok(vec![value.into()]);
        }
        let separator = self
            .get("COMPOSE_PATH_SEPARATOR")
            .filter(|separator| !separator.is_empty())
            .unwrap_or_else(|| ":".into());
        let files: Vec<PathBuf> = value.split(&separator).map(PathBuf::from).collect();
        ensure!(
            files.iter().all(|file| !file.as_os_str().is_empty()),
            "COMPOSE_FILE has an empty file name: {value:?}"
        );
        Ok(files)
    }
}

/// Reads a service's `env_file` entries into one map. Later files win.
pub fn service_files(
    variables: &Variables,
    files: Vec<(PathBuf, bool)>,
    environment: &BTreeMap<String, Option<String>>,
) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for (path, required) in files {
        match fs::metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if required {
                    bail!("env file {} not found", path.display());
                }
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("read env file {}", path.display()));
            }
        }
        let read = variables.read(&path, &|name| {
            environment
                .get(name)
                .cloned()
                .flatten()
                .or_else(|| values.get(name).cloned())
        })?;
        values.extend(read);
    }
    Ok(values)
}

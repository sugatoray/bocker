use super::{Container, Store, validate_name};
use anyhow::{Result, anyhow, ensure};
use sha2::{Digest, Sha256};
use std::{fmt, fs};

/// The error for a container that is not there.
#[derive(Debug)]
pub(crate) struct NoSuchContainer(String);

impl fmt::Display for NoSuchContainer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "container {} does not exist", self.0)
    }
}

impl std::error::Error for NoSuchContainer {}

pub(crate) fn new_id() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("generate container id: {e}"))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

impl Store {
    pub fn container_records(&self) -> Result<Vec<Container>> {
        let mut records = Vec::new();
        for entry in self.root.join("containers").read_dir()? {
            let entry = entry?;
            let key = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("invalid bundle key"))?;
            if key.starts_with('.') {
                continue;
            }
            validate_name(&key)?;
            let bytes = match fs::read(entry.path().join("container.json")) {
                Ok(bytes) => bytes,
                // Another process removed it after the folder was listed.
                Err(_) if !entry.path().exists() => continue,
                Err(error) => return Err(error.into()),
            };
            let mut record: Container = serde_json::from_slice(&bytes)?;
            // Older records have no ID. Derive it without modifying the store
            // on reads. A subsequent metadata write persists this same ID.
            if record.id.is_empty() {
                record.id = format!("{:x}", Sha256::digest(&bytes));
            }
            ensure!(
                record.id.len() == 64 && record.id.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid container ID for {key}"
            );
            record.key = key;
            records.push(record);
        }
        Ok(records)
    }

    pub(crate) fn resolve_container(&self, reference: &str) -> Result<Container> {
        let reference = reference.strip_prefix('/').unwrap_or(reference);
        validate_name(reference)?;
        let mut records = self.container_records()?;
        if let Some(i) = records
            .iter()
            .position(|r| r.id == reference)
            .or_else(|| records.iter().position(|r| r.name == reference))
        {
            return Ok(records.swap_remove(i));
        }
        let mut matches = records.into_iter().filter(|r| r.id.starts_with(reference));
        let record = matches
            .next()
            .ok_or_else(|| NoSuchContainer(reference.to_owned()))?;
        ensure!(
            matches.next().is_none(),
            "ambiguous container ID {reference}"
        );
        Ok(record)
    }

    /// The container whose folder is `key`. That is its first name, which
    /// another container can have after a rename.
    pub(crate) fn container_at(&self, key: &str) -> Result<Container> {
        let records = self.container_records()?;
        let record = records.into_iter().find(|record| record.key == key);
        record.ok_or_else(|| NoSuchContainer(key.to_owned()).into())
    }
}

impl Store {
    pub(super) fn check_name_available(&self, name: &str) -> Result<()> {
        validate_name(name)?;
        ensure!(
            !self
                .container_records()?
                .iter()
                .any(|r| r.name == name || r.id == name),
            "container {name} already exists"
        );
        Ok(())
    }

    pub fn rename_container(&self, reference: &str, target: &str) -> Result<()> {
        let _guard = self.lock()?;
        let mut container = self.resolve_container(reference)?;
        let target = target.strip_prefix('/').unwrap_or(target);
        self.check_name_available(target)?;
        let old = std::mem::replace(&mut container.name, target.to_owned());
        // Keep the OCI runtime key and monitor paths pinned throughout a live rename.
        self.save_record(&container)?;
        self.container_event(&container, "rename", &[("oldName", format!("/{old}"))]);
        Ok(())
    }

    /// Atomically rewrites a container record. The caller holds the store lock.
    pub(crate) fn save_record(&self, container: &Container) -> Result<()> {
        let bundle = self.bundle(&container.key)?;
        let mut file = tempfile::NamedTempFile::new_in(&bundle)?;
        serde_json::to_writer(file.as_file_mut(), container)?;
        file.as_file().sync_all()?;
        file.persist(bundle.join("container.json"))?;
        Ok(())
    }
}

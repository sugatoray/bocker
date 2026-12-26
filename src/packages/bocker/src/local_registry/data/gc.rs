use super::{Catalog, DOCKER_INDEX, Data, OCI_INDEX, Repository, manifest_dependencies};
use crate::image::reference::validate_digest;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
};

impl Data {
    pub fn collect_garbage(&self, dry_run: bool) -> Result<(usize, u64)> {
        let mut catalog = self.index()?;
        let mut updated = Catalog::default();
        let mut live = BTreeSet::new();
        for (name, repo) in &catalog.repositories {
            if repo.tags.is_empty() {
                continue;
            }
            let retained = self
                .reachable(repo)
                .with_context(|| format!("check registry repository {name}"))?;
            live.extend(
                retained
                    .blobs
                    .iter()
                    .chain(retained.manifests.keys())
                    .cloned(),
            );
            updated.repositories.insert(name.clone(), retained);
        }

        let directory = self.root.join("blobs/sha256");
        let mut candidates = Vec::new();
        let mut bytes = 0_u64;
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let digest = format!("sha256:{}", entry.file_name().to_string_lossy());
            if validate_digest(&digest).is_ok()
                && !live.contains(&digest)
                && entry.file_type()?.is_file()
            {
                bytes = bytes
                    .checked_add(entry.metadata()?.len())
                    .context("garbage collection byte count exceeds u64")?;
                candidates.push(entry.path());
            }
        }

        if !dry_run {
            // Make the pruned catalog durable before unlinking any files. If
            // cleanup is interrupted, the next run can sweep leftover blobs.
            self.update_index(&mut catalog, updated)?;
            File::open(&self.root)?.sync_all()?;
            for path in &candidates {
                fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
            }
            File::open(directory)?.sync_all()?;
        }
        Ok((candidates.len(), bytes))
    }

    fn reachable(&self, repo: &Repository) -> Result<Repository> {
        let mut retained = Repository {
            tags: repo.tags.clone(),
            ..Repository::default()
        };
        let mut pending: Vec<_> = repo.tags.values().map(|tag| tag.digest.clone()).collect();
        while let Some(digest) = pending.pop() {
            if retained.manifests.contains_key(&digest) {
                continue;
            }
            let manifest = repo
                .manifests
                .get(&digest)
                .with_context(|| format!("missing manifest {digest}"))?;
            let bytes = fs::read(self.blob_path(&digest)?)
                .with_context(|| format!("read manifest {digest}"))?;
            ensure!(
                bytes.len() as u64 == manifest.size
                    && format!("sha256:{:x}", Sha256::digest(&bytes)) == digest,
                "invalid bytes for manifest {digest}"
            );
            let document = serde_json::from_slice(&bytes)
                .with_context(|| format!("parse manifest {digest}"))?;
            let dependencies = manifest_dependencies(&document, &manifest.media_type)
                .with_context(|| format!("check descriptors for manifest {digest}"))?;
            let index = matches!(manifest.media_type.as_str(), OCI_INDEX | DOCKER_INDEX);
            for (child, size) in dependencies {
                if index {
                    ensure!(
                        repo.manifests
                            .get(child)
                            .is_some_and(|entry| entry.size == size),
                        "missing or invalid child manifest {child}"
                    );
                    pending.push(child.to_owned());
                } else {
                    ensure!(
                        repo.blobs.contains(child)
                            && self.blob_path(child)?.metadata().is_ok_and(|metadata| {
                                metadata.is_file() && metadata.len() == size
                            }),
                        "missing or invalid blob {child}"
                    );
                    retained.blobs.insert(child.to_owned());
                }
            }
            retained.manifests.insert(digest, manifest.clone());
        }
        Ok(retained)
    }
}

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Write},
    path::PathBuf,
};

use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::store::{Image, Store};

#[derive(Args)]
pub struct Save {
    /// Write the archive to a file instead of stdout
    #[arg(short, long)]
    output: Option<PathBuf>,
    #[arg(required = true)]
    images: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Entry {
    config: String,
    repo_tags: BTreeSet<String>,
    layers: Vec<String>,
}

fn append_bytes(archive: &mut tar::Builder<impl Write>, path: &str, bytes: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    header.set_cksum();
    archive.append_data(&mut header, path, bytes)?;
    Ok(())
}

fn write_archive(store: &Store, refs: &[String], output: impl Write) -> Result<()> {
    let _lock = store.lock()?;
    let index = store.index()?;

    // Resolve all arguments before writing the first tar entry.
    let mut selected: BTreeMap<&str, (&Image, BTreeSet<String>)> = BTreeMap::new();
    for name in refs {
        let image = index.resolve(name)?;
        let (_, tags) = selected
            .entry(&image.id)
            .or_insert_with(|| (image, BTreeSet::new()));
        if index.tags.contains_key(name) {
            tags.insert(name.clone());
        } else {
            let latest = format!("{name}:latest");
            if index.tags.contains_key(&latest) {
                tags.insert(latest);
            }
        }
    }

    let mut archive = tar::Builder::new(output);
    let mut entries = Vec::with_capacity(selected.len());
    let mut written = BTreeSet::new();
    for (_, (image, repo_tags)) in selected {
        let bytes = store.image_config(image)?;
        let config = format!("{:x}.json", Sha256::digest(&bytes));
        if written.insert(config.clone()) {
            append_bytes(&mut archive, &config, &bytes)?;
        }

        let mut layers = Vec::with_capacity(image.layers.len());
        for digest in &image.layers {
            let path = format!("{digest}/layer.tar");
            if written.insert(path.clone()) {
                let mut file = File::open(store.layer(digest))
                    .with_context(|| format!("open image layer {digest}"))?;
                archive.append_file(&path, &mut file)?;
            }
            layers.push(path);
        }
        entries.push(Entry {
            config,
            repo_tags,
            layers,
        });
    }
    append_bytes(
        &mut archive,
        "manifest.json",
        &serde_json::to_vec(&entries)?,
    )?;
    archive.into_inner()?.flush()?;
    Ok(())
}

pub fn save(store: &Store, options: Save) -> Result<()> {
    if let Some(output) = options.output {
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let mut archive = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("create temporary archive in {}", parent.display()))?;
        write_archive(store, &options.images, archive.as_file_mut())?;
        archive
            .persist(&output)
            .with_context(|| format!("write {}", output.display()))?;
    } else {
        write_archive(store, &options.images, io::stdout().lock())?;
    }
    Ok(())
}

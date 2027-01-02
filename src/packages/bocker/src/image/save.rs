use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    image::load,
    image::platform::ImagePlatform,
    image::reference::normalized_name,
    store::{Image, Store},
};

#[derive(Args)]
pub struct Save {
    /// Write the archive to a file instead of stdout
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Choose the output archive format
    #[arg(long, value_enum, default_value = "docker")]
    format: Format,
    /// Save only images for these platforms (OS/ARCH[/VARIANT], separated by
    /// commas)
    #[arg(long, value_delimiter = ',')]
    platform: Vec<String>,
    #[arg(required = true)]
    images: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Docker,
    Oci,
}

pub type SelectedImages<'a> = BTreeMap<&'a str, (&'a Image, BTreeSet<String>)>;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Entry {
    config: String,
    repo_tags: BTreeSet<String>,
    layers: Vec<String>,
}

pub fn append_bytes(
    archive: &mut tar::Builder<impl Write>,
    path: &str,
    bytes: &[u8],
) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(bytes.len() as u64);
    header.set_cksum();
    archive.append_data(&mut header, path, bytes)?;
    Ok(())
}

fn write_archive(
    store: &Store,
    refs: &[String],
    platforms: &[ImagePlatform<'_>],
    format: Format,
    output: impl Write,
) -> Result<()> {
    let _lock = store.lock()?;
    let index = store.index()?;

    // Resolve all arguments before writing the first tar entry.
    let mut selected = SelectedImages::new();
    for name in refs {
        let resolved = index.resolve_reference(name)?;
        let image = resolved.image;
        if !platforms.is_empty() {
            ImagePlatform::require(&image.config, name, platforms)?;
        }
        let (_, tags) = selected
            .entry(&image.id)
            .or_insert_with(|| (image, BTreeSet::new()));
        if let Some(tag) = resolved.reference {
            tags.insert(normalized_name(tag).into_owned());
        }
    }

    match format {
        Format::Docker => write_docker(store, selected, output),
        Format::Oci => load::write(store, selected, output),
    }
}

fn write_docker(store: &Store, selected: SelectedImages<'_>, output: impl Write) -> Result<()> {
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

/// Writes a Docker image archive of `refs`, as `bocker save` does.
pub(crate) fn write_docker_archive(
    store: &Store,
    refs: &[String],
    output: impl Write,
) -> Result<()> {
    write_archive(store, refs, &[], Format::Docker, output)
}

pub fn save(store: &Store, options: Save) -> Result<()> {
    let platforms = options.platform.iter().filter(|name| !name.is_empty());
    let platforms = platforms
        .map(|name| ImagePlatform::parse(name))
        .collect::<Result<Vec<_>>>()?;
    write_output(options.output.as_deref(), |writer| {
        write_archive(store, &options.images, &platforms, options.format, writer)
    })
}

pub(crate) fn output_parent(output: &Path) -> &Path {
    output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub(crate) fn write_output(
    output: Option<&Path>,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    if let Some(output) = output {
        let parent = output_parent(output);
        let mut archive = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("create temporary archive in {}", parent.display()))?;
        write(archive.as_file_mut())?;
        archive
            .persist(output)
            .with_context(|| format!("write {}", output.display()))?;
    } else {
        write(&mut io::stdout().lock())?;
    }
    Ok(())
}

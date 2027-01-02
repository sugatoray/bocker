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
    image::index::{Part, is_for},
    image::load,
    image::platform::ImagePlatform,
    image::reference::normalized_name,
    store::{Image, Index, ResolvedImage, Store},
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

/// What to save, by digest or image ID.
pub type SelectedImages<'a> = BTreeMap<&'a str, Selected<'a>>;

pub struct Selected<'a> {
    /// The image, or the one of a multi-platform image that a Docker archive
    /// names.
    pub image: &'a Image,
    pub tags: BTreeSet<String>,
    pub content: Content<'a>,
}

pub enum Content<'a> {
    Image,
    /// One platform of a multi-platform image.
    Part(&'a Part),
    /// A multi-platform image by its digest, with these parts.
    Index(&'a str, Vec<&'a Part>),
}

impl Selected<'_> {
    pub fn layers(&self) -> &[String] {
        let part = match &self.content {
            Content::Image => None,
            Content::Part(part) => Some(*part),
            Content::Index(_, parts) => parts.iter().copied().find(|part| part.is(&self.image.id)),
        };
        part.map_or(&self.image.layers, |part| &part.layers)
    }
}

/// An image in the `manifest.json` of a Docker archive.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Entry {
    pub config: String,
    pub repo_tags: BTreeSet<String>,
    pub layers: Vec<String>,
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
        let (key, image, content) = choose(&index, &resolved, name, platforms)?;
        let chosen = selected.entry(key).or_insert_with(|| Selected {
            image,
            tags: BTreeSet::new(),
            content,
        });
        if let Some(tag) = resolved.reference {
            chosen.tags.insert(normalized_name(tag).into_owned());
        }
    }

    let only_images = selected
        .values()
        .all(|selected| matches!(selected.content, Content::Image));
    match format {
        Format::Docker if only_images => write_docker(store, selected, output),
        Format::Docker => load::write(store, &index, selected, true, output),
        Format::Oci => load::write(store, &index, selected, false, output),
    }
}

/// What to save of an image for `platforms`, or for all if there are none.
fn choose<'a>(
    index: &'a Index,
    found: &ResolvedImage<'a>,
    name: &str,
    platforms: &[ImagePlatform<'_>],
) -> Result<(&'a str, &'a Image, Content<'a>)> {
    let Some((digest, whole)) = index.whole(found) else {
        if !platforms.is_empty() {
            ImagePlatform::require(&found.image.config, name, platforms)?;
        }
        return Ok((&found.image.id, found.image, Content::Image));
    };
    let image = |part: &Part| index.images.get(part.image.as_ref()?);
    let chosen: Vec<&Part> = whole
        .parts
        .iter()
        .filter(|part| {
            image(part).is_some_and(|image| {
                platforms.is_empty() || platforms.iter().any(|platform| is_for(image, platform))
            })
        })
        .collect();
    let first = chosen
        .first()
        .with_context(|| ImagePlatform::missing(name, platforms).to_string())?;
    let first = chosen
        .iter()
        .find(|part| part.is(&found.image.id))
        .unwrap_or(first);
    let image = image(first).expect("the image was found above");
    if platforms.len() == 1 {
        return Ok((first.digest(), image, Content::Part(first)));
    }
    let parts = whole.parts.iter().filter(|part| {
        let about = part.attests();
        part.is_stored()
            && (chosen.iter().any(|chosen| chosen.digest() == part.digest())
                || about.is_some_and(|about| chosen.iter().any(|chosen| chosen.digest() == about))
                || platforms.is_empty())
    });
    Ok((digest, image, Content::Index(digest, parts.collect())))
}

fn write_docker(store: &Store, selected: SelectedImages<'_>, output: impl Write) -> Result<()> {
    let mut archive = tar::Builder::new(output);
    let mut entries = Vec::with_capacity(selected.len());
    let mut written = BTreeSet::new();
    for (
        _,
        Selected {
            image,
            tags: repo_tags,
            ..
        },
    ) in selected
    {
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
    platforms: &[ImagePlatform<'_>],
    output: impl Write,
) -> Result<()> {
    write_archive(store, refs, platforms, Format::Docker, output)
}

/// Whether the image that was found has one of the platforms, or any if there
/// are none.
pub(crate) fn provides(
    index: &Index,
    found: &ResolvedImage<'_>,
    platforms: &[ImagePlatform<'_>],
) -> bool {
    choose(index, found, "", platforms).is_ok()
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

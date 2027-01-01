//! `pull` and `load`: images from other places.

use std::{fs::File, path::PathBuf};

use anyhow::{Context, Result};
use clap::Args;

use crate::{
    image::platform::ImagePlatform,
    image::reference::{Reference, is_explicit_id},
    registry,
    store::Store,
};

#[derive(Args)]
pub struct PullOptions {
    /// Pull all tagged images of the repository
    #[arg(short, long)]
    all_tags: bool,
    #[arg(long)]
    insecure_registry: bool,
    /// Select OS/ARCH[/VARIANT] from a multi-platform image
    #[arg(long)]
    platform: Option<String>,
    /// Print only the image's name
    #[arg(short, long)]
    quiet: bool,
    image: String,
}

impl PullOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        let report = |pulled: &str| {
            if !self.quiet {
                println!("Pulled {pulled}");
            }
        };
        let platform = self.platform.as_deref();
        let insecure = self.insecure_registry;
        let name = if self.all_tags {
            registry::pull_all(store, &self.image, insecure, platform, report)?
        } else {
            let pulled = registry::pull(store, &self.image, insecure, platform)?;
            report(&pulled);
            Reference::parse(&pulled)?.canonical()
        };
        if self.quiet {
            println!("{name}");
        }
        Ok(())
    }
}

#[derive(Args)]
pub struct LoadOptions {
    #[arg(short, long)]
    input: Option<PathBuf>,
    /// Select an image platform as OS/ARCH[/VARIANT]
    #[arg(long)]
    platform: Option<String>,
    /// Accepted as in Docker. Bocker shows no progress to leave out.
    #[arg(short, long)]
    #[expect(dead_code)]
    quiet: bool,
}

impl LoadOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        let platform = self
            .platform
            .as_deref()
            .map(ImagePlatform::parse)
            .transpose()?;
        let loaded = match self.input {
            Some(path) => store.load(
                File::open(&path).with_context(|| format!("open {}", path.display()))?,
                platform.as_ref(),
            )?,
            None => store.load(std::io::stdin().lock(), platform.as_ref())?,
        };
        for reference in loaded {
            let kind = if is_explicit_id(&reference) {
                "image ID"
            } else {
                "image"
            };
            println!("Loaded {kind}: {reference}");
        }
        Ok(())
    }
}

//! `pull`, `push` and `load`: images from and to other places.

use std::{fs::File, path::PathBuf};

use anyhow::{Context, Result};
use clap::Args;

use crate::{image::platform::ImagePlatform, registry, store::Store};

#[derive(Args)]
pub struct PullOptions {
    #[arg(long)]
    insecure_registry: bool,
    /// Select OS/ARCH[/VARIANT] from a multi-platform image
    #[arg(long)]
    platform: Option<String>,
    image: String,
}

impl PullOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        let pulled = registry::pull(
            store,
            &self.image,
            self.insecure_registry,
            self.platform.as_deref(),
        )?;
        println!("Pulled {pulled}");
        Ok(())
    }
}

pub fn push(store: &Store, options: registry::Push) -> Result<()> {
    let (reference, digest) = registry::push(store, options)?;
    println!("Pushed {reference} ({digest})");
    Ok(())
}

#[derive(Args)]
pub struct LoadOptions {
    #[arg(short, long)]
    input: Option<PathBuf>,
    /// Select an image platform as OS/ARCH[/VARIANT]
    #[arg(long)]
    platform: Option<String>,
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
            println!("Loaded image: {reference}");
        }
        Ok(())
    }
}

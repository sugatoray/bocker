//! `build`: an image from a Dockerfile.

use std::{fs, io};

use anyhow::{Context, Result};

use crate::{
    builder::{self, Build, context::read_stdin},
    store::Store,
};

pub fn build(store: &Store, mut options: Build) -> Result<()> {
    if let Some(file) = &options.iidfile {
        // No ID of an earlier build stays if this one fails.
        match fs::remove_file(file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("remove {}", file.display()));
            }
            _ => {}
        }
    }
    let _files = read_stdin(store, &mut options, io::stdin().lock())?;
    let id = builder::build_id(store, &options)?;
    if let Some(file) = &options.iidfile {
        fs::write(file, &id)
            .with_context(|| format!("writing image ID file {}", file.display()))?;
    }
    if options.quiet {
        println!("{id}");
    } else {
        println!("Built {}", builder::name(&options, id)?);
    }
    Ok(())
}

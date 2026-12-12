use crate::{image::size_text, image_prune::Filters, store::Store};
use anyhow::Result;
use clap::Args;
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};

#[derive(Args)]
pub struct Prune {
    /// Skip confirmation
    #[arg(short, long)]
    force: bool,
    /// Limit by creation time or labels (until=, label=, label!=)
    #[arg(long)]
    filter: Vec<String>,
}

impl Store {
    pub fn prune_containers(&self, options: Prune) -> Result<()> {
        let filters = Filters::parse(&options.filter)?;
        let mut out = io::stdout().lock();
        if !options.force {
            writeln!(out, "WARNING! This will remove all stopped containers.")?;
            write!(out, "Are you sure you want to continue? [y/N] ")?;
            out.flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                return Ok(());
            }
        }
        let guard = self.lock()?;
        let mut records = self.container_records()?;
        records.sort_by(|a, b| a.name.cmp(&b.name));
        let mut reclaimed = 0u64;
        let mut deleted = Vec::new();
        for record in records {
            if !filters.matches_container(&record) {
                continue;
            }
            let name = &record.name;
            let bundle = self.bundle(name)?;
            if self.root.join("runtime").join(name).exists()
                && self.state(name)?["status"] != "stopped"
            {
                continue;
            }
            let size = allocated(&bundle, &mut HashSet::new())?;
            self.remove_locked(name)?;
            reclaimed = reclaimed.saturating_add(size);
            deleted.push(record.name);
        }
        drop(guard);
        if !deleted.is_empty() {
            writeln!(out, "Deleted Containers:")?;
            for name in deleted {
                writeln!(out, "{name}")?;
            }
            writeln!(out)?;
        }
        writeln!(out, "Total reclaimed space: {}", size_text(reclaimed, true))?;
        Ok(())
    }
}

// Count allocated blocks once per inode. Never traverse symlinks in a container.
fn allocated(path: &Path, seen: &mut HashSet<(u64, u64)>) -> Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.nlink() > 1 && !seen.insert((meta.dev(), meta.ino())) {
        return Ok(0);
    }
    let mut total = meta.blocks().saturating_mul(512);
    if meta.is_dir() {
        for entry in path.read_dir()? {
            total = total.saturating_add(allocated(&entry?.path(), seen)?);
        }
    }
    Ok(total)
}

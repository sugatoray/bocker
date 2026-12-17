use crate::{image::prune::Filters, image::size_text, store::Store};
use anyhow::Result;
use clap::Args;
use std::io::{self, Write};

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
        let (deleted, reclaimed) = self.prune_containers_matching(&filters)?;
        if !deleted.is_empty() {
            writeln!(out, "Deleted Containers:")?;
            for name in deleted {
                writeln!(out, "{name}")?;
            }
            writeln!(out)?;
        }
        writeln!(
            out,
            "Total reclaimed space: {}",
            reclaimed
                .map(|n| size_text(n, true))
                .unwrap_or_else(|| "unknown".into())
        )?;
        Ok(())
    }

    /// Removes the stopped containers the filters match and returns their IDs
    /// and the space their own changes took, when every image was found.
    pub(crate) fn prune_containers_matching(
        &self,
        filters: &Filters,
    ) -> Result<(Vec<String>, Option<u64>)> {
        let _guard = self.lock()?;
        let mut records = self.container_records()?;
        records.sort_by(|a, b| a.name.cmp(&b.name));
        let mut reclaimed = Some(0u64);
        let index = self.index()?;
        let mut deleted = Vec::new();
        for record in records {
            if !filters.matches_container(&record) {
                continue;
            }
            let name = &record.key;
            if self.root.join("runtime").join(name).exists()
                && self.state(name)?["status"] != "stopped"
            {
                continue;
            }
            let size = index
                .images
                .get(&record.image_id)
                .map(|image| crate::containers::files::writable_size(self, &record, image))
                .transpose()?;
            self.remove_locked(name, false)?;
            reclaimed = reclaimed
                .zip(size)
                .map(|(total, n)| total.saturating_add(n));
            deleted.push(record.id);
        }
        Ok((deleted, reclaimed))
    }
}

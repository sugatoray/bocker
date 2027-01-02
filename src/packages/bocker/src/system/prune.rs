//! `bocker system prune`: every other prune command in one.

use std::io::{self, Write};

use anyhow::Result;
use clap::Args;

use super::commands::human_size;
use crate::{
    builder::cache,
    image::{Label, prune::Filters},
    store::Store,
};

#[derive(Args)]
pub struct Options {
    /// Remove all unused images, not only untagged ones
    #[arg(short, long)]
    all: bool,
    /// Skip the confirmation prompt
    #[arg(short, long)]
    force: bool,
    /// Also remove unused anonymous volumes
    #[arg(long)]
    volumes: bool,
    /// Limit what is removed by creation time or labels (until=, label=, label!=)
    #[arg(long)]
    filter: Vec<String>,
}

fn warning(options: &Options) -> String {
    let mut text = String::from(
        "WARNING! This will remove:\n  - all stopped containers\n  \
         - all networks not used by at least one container\n",
    );
    if options.volumes {
        text.push_str("  - all anonymous volumes not used by at least one container\n");
    }
    text.push_str(if options.all {
        "  - all images without at least one container associated to them\n  - all build cache\n"
    } else {
        "  - all dangling images\n  - unused build cache\n"
    });
    if !options.filter.is_empty() {
        text.push_str("\n  Items to be pruned will be filtered with:\n");
        for filter in &options.filter {
            text.push_str(&format!("  - {filter}\n"));
        }
    }
    text.push_str("\nAre you sure you want to continue? [y/N] ");
    text
}

fn section(
    out: &mut impl Write,
    title: &str,
    lines: impl IntoIterator<Item = String>,
) -> Result<()> {
    let mut lines = lines.into_iter().peekable();
    if lines.peek().is_some() {
        writeln!(out, "{title}:")?;
        for line in lines {
            writeln!(out, "{line}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

pub fn prune(store: &Store, options: &Options) -> Result<i32> {
    // Check every filter before anything is removed.
    let filters = Filters::parse(&options.filter)?;
    let caches = cache::Filters::parse(&options.filter)?;
    let (mut include, mut exclude) = (Vec::new(), Vec::new());
    for filter in &options.filter {
        match filter.split_once('=') {
            Some(("label", value)) => include.push(Label::parse(value)?),
            Some(("label!", value)) => exclude.push(Label::parse(value)?),
            // Volumes record no time that `until` could use.
            _ if options.volumes => {
                eprintln!(r#"bocker: the "until" filter is not supported with "--volumes""#);
                return Ok(1);
            }
            _ => {}
        }
    }
    let mut out = io::stdout().lock();
    if !options.force {
        write!(out, "{}", warning(options))?;
        out.flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            writeln!(out)?;
            return Ok(0);
        }
    }

    // Containers go first, so that what only they used is unused next.
    let (containers, mut reclaimed) = store.prune_containers_matching(&filters)?;
    section(&mut out, "Deleted Containers", containers)?;
    section(
        &mut out,
        "Deleted Networks",
        store.prune_networks(&filters)?,
    )?;
    let mut add = |size: u64| reclaimed = reclaimed.map(|total| total.saturating_add(size));
    if options.volumes {
        let (volumes, size) = store.prune_volumes(false, &include, &exclude)?;
        section(&mut out, "Deleted Volumes", volumes)?;
        add(size);
    }
    let (untagged, deleted, size) =
        crate::image::prune::prune_images(store, options.all, &filters)?;
    let images = untagged
        .into_iter()
        .map(|tag| format!("untagged: {tag}"))
        .chain(deleted.into_iter().map(|id| format!("deleted: {id}")));
    section(&mut out, "Deleted Images", images)?;
    add(size);
    let (entries, size) = cache::prune(&store.root, &caches)?;
    section(&mut out, "Deleted build cache objects", entries)?;
    add(size);
    // Unknown when the image of a removed container was gone.
    writeln!(
        out,
        "Total reclaimed space: {}",
        reclaimed.map_or_else(|| "unknown".into(), human_size)
    )?;
    Ok(0)
}

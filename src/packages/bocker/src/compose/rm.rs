//! `compose rm`: removes the stopped containers of the services.

use std::{
    io::{self, Write},
    path::PathBuf,
};

use anyhow::Result;
use clap::Args;

use super::{
    dry_run,
    lifecycle::{self, Order},
    owned::active,
    project::Loaded,
    say,
};
use crate::store::Store;

#[derive(Args)]
pub struct Rm {
    // `-f` doesn't ask here, so the project's file has only its long form.
    #[arg(long, id = "file", value_name = "FILE", hide = true)]
    _file: Vec<PathBuf>,
    /// Don't ask before the removal
    #[arg(short, long)]
    force: bool,
    /// Stop the containers first
    #[arg(short, long)]
    stop: bool,
    /// Remove the anonymous volumes of the containers too
    #[arg(short, long)]
    volumes: bool,
    services: Vec<String>,
}

fn confirm() -> Result<bool> {
    let mut out = io::stdout();
    write!(out, "Are you sure? [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

pub fn run(store: &Store, loaded: &Loaded, options: &Rm) -> Result<()> {
    let containers = lifecycle::containers(store, loaded, &options.services, Order::Dependents)?;
    let mut stopped = Vec::with_capacity(containers.len());
    for container in containers {
        if active(store, &container)? {
            if !options.stop {
                continue;
            }
            if !dry_run() {
                store.stop_or_restart(&container.name, None, None, false)?;
            }
            say(format_args!("Container {} Stopped", container.name));
        }
        stopped.push(container.name);
    }
    if stopped.is_empty() {
        say(format_args!("No stopped containers"));
        return Ok(());
    }
    println!("Going to remove {}", stopped.join(", "));
    if !options.force && !confirm()? {
        return Ok(());
    }
    for name in stopped {
        if !dry_run() {
            store.remove_container(&name, false, options.volumes)?;
        }
        say(format_args!("Container {name} Removed"));
    }
    Ok(())
}

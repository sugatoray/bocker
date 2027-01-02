//! `compose pull`: the images of the services from their registries.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};

use super::{dry_run, model::order, project::Loaded, quiet, up::would_pull};
use crate::{
    registry::{self, PullPolicy},
    store::Store,
};

#[derive(Clone, Copy, ValueEnum)]
enum Policy {
    Missing,
    Always,
}

#[derive(Args)]
pub struct Pull {
    /// Leave out the images of services with a build
    #[arg(long)]
    ignore_buildable: bool,
    /// Go on after an image that can't be pulled
    #[arg(long)]
    ignore_pull_failures: bool,
    /// Pull for the services that the named ones depend on too
    #[arg(long)]
    include_deps: bool,
    /// Pull all images, or the missing ones [default: what each service says]
    #[arg(long, value_enum)]
    policy: Option<Policy>,
    /// Don't print the pulled images
    #[arg(short, long)]
    quiet: bool,
    services: Vec<String>,
}

pub fn run(store: &Store, mut loaded: Loaded, options: &Pull) -> Result<()> {
    loaded.project.activate(&options.services);
    let project = &loaded.project;
    project.require(&options.services)?;
    let selected: Vec<&str> = if options.services.is_empty() {
        project.services.keys().map(String::as_str).collect()
    } else if options.include_deps {
        order(project, &options.services)?
    } else {
        options.services.iter().map(String::as_str).collect()
    };
    let mut seen = BTreeSet::new();
    let mut unpublished = Vec::new();
    for service in selected {
        let config = &project.services[service];
        let Some(image) = &config.image else { continue };
        // As in Docker, these images come from somewhere else.
        let elsewhere = matches!(config.pull_policy.as_deref(), Some("never" | "build"));
        if (elsewhere && options.policy.is_none())
            || (options.ignore_buildable && config.build.is_some())
            || !seen.insert((image, &config.platform))
        {
            continue;
        }
        let platform = config.platform.as_deref();
        let quiet = options.quiet || quiet();
        let pulled = match options.policy {
            _ if dry_run() => would_pull(
                store,
                image,
                match options.policy {
                    Some(Policy::Missing) => PullPolicy::Missing,
                    _ => PullPolicy::Always,
                },
                platform,
            ),
            Some(Policy::Missing) => {
                registry::ensure_image(store, image, PullPolicy::Missing, false, platform, quiet)
            }
            _ => registry::pull(store, image, false, platform).map(|name| {
                if !quiet {
                    println!("{service}: Pulled {name}");
                }
            }),
        };
        if let Err(error) = pulled.with_context(|| format!("pull {image}")) {
            if config.build.is_some() {
                unpublished.push(service);
            } else if !options.ignore_pull_failures {
                return Err(error);
            }
            eprintln!("bocker: {service}: {error:#}");
        }
    }
    if !unpublished.is_empty() {
        let services = unpublished.join(" ");
        eprintln!("bocker: warning: build these images with: bocker compose build {services}");
        if !options.ignore_pull_failures {
            bail!("could not pull the images of: {services}");
        }
    }
    Ok(())
}

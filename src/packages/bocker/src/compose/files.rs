//! `compose cp`, `export`, `commit`, `attach` and `push`: the files, output
//! and images of services that have been started or built.

use std::{cmp::Reverse, ffi::OsString, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;

use super::{
    dry_run,
    members::{Member, not_running},
    model::order,
    project::Loaded,
    say,
};
use crate::{
    containers::{
        self, Container,
        files::{self, CommitOptions, Operand},
    },
    registry,
    store::Store,
};

#[derive(Args)]
pub struct Cp {
    /// Include the containers that `compose run` made
    #[arg(long)]
    all: bool,
    /// Preserve source UID and GID where the rootless mapping permits it
    #[arg(short, long)]
    archive: bool,
    /// Follow a symlink at the source path
    #[arg(short = 'L', long)]
    follow_link: bool,
    /// The container of the service with this number [default: all of them, or
    /// the first to copy from]
    #[arg(long)]
    index: Option<u32>,
    /// SERVICE:PATH, a path on the host, or - for a tar archive
    source: OsString,
    /// SERVICE:PATH, a path on the host, or - for a tar archive
    destination: OsString,
}

#[derive(Args)]
pub struct Export {
    /// The container of the service with this number [default: the first]
    #[arg(long)]
    index: Option<u32>,
    /// Write to a file instead of stdout
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
    service: String,
}

#[derive(Args)]
pub struct Commit {
    // `-p` pauses here, so the project's name has only its long form.
    #[arg(long, id = "project_name", value_name = "PROJECT_NAME", hide = true)]
    _project_name: Option<String>,
    /// The container of the service with this number [default: the first]
    #[arg(long)]
    index: Option<u32>,
    #[command(flatten)]
    options: CommitOptions,
    service: String,
    repository: Option<String>,
}

#[derive(Args)]
pub struct Attach {
    /// The container of the service with this number [default: the first]
    #[arg(long)]
    index: Option<u32>,
    #[command(flatten)]
    options: containers::AttachOptions,
    service: String,
}

#[derive(Args)]
pub struct Push {
    /// Push the images of the services' dependencies too
    #[arg(long)]
    include_deps: bool,
    /// Skip the images that are not on this computer
    #[arg(long)]
    ignore_missing: bool,
    // Docker has deprecated it, and hides it too.
    #[arg(long, hide = true)]
    ignore_push_failures: bool,
    /// Push over plain HTTP, to a registry on this computer
    #[arg(long)]
    insecure_registry: bool,
    /// Accepted as in Docker. Bocker shows no progress of the layers
    #[arg(short = 'q', long = "quiet")]
    _quiet: bool,
    pub(super) services: Vec<String>,
}

/// The containers of a service, or the one with the number `index`: its own in
/// the order of their numbers, and those of `compose run` from the newest to
/// the oldest. As in Docker, 0 is no number.
fn containers_of(
    store: &Store,
    loaded: &Loaded,
    service: &str,
    index: Option<u32>,
) -> Result<(Vec<Container>, Vec<Container>)> {
    let (mut own, mut others): (Vec<_>, Vec<_>) = loaded
        .members(store, &[service.to_owned()])?
        .into_iter()
        .partition(|member| !member.oneoff);
    if let Some(index) = index.filter(|index| *index > 0) {
        own.retain(|member| member.number == index.to_string());
        others.clear();
    }
    own.sort_by_key(|member| member.number.parse().unwrap_or(u32::MAX));
    others.sort_by_key(|member| Reverse(member.record.created.clone()));
    let records = |members: Vec<Member>| members.into_iter().map(|member| member.record).collect();
    Ok((records(own), records(others)))
}

/// The name of the service's running container with the number `index`, or of
/// the first. One of `compose run` will do if none of its own is running.
pub fn running(
    store: &Store,
    loaded: &Loaded,
    service: &str,
    index: Option<u32>,
) -> Result<String> {
    let (own, others) = containers_of(store, loaded, service, index)?;
    for record in own.into_iter().chain(others) {
        if store.state(&record.key)?["status"] == "running" {
            return Ok(record.name);
        }
    }
    match index.filter(|index| *index > 0) {
        Some(index) => bail!(not_running(service, index)),
        None => bail!("service {service:?} is not running"),
    }
}

pub fn cp(store: &Store, loaded: &Loaded, options: Cp) -> Result<()> {
    let Cp {
        source,
        destination,
        ..
    } = &options;
    ensure!(!source.is_empty(), "source can not be empty");
    ensure!(!destination.is_empty(), "destination can not be empty");
    let from = Operand::parse(source.clone())?;
    let to = Operand::parse(destination.clone())?;
    let (service, path, reads) = match (&from, &to) {
        (Operand::Container(..), Operand::Container(..)) => {
            bail!("copying between services is not supported")
        }
        (Operand::Container(service, path), _) => (service, path, true),
        (_, Operand::Container(service, path)) => (service, path, false),
        _ => bail!("unknown copy direction"),
    };
    ensure!(!service.is_empty(), "unknown copy direction");

    let (mut found, others) = containers_of(store, loaded, service, options.index)?;
    if options.all && !others.is_empty() {
        found.extend(others);
        found.sort_by_key(|record| Reverse(record.created.clone()));
    }
    if let Some(index) = options.index.filter(|index| *index > 0) {
        ensure!(!found.is_empty(), not_running(service, index));
    }
    ensure!(
        !found.is_empty(),
        "no container found for service {service:?}"
    );
    // `bocker cp` takes no path for the root folder, which Compose refuses.
    let given = if reads { source } else { destination };
    ensure!(
        !given.as_encoded_bytes().ends_with(b":") || path.as_os_str() != "/",
        "path cannot be empty"
    );
    if reads {
        found.truncate(1);
    }
    if matches!(from, Operand::Stream) && found.len() > 1 {
        let names: Vec<&str> = found.iter().map(|record| record.name.as_str()).collect();
        bail!(
            "cannot copy the one archive of standard input to several containers: {}",
            names.join(", ")
        );
    }

    for Container { name, .. } in found {
        let inside = || Operand::Container(name.clone(), path.clone());
        // What was given, with the container in place of its service.
        let shown = |given: &OsString, here: bool| {
            let given = given.to_string_lossy();
            match given.split_once(':') {
                Some((_, path)) if here => format!("{name}:{path}"),
                _ => given.into_owned(),
            }
        };
        let (shown_from, shown_to) = (shown(source, reads), shown(destination, !reads));
        let (from, to) = if reads {
            (inside(), to.clone())
        } else {
            (from.clone(), inside())
        };
        say(format_args!("{name} Copying {shown_from} to {shown_to}"));
        if !dry_run() {
            files::copy_between(store, from, to, options.archive, options.follow_link)?;
        }
        say(format_args!("{name} Copied {shown_from} to {shown_to}"));
    }
    Ok(())
}

pub fn export(store: &Store, loaded: &Loaded, options: Export) -> Result<()> {
    let container = running(store, loaded, &options.service, options.index)?;
    say(format_args!("{container} Exporting"));
    if dry_run() {
        return Ok(());
    }
    files::export(
        store,
        files::Export {
            output: options.output,
            container,
        },
    )
    .context("failed to export container")
}

pub fn commit(store: &Store, loaded: &Loaded, options: Commit) -> Result<()> {
    let container = running(store, loaded, &options.service, options.index)?;
    say(format_args!("{container} Committing"));
    if dry_run() {
        say(format_args!("{container} Committed"));
        return Ok(());
    }
    let image = files::commit(
        store,
        files::Commit {
            options: options.options,
            no_pause: false,
            container: container.clone(),
            repository: options.repository,
        },
    )?;
    say(format_args!("{container} Committed as {image}"));
    Ok(())
}

/// Returns the exit status of the service's container.
pub fn attach(store: &Store, loaded: &Loaded, options: Attach) -> Result<i32> {
    ensure!(
        !dry_run(),
        "interactive run is not supported in dry-run mode"
    );
    crate::cli::attach(
        store,
        containers::Attach {
            options: options.options,
            container: running(store, loaded, &options.service, options.index)?,
        },
    )
}

pub fn push(store: &Store, mut loaded: Loaded, options: Push) -> Result<()> {
    loaded.project.activate(&options.services);
    loaded.project.require(&options.services)?;
    let project = &loaded.project;
    for service in order(project, &options.services)? {
        let named =
            options.services.is_empty() || options.services.iter().any(|name| name == service);
        if !named && !options.include_deps {
            continue;
        }
        let config = &project.services[service];
        // Only an image that the project builds is the project's to publish.
        let (Some(image), Some(_)) = (&config.image, &config.build) else {
            say(format_args!("{service} Skipped"));
            continue;
        };
        if options.ignore_missing && store.index()?.lookup(image)?.is_none() {
            say(format_args!("{image} Skipped No local image"));
            continue;
        }
        say(format_args!("{image} Pushing"));
        if dry_run() {
            say(format_args!("{image} Pushed"));
            continue;
        }
        let insecure = options.insecure_registry;
        match registry::push_image_with(store, image, None, insecure, None, &mut |_| {}) {
            Ok(_) => say(format_args!("{image} Pushed")),
            Err(error) if options.ignore_push_failures => eprintln!("{image} {error:#}"),
            Err(error) => return Err(error.context(format!("could not push {image}"))),
        }
    }
    Ok(())
}

//! The commands that show something about a project: `images`, `ls`, `port`,
//! `top`, `events`, `version`, `volumes` and `wait`.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use clap::Args;
use regex::Regex;
use serde_json::json;

use super::{
    down, dry_run,
    members::{LABEL, label, not_running},
    owned::active,
    project::Loaded,
};
use crate::{
    containers::{Container, listing::write_columns, ports},
    events::{self, Event, Window},
    image::{self, platform::ImagePlatform, size_text},
    store::Store,
    volumes,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The formats of the lists that take no template.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Table,
    Json,
}

impl Format {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "" | "table" => Ok(Self::Table),
            "json" => Ok(Self::Json),
            _ => bail!("format value {text:?} could not be parsed: use table or json"),
        }
    }
}

/// Prints a table with the wide columns of these lists.
fn print_wide(headings: &[&str], rows: Vec<Vec<String>>) -> Result<()> {
    let headings = headings.iter().map(|&text| text.to_owned()).collect();
    let rows = std::iter::once(headings).chain(rows);
    write_columns(&mut io::stdout().lock(), rows, 20, 3)
}

#[derive(Args)]
pub struct Images {
    /// Table or json
    #[arg(long, default_value = "table")]
    format: String,
    /// Only print the IDs
    #[arg(short, long)]
    quiet: bool,
    services: Vec<String>,
}

/// Lists the images that the containers were made from.
pub fn images(store: &Store, loaded: &Loaded, options: &Images) -> Result<()> {
    let format = Format::parse(&options.format)?;
    let members = loaded.members(store, &options.services)?;
    if options.quiet {
        let ids: BTreeSet<&str> = members
            .iter()
            .map(|member| member.record.image_id.trim_start_matches("sha256:"))
            .collect();
        for id in ids {
            println!("{id}");
        }
        return Ok(());
    }
    let _guard = store.lock()?;
    let index = store.index()?;
    let now = DateTime::<Utc>::from(SystemTime::now());
    let mut rows = Vec::new();
    let mut objects = Vec::new();
    for member in members {
        let Container {
            name,
            image: reference,
            image_id: id,
            ..
        } = member.record;
        // The name of the image can be that of another one by now.
        let named = index
            .lookup(&reference)
            .ok()
            .flatten()
            .is_some_and(|found| found.image.id == id);
        let (repository, tag) = if named {
            let (repository, tag, _) = image::list::split_name(&reference);
            (repository, tag)
        } else {
            ("", "")
        };
        let found = index.images.get(&id);
        let mut size = 0;
        for layer in found.iter().flat_map(|image| &image.layers) {
            size += image::layer_size(&store.layer(layer))?;
        }
        let platform = found
            .and_then(|image| ImagePlatform::from_config(&image.config).ok())
            .map(|platform| platform.to_string())
            .unwrap_or_default();
        let created = found.and_then(image::created).map(|date| date.to_utc());
        if format == Format::Json {
            objects.push(json!({
                "ID": id,
                "ContainerName": name,
                "Repository": repository,
                "Tag": tag,
                "Platform": platform,
                "Size": size,
                "Created": created.map(time_text),
            }));
            continue;
        }
        let or_none = |text: &str| if text.is_empty() { "<none>" } else { text }.to_owned();
        let hex = id.trim_start_matches("sha256:");
        rows.push(vec![
            name,
            or_none(repository),
            or_none(tag),
            platform,
            hex.get(..12).unwrap_or(hex).to_owned(),
            size_text(size, true),
            created
                .map(|date| image::age_text((now - date).num_seconds()))
                .unwrap_or_else(|| "N/A".into()),
        ]);
    }
    if format == Format::Json {
        println!("{}", json!(objects));
        return Ok(());
    }
    print_wide(
        &[
            "CONTAINER",
            "REPOSITORY",
            "TAG",
            "PLATFORM",
            "IMAGE ID",
            "SIZE",
            "CREATED",
        ],
        rows,
    )
}

/// A time as Go writes it in JSON, without zeros at its end.
fn time_text(time: DateTime<Utc>) -> String {
    let text = time.format("%Y-%m-%dT%H:%M:%S%.9f").to_string();
    format!("{}Z", text.trim_end_matches('0').trim_end_matches('.'))
}

#[derive(Args)]
pub struct Ls {
    /// Show stopped projects too
    #[arg(short, long)]
    all: bool,
    /// Select projects: only name=PATTERN, a regular expression
    #[arg(long, value_name = "KEY=VALUE")]
    filter: Vec<String>,
    /// Table or json
    #[arg(long, default_value = "table")]
    format: String,
    /// Only print the names
    #[arg(short, long)]
    quiet: bool,
}

/// Lists all projects that have containers.
pub fn ls(store: &Store, options: &Ls) -> Result<()> {
    let format = Format::parse(&options.format)?;
    let mut patterns = Vec::new();
    for filter in &options.filter {
        match filter.split_once('=') {
            Some(("name", pattern)) => patterns.push(Regex::new(pattern)?),
            Some((key, _)) => bail!("invalid filter '{key}'"),
            None => bail!("bad format of filter (expected name=value)"),
        }
    }
    /// What is known of a project: how many of its containers have each
    /// state, and its files.
    #[derive(Default)]
    struct Found {
        states: BTreeMap<&'static str, usize>,
        files: BTreeSet<String>,
    }
    let mut projects = BTreeMap::<String, Found>::new();
    for listed in store.list_containers(store.container_records()?)? {
        let Some(project) = listed.container.project.clone() else {
            continue;
        };
        if !options.all && !matches!(listed.state, "running" | "paused") {
            continue;
        }
        let found = projects.entry(project).or_default();
        *found.states.entry(listed.state).or_default() += 1;
        found.files.extend(
            label(&listed.container, "project.config_files")
                .unwrap_or_default()
                .split(',')
                .filter(|file| !file.is_empty())
                .map(str::to_owned),
        );
    }
    projects.retain(|name, _| {
        patterns.is_empty() || patterns.iter().any(|pattern| pattern.is_match(name))
    });
    if options.quiet {
        for name in projects.keys() {
            println!("{name}");
        }
        return Ok(());
    }
    let rows: Vec<[String; 3]> = projects
        .into_iter()
        .map(|(name, found)| {
            let states: Vec<_> = found
                .states
                .iter()
                .map(|(state, count)| format!("{state}({count})"))
                .collect();
            let files: Vec<_> = found.files.into_iter().collect();
            let files = if files.is_empty() {
                "N/A".to_owned()
            } else {
                files.join(",")
            };
            [name, states.join(", "), files]
        })
        .collect();
    if format == Format::Json {
        let objects: Vec<_> = rows
            .iter()
            .map(|[name, status, files]| {
                json!({ "Name": name, "Status": status, "ConfigFiles": files })
            })
            .collect();
        println!("{}", json!(objects));
        return Ok(());
    }
    print_wide(
        &["NAME", "STATUS", "CONFIG FILES"],
        rows.into_iter().map(Vec::from).collect(),
    )
}

#[derive(Args)]
pub struct Port {
    /// The container of the service with this number
    #[arg(long)]
    index: Option<u32>,
    /// tcp or udp
    #[arg(long, default_value = "tcp")]
    protocol: String,
    service: String,
    /// A port in the container. Without it, all of them are listed
    private_port: Option<u16>,
}

/// Prints where the ports of a service are published.
pub fn port(store: &Store, loaded: &Loaded, options: &Port) -> Result<()> {
    let service = &options.service;
    let mut running = Vec::new();
    for member in loaded.members(store, std::slice::from_ref(service))? {
        if !member.oneoff && active(store, &member.record)? {
            running.push(member);
        }
    }
    ensure!(!running.is_empty(), "service {service:?} is not running");
    running.sort_by_key(|member| member.number.parse().unwrap_or(u32::MAX));
    let index = options.index.filter(|index| *index > 0);
    let member = running
        .into_iter()
        .find(|member| index.is_none_or(|index| member.number == index.to_string()))
        .with_context(|| not_running(service, index.unwrap_or_default()))?;
    let record = member.record;
    let mut bindings = ports::bindings(&store.bundle(&record.key)?)?;
    bindings.sort_by_key(|b| (b.target, b.protocol.as_str(), b.address));
    // As in Docker, 0 is no port.
    let Some(port) = options.private_port.filter(|port| *port > 0) else {
        for binding in bindings {
            println!(
                "{}/{} -> {}",
                binding.target,
                binding.protocol.as_str(),
                binding.address
            );
        }
        return Ok(());
    };
    let found = bindings
        .iter()
        .find(|b| b.target == port && b.protocol.as_str() == options.protocol);
    let Some(found) = found else {
        let known: Vec<_> = bindings
            .iter()
            .map(|b| format!("{}/{}", b.target, b.protocol.as_str()))
            .collect();
        bail!(
            "no port {port}/{} for container {}: {}",
            options.protocol,
            record.name,
            known.join(", ")
        );
    };
    println!("{}", found.address);
    Ok(())
}

/// Shows the processes of the services.
pub fn top(store: &Store, loaded: &Loaded, services: &[String]) -> Result<()> {
    let mut table: Vec<Vec<String>> = Vec::new();
    for member in loaded.members(store, services)? {
        if !active(store, &member.record)? {
            continue;
        }
        let mut processes = store.process_table(&member.record, &[])?.into_iter();
        let headings = processes.next().unwrap_or_default();
        if table.is_empty() {
            table.push([vec!["SERVICE".into(), "#".into()], headings].concat());
        }
        table
            .extend(processes.map(|cells| {
                [vec![member.service.clone(), member.number.clone()], cells].concat()
            }));
    }
    write_columns(&mut io::stdout().lock(), table.into_iter(), 4, 2)
}

#[derive(Args)]
pub struct Events {
    /// Print one JSON object for each event
    #[arg(long)]
    json: bool,
    /// Show events created since this time: a Unix timestamp, an RFC 3339
    /// date and time, or a duration before now such as 10m
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    since: Option<String>,
    /// Stream events until this time, in the same forms as --since
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    until: Option<String>,
    services: Vec<String>,
}

/// Streams the events of the services' containers.
pub fn events(store: &Store, loaded: &Loaded, options: &Events) -> Result<()> {
    let now = SystemTime::now();
    let time = |text: &Option<String>| {
        text.as_deref()
            .filter(|text| !text.is_empty())
            .map(|text| events::parse_time(text, now))
            .transpose()
    };
    let project = format!("{LABEL}project={}", loaded.name);
    let window = Window {
        since: time(&options.since)?,
        until: time(&options.until)?,
        filters: BTreeMap::from([
            ("type".into(), vec!["container".into()]),
            ("label".into(), vec![project]),
        ]),
    };
    loaded.check_services(&options.services)?;
    events::read(&store.root, &window, |event| {
        let Some(event) = event else {
            return Ok(());
        };
        let attribute = |name: &str| event.actor.attributes.get(&format!("{LABEL}{name}"));
        let Some(service) = attribute("service") else {
            return Ok(());
        };
        let oneoff = attribute("oneoff").is_some_and(|value| value == "True");
        if oneoff || !(options.services.is_empty() || options.services.contains(service)) {
            return Ok(());
        }
        let mut out = io::stdout().lock();
        writeln!(out, "{}", event_text(event, service, options.json))?;
        out.flush()?;
        Ok(())
    })
}

fn event_text(event: &Event, service: &str, as_json: bool) -> String {
    let time = DateTime::<Utc>::from(UNIX_EPOCH + Duration::from_nanos(event.time_nano));
    let attributes: BTreeMap<&String, &String> = event
        .actor
        .attributes
        .iter()
        .filter(|(name, _)| !name.starts_with(LABEL))
        .collect();
    if as_json {
        let object = json!({
            "time": time_text(time),
            "type": event.kind,
            "action": event.action,
            "id": event.actor.id,
            "service": service,
            "attributes": attributes,
        });
        return object.to_string();
    }
    let attributes: Vec<_> = attributes
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!(
        "{} {} {} {} ({})",
        time.format("%Y-%m-%d %H:%M:%S%.6f"),
        event.kind,
        event.action,
        event.actor.id,
        attributes.join(", ")
    )
}

#[derive(Args)]
pub struct Version {
    // `-f` has another meaning here, so the project's file has only its long
    // form.
    #[arg(long, id = "file", value_name = "FILE", hide = true)]
    _file: Vec<PathBuf>,
    /// pretty or json
    #[arg(short, long, default_value = "pretty")]
    format: String,
    /// Only print the number
    #[arg(long)]
    short: bool,
}

pub fn version(options: &Version) {
    if options.short {
        println!("{VERSION}");
    } else if options.format == "json" {
        println!("{}", json!({ "version": format!("v{VERSION}") }));
    } else {
        println!("Bocker Compose version v{VERSION}");
    }
}

#[derive(Args)]
pub struct Volumes {
    /// Output a table, newline-delimited JSON, or a Go template
    #[arg(long, default_value = "table")]
    format: String,
    /// Only print the names
    #[arg(short, long)]
    quiet: bool,
    services: Vec<String>,
}

/// Lists the volumes of the project, or those that the containers of some
/// services use.
pub fn volumes(store: &Store, loaded: &Loaded, options: &Volumes) -> Result<()> {
    loaded.check_services(&options.services)?;
    let mut listed = store.volumes()?;
    listed.retain(|volume| volume.labels.get(&format!("{LABEL}project")) == Some(&loaded.name));
    if !options.services.is_empty() {
        let members = loaded.members(store, &options.services)?;
        let used: BTreeSet<&str> = members
            .iter()
            .flat_map(|member| &member.record.mounts)
            .filter_map(|mount| mount.name.as_deref())
            .collect();
        listed.retain(|volume| used.contains(volume.name.as_str()));
    }
    volumes::print(&listed, options.quiet, &options.format)
}

#[derive(Args)]
pub struct Wait {
    /// Stop and remove the project when the first container stops
    #[arg(long)]
    down_project: bool,
    #[arg(required = true)]
    services: Vec<String>,
}

/// Waits for the containers of the services to end. Returns the status of the
/// last one.
pub fn wait(store: &Store, loaded: &Loaded, options: &Wait) -> Result<i32> {
    ensure!(!dry_run(), "wait is not supported in dry-run mode");
    loaded.check_services(&options.services)?;
    let mut members = loaded.members(store, &options.services)?;
    members.retain(|member| !member.oneoff);
    ensure!(
        !members.is_empty(),
        "no containers for project {:?}",
        loaded.name
    );
    let (sender, ended) = mpsc::channel();
    thread::scope(|scope| {
        for member in &members {
            let sender = sender.clone();
            let id = member.record.id.as_str();
            scope.spawn(move || sender.send((id, store.wait_exit(id))));
        }
        drop(sender);
        let mut last = 0;
        for (id, code) in ended {
            last = code?;
            if options.down_project {
                down::run(store, loaded, &down::Down::all(loaded))?;
            }
            println!("container {id:?} exited with status code {last}");
            if options.down_project {
                break;
            }
        }
        Ok(last)
    })
}

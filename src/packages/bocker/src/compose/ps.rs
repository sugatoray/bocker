//! `compose ps`.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    time::SystemTime,
};

use anyhow::{Result, bail};
use clap::Args;
use gtmpl::Func;
use serde_json::{Value, json};

use super::project::Loaded;
use crate::{
    containers::{engine::Listed, ps},
    events::format::{RowFormat, TEXT, template_value},
    image::size_text,
    store::Store,
};

#[derive(Args)]
pub struct Ps {
    /// Show all containers, also stopped ones and those of `compose run`
    #[arg(short, long)]
    all: bool,
    /// Select by a property: only status=STATUS
    #[arg(long, value_name = "KEY=VALUE")]
    filter: Option<String>,
    /// Output a table, newline-delimited JSON, or a Go template
    #[arg(long, default_value = "table")]
    format: String,
    /// Show full IDs and commands
    #[arg(long)]
    no_trunc: bool,
    /// Include the containers of services that are not in the file. Use
    /// --orphans=false to leave them out
    #[arg(
        long,
        num_args = 0..=1,
        require_equals = true,
        default_value_t = true,
        default_missing_value = "true",
        action = clap::ArgAction::Set
    )]
    orphans: bool,
    /// Only print the IDs
    #[arg(short, long)]
    quiet: bool,
    /// Only print the names of the services
    #[arg(long)]
    services: bool,
    /// Show containers with this status; may be repeated
    #[arg(long, value_name = "STATUS")]
    status: Vec<String>,
    /// Only the containers of these services
    #[arg(value_name = "SERVICE")]
    names: Vec<String>,
}

const COLUMNS: &str =
    "{{.Name}}\t{{.Image}}\t{{.Command}}\t{{.Service}}\t{{.RunningFor}}\t{{.Status}}\t{{.Ports}}";

/// The columns that `bocker ps` does not have.
const HEADINGS: [(&str, &str); 7] = [
    ("Engine", "ENGINE"),
    ("ExitCode", "EXIT CODE"),
    ("Health", "HEALTH"),
    ("Name", "NAME"),
    ("Project", "PROJECT"),
    ("Publishers", "PUBLISHERS"),
    ("Service", "SERVICE"),
];

type Row = BTreeMap<String, Value>;

fn publishers(listed: &Listed, text: bool) -> Value {
    let mut bindings: Vec<_> = listed.bindings.iter().collect();
    bindings.sort_by_key(|b| (b.target, b.protocol.as_str(), b.address));
    bindings
        .into_iter()
        .map(|binding| {
            let protocol = binding.protocol.as_str();
            let mut publisher = json!({
                "URL": binding.address.ip().to_string(),
                "TargetPort": binding.target,
                "PublishedPort": binding.address.port(),
                "Protocol": protocol,
            });
            if text {
                let text = format!("{}/{protocol} -> {}", binding.target, binding.address);
                publisher[TEXT] = text.into();
            }
            publisher
        })
        .collect()
}

/// The fields of a container, for JSON or for a template.
fn row(listed: &Listed, service: &str, project: &str, no_trunc: bool, template: bool) -> Row {
    let cells = ps::row(listed, SystemTime::now(), no_trunc, size_text(0, true));
    let mut row: Row = cells
        .into_iter()
        .map(|(key, text)| (key.to_owned(), text.into()))
        .collect();
    row.extend(
        [
            ("Engine", "".into()),
            ("ExitCode", listed.exit_code.unwrap_or(0).into()),
            ("Health", listed.health.as_str().into()),
            ("Name", listed.container.name.as_str().into()),
            ("Project", project.into()),
            ("Publishers", publishers(listed, template)),
            ("Service", service.into()),
        ]
        .map(|(key, value)| (key.to_owned(), value)),
    );
    if template {
        row.insert(ps::LABELS.to_owned(), json!(listed.container.labels));
    }
    row
}

impl Ps {
    /// The statuses to show, or none for those that run.
    fn statuses(&self) -> Result<Vec<&str>> {
        let mut statuses: Vec<&str> = self.status.iter().map(String::as_str).collect();
        if let Some(filter) = &self.filter {
            match filter.split_once('=') {
                Some(("status", status)) => statuses.push(status),
                Some((key, _)) => bail!("unknown filter {key}"),
                None => bail!("arguments to --filter should be in form KEY=VAL"),
            }
        }
        Ok(statuses)
    }

    pub fn run(self, store: &Store, loaded: &Loaded) -> Result<()> {
        let statuses = self.statuses()?;
        let format = RowFormat::parse_with(
            "ps",
            &ps::label_calls(&self.format),
            COLUMNS,
            &[("containerLabel", ps::label as Func)],
        )?;
        loaded.check_services(&self.names)?;
        let all = self.all || !statuses.is_empty();
        let mut members = loaded.members(store, &self.names)?;
        members.retain(|member| {
            (all || !member.oneoff) && (self.orphans || loaded.active.contains(&member.service))
        });
        let (services, records): (BTreeMap<_, _>, Vec<_>) = members
            .into_iter()
            .map(|member| ((member.record.id.clone(), member.service), member.record))
            .unzip();
        let mut shown = store.list_containers(records)?;
        shown.retain(|listed| {
            if statuses.is_empty() {
                all || matches!(listed.state, "running" | "paused")
            } else {
                statuses.contains(&listed.state)
            }
        });

        let mut out = io::stdout().lock();
        if self.quiet {
            for listed in shown {
                writeln!(out, "{}", listed.container.id)?;
            }
            return Ok(());
        }
        if self.services {
            let mut printed = BTreeSet::new();
            for listed in shown {
                let service = &services[&listed.container.id];
                if printed.insert(service) {
                    writeln!(out, "{service}")?;
                }
            }
            return Ok(());
        }
        let template = !format.is_json();
        let rows: Vec<Row> = shown
            .iter()
            .map(|listed| {
                let service = &services[&listed.container.id];
                row(listed, service, &loaded.name, self.no_trunc, template)
            })
            .collect();
        let headings: Row = ps::HEADINGS
            .into_iter()
            .chain(HEADINGS)
            .map(|(key, text)| (key.to_owned(), text.into()))
            .collect();
        if !template {
            return format.write(out, &headings, &rows);
        }
        let contexts = rows
            .iter()
            .map(|row| Ok(template_value(&serde_json::to_value(row)?)))
            .collect::<Result<Vec<_>>>()?;
        let headings = template_value(&serde_json::to_value(headings)?);
        format.write_contexts(out, headings, contexts)
    }
}

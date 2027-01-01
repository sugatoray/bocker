//! `compose stats`.

use std::{collections::BTreeMap, io::Write};

use anyhow::{Result, ensure};
use clap::Args;
use serde_json::{Map, Value};

use super::{project::Loaded, report::Format};
use crate::{
    containers::{
        Container,
        listing::write_columns,
        stats::{Usage, memory, pair},
    },
    store::Store,
};

#[derive(Args)]
pub struct Stats {
    /// Show one line for each project, with the sum of its containers. The
    /// format can be table or json
    #[arg(long)]
    aggregate: bool,
    /// Include the containers that don't run
    #[arg(short, long)]
    all: bool,
    /// Show the containers of all projects. The format can be table or json
    #[arg(long)]
    pub(super) all_projects: bool,
    /// Table, json or a Go template
    #[arg(long, default_value = "table")]
    format: String,
    /// Print one sample and exit
    #[arg(long)]
    no_stream: bool,
    /// Print full container IDs
    #[arg(long)]
    no_trunc: bool,
    service: Option<String>,
}

/// The fields of a line, with their names in JSON.
type Line = Vec<(&'static str, Value)>;

fn project(usage: &Usage) -> &str {
    usage.record.project.as_deref().unwrap_or_default()
}

/// The containers with their projects.
fn lines(usages: &[Usage]) -> Vec<Line> {
    usages
        .iter()
        .map(|usage| {
            vec![
                ("Project", project(usage).into()),
                ("Name", usage.record.name.as_str().into()),
                ("CPUPerc", format!("{:.2}%", usage.cpu).into()),
                ("MemUsage", usage.memory().into()),
                ("MemPerc", usage.memory_percent().into()),
                ("NetIO", pair(usage.sample.network_bytes()).into()),
                ("BlockIO", pair(usage.sample.disk_bytes()).into()),
                ("PIDs", usage.sample.threads.into()),
            ]
        })
        .collect()
}

/// The projects with the sums of their containers.
fn sums(usages: &[Usage]) -> Vec<Line> {
    let mut projects = BTreeMap::<&str, Vec<&Usage>>::new();
    for usage in usages {
        projects.entry(project(usage)).or_default().push(usage);
    }
    projects
        .into_iter()
        .map(|(project, usages)| {
            let sum = |value: &dyn Fn(&Usage) -> u64| -> u64 {
                usages.iter().map(|usage| value(usage)).sum()
            };
            let cpu: f64 = usages.iter().map(|usage| usage.cpu).sum();
            let network = [0, 1].map(|i| sum(&|usage| usage.sample.network_bytes()[i]));
            let disk = [0, 1].map(|i| sum(&|usage| usage.sample.disk_bytes()[i]));
            let used = memory(sum(&|usage| usage.sample.shown_memory()));
            let processes = sum(&|usage| usage.sample.threads);
            vec![
                ("Project", project.into()),
                ("Containers", usages.len().into()),
                ("CPUPerc", format!("{cpu:.2}%").into()),
                ("MemUsage", used.into()),
                ("NetIO", pair(network).into()),
                ("BlockIO", pair(disk).into()),
                ("PIDs", processes.into()),
            ]
        })
        .collect()
}

fn write(out: &mut impl Write, format: Format, headings: &[&str], lines: Vec<Line>) -> Result<()> {
    if format == Format::Json {
        for line in lines {
            let fields: Map<String, Value> = line
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect();
            writeln!(out, "{}", Value::from(fields))?;
        }
        return Ok(());
    }
    let text = |value: &Value| match value.as_str() {
        Some(text) => text.to_owned(),
        None => value.to_string(),
    };
    let headings = headings.iter().map(|&text| text.to_owned()).collect();
    let rows = lines
        .iter()
        .map(|line| line.iter().map(|(_, value)| text(value)).collect());
    write_columns(out, std::iter::once(headings).chain(rows), 20, 3)
}

impl Stats {
    /// Shows the containers of the project, or of all of them without one.
    pub fn run(self, store: &Store, loaded: Option<&Loaded>) -> Result<()> {
        for (on, option) in [
            (self.aggregate, "--aggregate"),
            (self.all_projects, "--all-projects"),
        ] {
            ensure!(
                !on || self.service.is_none(),
                "{option} report on whole projects and cannot be used with a SERVICE"
            );
        }
        let services: Vec<String> = self.service.into_iter().collect();
        let all = self.all;
        let select = || -> Result<Vec<Container>> {
            let mut records = match loaded {
                Some(loaded) => loaded
                    .members(store, &services)?
                    .into_iter()
                    .map(|member| member.record)
                    .collect(),
                None => store.container_records()?,
            };
            records.retain(|record| record.project.is_some());
            records.sort_by(|a, b| (&a.project, &a.name).cmp(&(&b.project, &b.name)));
            Ok(records)
        };
        let stream = !self.no_stream;
        if self.aggregate || self.all_projects {
            let format = Format::parse(&self.format)?;
            return store.watch_usage(all, stream, select, |usages, out| {
                if self.aggregate {
                    let headings = [
                        "PROJECT",
                        "CONTAINERS",
                        "CPU %",
                        "MEM USAGE",
                        "NET I/O",
                        "BLOCK I/O",
                        "PIDS",
                    ];
                    return write(out, format, &headings, sums(usages));
                }
                let headings = [
                    "PROJECT",
                    "NAME",
                    "CPU %",
                    "MEM USAGE / LIMIT",
                    "MEM %",
                    "NET I/O",
                    "BLOCK I/O",
                    "PIDS",
                ];
                write(out, format, &headings, lines(usages))
            });
        }
        // As in Docker, there is no table when there is nothing to show.
        let mut shown = false;
        for record in select()? {
            let state = store.state(&record.key)?;
            shown |= all || matches!(state["status"].as_str(), Some("running" | "paused"));
        }
        if !shown {
            return Ok(());
        }
        store.stats_of(&self.format, self.no_trunc, all, stream, select)
    }
}

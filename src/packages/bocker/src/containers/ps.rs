//! `bocker ps`: selecting containers and printing them as Docker does.

use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Write},
    time::SystemTime,
};

use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::Args;
use gtmpl::{Context as TemplateContext, Func, FuncError, Value};

use super::{Container, Store, engine, listing};
use crate::{
    events::format::{PRIVATE, parse_template_with, write_template},
    image::size_text,
};

#[derive(Args)]
pub struct Options {
    /// Show all containers, not only running and paused ones
    #[arg(short, long)]
    all: bool,
    /// Filter by name, label, status, ancestor and more (KEY=VALUE)
    #[arg(short, long, value_name = "KEY=VALUE")]
    filter: Vec<String>,
    /// Output a table, newline-delimited JSON, or a Go template
    #[arg(long)]
    format: Option<String>,
    /// Show the N last created containers in any state
    #[arg(
        short = 'n',
        long,
        value_name = "N",
        default_value_t = -1,
        allow_negative_numbers = true
    )]
    last: i64,
    /// Show the last created container in any state
    #[arg(short, long)]
    latest: bool,
    /// Only print container IDs
    #[arg(short, long)]
    quiet: bool,
    /// Show full IDs and commands
    #[arg(long)]
    no_trunc: bool,
    /// Show the size of each container's changes and image
    #[arg(short, long)]
    size: bool,
}

/// The columns by Docker's placeholder names, with their table headings.
const HEADINGS: [(&str, &str); 14] = [
    ("Command", "COMMAND"),
    ("CreatedAt", "CREATED AT"),
    ("ID", "CONTAINER ID"),
    ("Image", "IMAGE"),
    ("Labels", "LABELS"),
    ("LocalVolumes", "LOCAL VOLUMES"),
    ("Mounts", "MOUNTS"),
    ("Names", "NAMES"),
    ("Networks", "NETWORKS"),
    ("Ports", "PORTS"),
    ("RunningFor", "CREATED"),
    ("Size", "SIZE"),
    ("State", "STATE"),
    ("Status", "STATUS"),
];

type Row = BTreeMap<&'static str, String>;

/// Cuts text to Docker's display width, ending it with an ellipsis.
fn shortened(text: &str, truncate: bool) -> String {
    if truncate && text.chars().count() > 15 {
        text.chars().take(14).chain(['…']).collect()
    } else {
        text.to_owned()
    }
}

fn row(listed: &engine::Listed, now: SystemTime, no_trunc: bool, size: String) -> Row {
    let container = &listed.container;
    let created = container
        .created
        .as_deref()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok());
    // Containers outside user-defined networks record no endpoints.
    let networks = if container.networks.is_empty() {
        engine::network_mode(container)
    } else {
        let names: Vec<_> = container.networks.keys().map(String::as_str).collect();
        names.join(",")
    };
    let mounts: Vec<_> = container
        .mounts
        .iter()
        .map(|mount| shortened(mount.name.as_ref().unwrap_or(&mount.source), !no_trunc))
        .collect();
    let volumes = container.mounts.iter().filter(|m| m.kind == "volume");
    let labels: Vec<_> = container
        .labels
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    BTreeMap::from([
        ("Command", listing::command(&listed.command, !no_trunc)),
        (
            "CreatedAt",
            created
                .map(|at| {
                    let utc: DateTime<Utc> = at.into();
                    utc.format("%Y-%m-%d %H:%M:%S %z %Z").to_string()
                })
                .unwrap_or_default(),
        ),
        ("ID", shown_id(container, no_trunc).to_owned()),
        ("Image", container.image.clone()),
        ("Labels", labels.join(",")),
        ("LocalVolumes", volumes.count().to_string()),
        ("Mounts", mounts.join(",")),
        ("Names", container.name.clone()),
        ("Networks", networks),
        ("Ports", listing::ports(&listed.bindings)),
        (
            "RunningFor",
            created
                .map(|at| format!("{} ago", listing::human_duration(now, at.into())))
                .unwrap_or_default(),
        ),
        ("Size", size),
        ("State", listed.state.to_owned()),
        ("Status", listed.status.clone()),
    ])
}

fn shown_id(container: &Container, no_trunc: bool) -> &str {
    if no_trunc {
        &container.id
    } else {
        &container.id[..12]
    }
}

/// The template data for a row. `labels` is what `.Label` looks up; without
/// it, `.Label` names the column.
fn context(row: &Row, labels: Option<&BTreeMap<String, String>>) -> TemplateContext {
    let mut fields: HashMap<String, Value> = row
        .iter()
        .map(|(key, value)| ((*key).to_owned(), Value::from(value.as_str())))
        .collect();
    if let Some(labels) = labels {
        let labels = labels
            .iter()
            .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
            .collect();
        fields.insert(LABELS.to_owned(), Value::Map(labels));
    }
    TemplateContext::from(Value::Object(fields))
}

const LABELS: &str = "\0labels";
const _: () = assert!(LABELS.as_bytes()[0] == PRIVATE as u8);

/// `.Label "key"`, called with the row and the key.
fn label(args: &[Value]) -> Result<Value, FuncError> {
    let [row, Value::String(key)] = args else {
        return Err(FuncError::ExactlyXArgs("Label".into(), 1));
    };
    let Value::Object(row) = row else {
        return Err(FuncError::Generic("only a container has .Label".into()));
    };
    Ok(match row.get(LABELS) {
        Some(Value::Map(labels)) => labels.get(key).cloned().unwrap_or_else(|| Value::from("")),
        // Docker heads the column with the last part of the key.
        _ => Value::from(
            key.rsplit('.')
                .next()
                .unwrap_or_default()
                .replace(['-', '_'], " "),
        ),
    })
}

/// Rewrites the method call `.Label` (or `$.Label`) in a template's actions
/// to a function call, because the template engine has no methods.
fn label_calls(body: &str) -> String {
    const METHOD: &str = ".Label";
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut rest = body;
    let mut action = false;
    while let Some(c) = rest.chars().next() {
        let mut length = c.len_utf8();
        if !action {
            if rest.starts_with("{{") {
                action = true;
                length = 2;
            }
        } else if rest.starts_with("}}") {
            action = false;
            length = 2;
        } else if rest.starts_with("/*") {
            length = rest.find("*/").map_or(rest.len(), |end| end + 2);
        } else if matches!(c, '"' | '`' | '\'') {
            let mut escaped = false;
            length = rest[1..]
                .find(|next| {
                    let end = next == c && !escaped;
                    escaped = c != '`' && next == '\\' && !escaped;
                    end
                })
                .map_or(rest.len(), |end| end + 2);
        } else if let Some(after) = rest.strip_prefix(METHOD)
            && !after.starts_with(|c| word(c) || c == '.')
        {
            let receiver = out
                .rfind(|c| !word(c))
                .filter(|start| out[*start..].starts_with('$'))
                .map(|start| out.split_off(start));
            if receiver.is_some() || !out.ends_with(|c| word(c) || matches!(c, ')' | '.')) {
                out.push_str("containerLabel ");
                out.push_str(receiver.as_deref().unwrap_or("."));
                rest = after;
                continue;
            }
        }
        out.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    out
}

impl Store {
    pub fn ps(&self, options: &Options) -> Result<()> {
        let format = options.format.as_deref().unwrap_or("table");
        let body = format.strip_prefix("table ");
        let template = if matches!(format, "" | "table" | "json") {
            None
        } else {
            // As in Docker, escapes a shell passed on literally still work.
            let text = body
                .unwrap_or(format)
                .replace("\\t", "\t")
                .replace("\\n", "\n");
            Some(parse_template_with(
                "ps",
                &label_calls(&text),
                &[("containerLabel", label as Func)],
            )?)
        };
        if options.quiet && options.format.as_deref().is_some_and(|f| !f.is_empty()) {
            eprintln!(
                "WARNING: Ignoring custom format, because both --format and --quiet are set."
            );
        }
        let limit = match options.last {
            -1 if options.latest => Some(1),
            last => usize::try_from(last).ok().filter(|last| *last > 0),
        };
        let filters = engine::parse_filters(&options.filter)?;
        let containers = self.select_containers(&filters, options.all, limit)?;
        let mut out = io::stdout().lock();
        if options.quiet {
            for listed in &containers {
                writeln!(out, "{}", shown_id(&listed.container, options.no_trunc))?;
            }
            return Ok(());
        }

        let sized = options.size || template.is_some() && format.contains(".Size");
        let now = SystemTime::now();
        let mut rows = Vec::new();
        for listed in &containers {
            let size = if sized {
                self.size_column(&listed.container.id)?
            } else {
                size_text(0, true)
            };
            rows.push(row(listed, now, options.no_trunc, size));
        }
        if format == "json" {
            for row in rows {
                serde_json::to_writer(&mut out, &row)?;
                writeln!(out)?;
            }
            return Ok(());
        }
        let headings: Row = HEADINGS.map(|(key, text)| (key, text.to_owned())).into();
        let Some(template) = template else {
            let mut columns = vec![
                "ID",
                "Image",
                "Command",
                "RunningFor",
                "Status",
                "Ports",
                "Names",
            ];
            if options.size {
                columns.push("Size");
            }
            let cells = std::iter::once(&headings)
                .chain(&rows)
                .map(|row| columns.iter().map(|column| row[column].clone()).collect());
            return listing::write_table(&mut out, cells);
        };
        let table = body.is_some();
        let contexts = table.then(|| context(&headings, None)).into_iter().chain(
            rows.iter()
                .zip(&containers)
                .map(|(row, listed)| context(row, Some(&listed.container.labels))),
        );
        write_template(out, &template, table, contexts)
    }

    /// Docker's size column: the container's own changes and, with its
    /// image, all of its files.
    fn size_column(&self, id: &str) -> Result<String> {
        let _guard = self.lock()?;
        let (own, image) = self.container_sizes(id)?;
        let total = own.saturating_add(image.unwrap_or(0));
        let own = size_text(own, true);
        Ok(if total > 0 {
            format!("{own} (virtual {})", size_text(total, true))
        } else {
            own
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_methods_become_function_calls() {
        for (template, expected) in [
            (r#"{{.Label "a"}}"#, r#"{{containerLabel . "a"}}"#),
            (r#"{{ $.Label "a" }}"#, r#"{{ containerLabel $ "a" }}"#),
            (r#"{{$c.Label "a"}}"#, r#"{{containerLabel $c "a"}}"#),
            (r#"{{"a" | .Label}}"#, r#"{{"a" | containerLabel .}}"#),
            (r#"{{if (.Label "a")}}"#, r#"{{if (containerLabel . "a")}}"#),
        ] {
            assert_eq!(label_calls(template), expected);
        }
        for unchanged in [
            r#".Label "a""#,
            "{{.Labels}}",
            "{{.x.Label}}",
            r#"{{print "\".Label" `.Label`}}"#,
            "{{/* .Label */}}",
            "{{\"unterminated .Label",
        ] {
            assert_eq!(label_calls(unchanged), unchanged);
        }
    }
}

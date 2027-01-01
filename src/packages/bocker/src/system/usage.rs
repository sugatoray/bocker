//! `bocker system df`: Docker's summary and per-object views of
//! `GET /system/df`.

use std::{io::Write, time::SystemTime};

use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::Args;
use serde_json::{Map, Value, json};

use super::commands::{failed, human_size, print_formatted, unparsed};
use super::info::text;
use crate::{
    containers::listing,
    engine_api::DiskUsage,
    events::format::{parse_template, render, template_value},
    image::size_text,
    store::Store,
};

#[derive(Args)]
pub struct Options {
    /// Show each image, container, volume and build cache
    #[arg(short, long)]
    verbose: bool,
    /// Output a table, a table of a Go template (table TEMPLATE), JSON, or a
    /// Go template's text
    #[arg(long)]
    format: Option<String>,
}

/// The summary's columns by Docker's placeholder names, with their headings.
const SUMMARY: [(&str, &str); 5] = [
    ("Type", "TYPE"),
    ("TotalCount", "TOTAL"),
    ("Active", "ACTIVE"),
    ("Size", "SIZE"),
    ("Reclaimable", "RECLAIMABLE"),
];
const IMAGES: [(&str, &str); 8] = [
    ("Repository", "REPOSITORY"),
    ("Tag", "TAG"),
    ("ID", "IMAGE ID"),
    ("CreatedSince", "CREATED"),
    ("Size", "SIZE"),
    ("SharedSize", "SHARED SIZE"),
    ("UniqueSize", "UNIQUE SIZE"),
    ("Containers", "CONTAINERS"),
];
const CONTAINERS: [(&str, &str); 8] = [
    ("ID", "CONTAINER ID"),
    ("Image", "IMAGE"),
    ("Command", "COMMAND"),
    ("LocalVolumes", "LOCAL VOLUMES"),
    ("Size", "SIZE"),
    ("RunningFor", "CREATED"),
    ("Status", "STATUS"),
    ("Names", "NAMES"),
];
const VOLUMES: [(&str, &str); 3] = [
    ("Name", "VOLUME NAME"),
    ("Links", "LINKS"),
    ("Size", "SIZE"),
];
const CACHES: [(&str, &str); 7] = [
    ("ID", "CACHE ID"),
    ("CacheType", "CACHE TYPE"),
    ("Size", "SIZE"),
    ("CreatedSince", "CREATED"),
    ("LastUsedSince", "LAST USED"),
    ("UsageCount", "USAGE"),
    ("Shared", "SHARED"),
];

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// The sum of a size over the objects that pass a test.
fn total(objects: &[Value], size: &str, test: impl Fn(&Value) -> bool) -> u64 {
    let sizes = objects.iter().filter(|object| test(object));
    sizes
        .map(|object| object.pointer(size).and_then(Value::as_u64).unwrap_or(0))
        .fold(0, u64::saturating_add)
}

fn summary(usage: &DiskUsage) -> [Value; 4] {
    let document = &usage.document;
    let row = |kind: &str, objects: &[Value], active: usize, size: u64, reclaimable: u64| {
        let mut shown = human_size(reclaimable);
        // As in Docker, the build cache has no percentage.
        if size > 0 && kind != "Build Cache" {
            let percent = u128::from(reclaimable) * 100 / u128::from(size);
            shown.push_str(&format!(" ({percent}%)"));
        }
        json!({
            "Type": kind,
            "TotalCount": objects.len().to_string(),
            "Active": active.to_string(),
            "Size": human_size(size),
            "Reclaimable": shown,
        })
    };
    let count = |objects: &[Value], test: &dyn Fn(&Value) -> bool| {
        objects.iter().filter(|object| test(object)).count()
    };

    let images = items(&document["Images"]);
    let containers = items(&document["Containers"]);
    let volumes = items(&document["Volumes"]);
    let caches = items(&document["BuildCache"]);
    let live = |object: &Value| matches!(text(&object["State"]), "running" | "paused");
    let linked = |object: &Value| object["UsageData"]["RefCount"].as_u64() > Some(0);
    let in_use = |object: &Value| object["InUse"] == true;
    [
        row(
            "Images",
            images,
            count(images, &|image| image["Containers"].as_i64() > Some(0)),
            document["LayersSize"].as_u64().unwrap_or(0),
            usage.unused_layers,
        ),
        row(
            "Containers",
            containers,
            count(containers, &live),
            total(containers, "/SizeRw", |_| true),
            total(containers, "/SizeRw", |object| !live(object)),
        ),
        row(
            "Local Volumes",
            volumes,
            count(volumes, &linked),
            total(volumes, "/UsageData/Size", |_| true),
            total(volumes, "/UsageData/Size", |object| !linked(object)),
        ),
        row(
            "Build Cache",
            caches,
            count(caches, &in_use),
            total(caches, "/Size", |_| true),
            total(caches, "/Size", |object| !in_use(object)),
        ),
    ]
}

fn size(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn from_unix(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(value.as_i64()?, 0)
}

fn from_rfc3339(value: &Value) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(time.to_utc())
}

fn at(time: Option<DateTime<Utc>>) -> String {
    time.map(|time| time.format("%Y-%m-%d %H:%M:%S %z %Z").to_string())
        .unwrap_or_default()
}

fn since(now: SystemTime, time: Option<DateTime<Utc>>) -> String {
    time.map(|time| format!("{} ago", listing::human_duration(now, time.into())))
        .unwrap_or_default()
}

fn labels(value: &Value) -> String {
    let labels = value.as_object().into_iter().flatten();
    let labels: Vec<_> = labels
        .map(|(key, value)| format!("{key}={}", text(value)))
        .collect();
    labels.join(",")
}

/// Every object as Docker's `df -v --format json` shows it.
fn details(document: &Value) -> Value {
    let now = SystemTime::now();
    let images = items(&document["Images"]).iter().map(|image| {
        // As in Docker, an image with several tags shows the first.
        let name = items(&image["RepoTags"]).first().map(text);
        let (repository, tag) = name
            .and_then(|name| name.rsplit_once(':'))
            .unwrap_or(("<none>", "<none>"));
        let shared = size(&image["SharedSize"]);
        let created = from_unix(&image["Created"]);
        json!({
            "Repository": repository,
            "Tag": tag,
            "ID": image["Id"],
            "CreatedAt": at(created),
            "CreatedSince": since(now, created),
            "Size": size_text(size(&image["Size"]), true),
            "SharedSize": human_size(shared),
            "UniqueSize": human_size(size(&image["Size"]).saturating_sub(shared)),
            "Containers": image["Containers"].to_string(),
        })
    });
    let containers = items(&document["Containers"]).iter().map(|container| {
        let mounts = items(&container["Mounts"]);
        let volumes = mounts.iter().filter(|mount| mount["Type"] == "volume");
        let sources: Vec<_> = mounts
            .iter()
            .map(|mount| mount["Name"].as_str().unwrap_or(text(&mount["Source"])))
            .collect();
        let networks = container["NetworkSettings"]["Networks"].as_object();
        let networks: Vec<_> = networks
            .into_iter()
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        let created = from_unix(&container["Created"]);
        json!({
            "ID": container["Id"],
            "Names": text(&container["Names"][0]).trim_start_matches('/'),
            "Image": container["Image"],
            "Command": listing::command(text(&container["Command"]), true),
            "CreatedAt": at(created),
            "RunningFor": since(now, created),
            "State": container["State"],
            "Status": container["Status"],
            "Size": size_text(size(&container["SizeRw"]), true),
            "LocalVolumes": volumes.count().to_string(),
            "Mounts": sources.join(","),
            "Networks": networks.join(","),
            "Labels": labels(&container["Labels"]),
        })
    });
    let volumes = items(&document["Volumes"]).iter().map(|volume| {
        json!({
            "Name": volume["Name"],
            "Driver": volume["Driver"],
            "Scope": volume["Scope"],
            "Mountpoint": volume["Mountpoint"],
            "Labels": labels(&volume["Labels"]),
            "Links": volume["UsageData"]["RefCount"].to_string(),
            "Size": human_size(size(&volume["UsageData"]["Size"])),
        })
    });
    let caches = items(&document["BuildCache"]).iter().map(|cache| {
        let created = from_rfc3339(&cache["CreatedAt"]);
        let used = from_rfc3339(&cache["LastUsedAt"]);
        json!({
            "ID": cache["ID"],
            "Parent": cache["Parent"],
            "CacheType": cache["Type"],
            "Description": cache["Description"],
            "Size": human_size(size(&cache["Size"])),
            "CreatedAt": at(created),
            "CreatedSince": since(now, created),
            "LastUsedAt": at(used),
            "LastUsedSince": since(now, used),
            "UsageCount": cache["UsageCount"].to_string(),
            "InUse": cache["InUse"].to_string(),
            "Shared": cache["Shared"].to_string(),
        })
    });
    json!({
        "Images": images.collect::<Vec<_>>(),
        "Containers": containers.collect::<Vec<_>>(),
        "Volumes": volumes.collect::<Vec<_>>(),
        "BuildCache": caches.collect::<Vec<_>>(),
    })
}

fn write_table(
    out: &mut impl Write,
    columns: &[(&str, &str)],
    rows: &[Value],
    cell: impl Fn(&str, &str) -> String,
) -> Result<()> {
    let headings = columns.iter().map(|(_, heading)| (*heading).to_owned());
    let rows = rows.iter().map(|row| {
        let cells = columns.iter().map(|(key, _)| cell(key, text(&row[key])));
        cells.collect()
    });
    listing::write_table(out, std::iter::once(headings.collect()).chain(rows))
}

fn write_details(out: &mut impl Write, details: &Value, cache_size: &str) -> Result<()> {
    // An object's ID is cut to 12 characters, after an image's `sha256:`.
    let cell = |key: &str, value: &str| {
        if key == "ID" {
            let id = value.strip_prefix("sha256:").unwrap_or(value);
            id.chars().take(12).collect()
        } else {
            value.to_owned()
        }
    };
    writeln!(out, "Images space usage:\n")?;
    write_table(out, &IMAGES, items(&details["Images"]), cell)?;
    writeln!(out, "\nContainers space usage:\n")?;
    write_table(out, &CONTAINERS, items(&details["Containers"]), cell)?;
    writeln!(out, "\nLocal Volumes space usage:\n")?;
    write_table(out, &VOLUMES, items(&details["Volumes"]), cell)?;
    writeln!(out, "\nBuild cache usage: {cache_size}\n")?;
    write_table(out, &CACHES, items(&details["BuildCache"]), cell)
}

pub fn disk_usage(store: &Store, options: &Options) -> Result<i32> {
    let usage = crate::engine_api::disk_usage(&store.root)?;
    let format = options.format.as_deref().unwrap_or_default();
    let mut out = std::io::stdout().lock();
    // As in Docker, escapes that a shell passed on literally still work.
    let body = format.strip_prefix("table ");
    let template = body
        .unwrap_or(format)
        .replace("\\t", "\t")
        .replace("\\n", "\n");
    if options.verbose {
        let details = details(&usage.document);
        return match format {
            "" | "table" => {
                let size = total(items(&usage.document["BuildCache"]), "/Size", |_| true);
                write_details(&mut out, &details, &human_size(size))?;
                Ok(0)
            }
            _ => {
                drop(out);
                print_formatted("df", &template, &details)
            }
        };
    }
    let rows = summary(&usage);
    match format {
        "" | "table" => write_table(&mut out, &SUMMARY, &rows, |_, value| value.to_owned())?,
        "json" => {
            for row in rows {
                writeln!(out, "{row}")?;
            }
        }
        _ => {
            let template = match parse_template("df", &template) {
                Ok(template) => template,
                Err(error) => return Ok(unparsed(&error)),
            };
            let headings: Map<_, _> = SUMMARY
                .iter()
                .map(|(key, heading)| ((*key).to_owned(), json!(heading)))
                .collect();
            let headings = body.map(|_| Value::Object(headings));
            let rendered: Result<Vec<String>> = headings
                .iter()
                .chain(&rows)
                .map(|row| render(&template, template_value(row)))
                .collect();
            let rendered = match rendered {
                Ok(rendered) => rendered,
                Err(error) => return Ok(failed(&error)),
            };
            if body.is_some() {
                let cells = rendered
                    .iter()
                    .map(|row| row.split('\t').map(str::to_owned).collect());
                listing::write_table(&mut out, cells)?;
            } else {
                for row in rendered {
                    writeln!(out, "{row}")?;
                }
            }
        }
    }
    Ok(0)
}

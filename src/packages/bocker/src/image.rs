use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::{Args, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    containers::platform,
    layers, reference,
    store::{Store, digest},
};

#[derive(Args)]
pub struct Import {
    /// Record a comment in the image history
    #[arg(short, long)]
    message: Option<String>,
    /// Root filesystem tar archive, or - for stdin
    archive: PathBuf,
    /// Tag the resulting image as REPOSITORY[:TAG]
    reference: Option<String>,
}

pub fn import(store: &Store, options: Import) -> Result<String> {
    let tag = options
        .reference
        .as_deref()
        .map(reference::parse_tag)
        .transpose()?;
    let staging = tempfile::tempdir_in(&store.root)?;
    let layer = staging.path().join("layer.tar");
    let source: Box<dyn Read> = if options.archive == Path::new("-") {
        Box::new(io::stdin().lock())
    } else {
        Box::new(
            File::open(&options.archive)
                .with_context(|| format!("open {}", options.archive.display()))?,
        )
    };
    let root = staging.path().join("rootfs");
    fs::create_dir(&root)?;
    let diff_id = (|| -> Result<String> {
        // Read through EOF to verify the compression stream, including its trailer.
        io::copy(&mut layers::decoded(source)?, &mut File::create(&layer)?)?;
        validate_tar(&layer)?;
        layers::apply(&layer, &root)?;
        digest(File::open(&layer)?)
    })()
    .context("invalid root filesystem archive")?;

    let created =
        DateTime::<Utc>::from(SystemTime::now()).to_rfc3339_opts(SecondsFormat::Nanos, true);
    let config = json!({
        "os": "linux",
        "architecture": platform(),
        "created": created,
        "config": {},
        "rootfs": {"type": "layers", "diff_ids": [format!("sha256:{diff_id}")]},
        "history": [{"created": created, "comment": options.message.as_deref().unwrap_or("Imported from -")}],
    });
    store.install_image(tag.as_deref(), &serde_json::to_vec(&config)?, &[layer])
}

fn validate_tar(path: &Path) -> Result<()> {
    const BLOCK: u64 = 512;
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    ensure!(size.is_multiple_of(BLOCK), "incomplete tar block");
    let mut archive = tar::Archive::new(file);
    for entry in archive.entries_with_seek()? {
        let relative = layers::safe_relative(&entry?.path()?)?;
        // Import is a full filesystem snapshot. OCI reserves these names for deletions.
        ensure!(
            layers::whiteout(&relative).is_none(),
            "reserved OCI whiteout name"
        );
    }
    // The iterator stops at either EOF or the first zero block. A complete tar
    // has at least one further zero block, followed only by optional zero padding.
    let mut file = archive.into_inner();
    ensure!(
        size.saturating_sub(file.stream_position()?) >= BLOCK,
        "missing tar end marker"
    );
    let mut padding = [0; 8192];
    loop {
        let count = file.read(&mut padding)?;
        if count == 0 {
            return Ok(());
        }
        ensure!(
            padding[..count].iter().all(|&byte| byte == 0),
            "nonzero data after tar end marker"
        );
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Table,
    Json,
}

#[derive(Args)]
pub struct History {
    image: String,
    /// Print only image IDs
    #[arg(short, long)]
    quiet: bool,
    /// Show complete image IDs and commands
    #[arg(long)]
    no_trunc: bool,
    /// Display sizes and dates in human-readable form
    #[arg(short = 'H', long, default_value_t = true, default_missing_value = "true",
        num_args = 0..=1, require_equals = true, action = clap::ArgAction::Set)]
    human: bool,
    /// Output as a table or newline-delimited JSON
    #[arg(long, value_enum, default_value = "table")]
    format: Format,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct HistoryRow<'a> {
    comment: &'a str,
    created_at: String,
    created_by: String,
    created_since: String,
    #[serde(rename = "ID")]
    id: &'a str,
    size: String,
}

fn layer_size(path: &Path) -> Result<u64> {
    let mut archive = tar::Archive::new(layers::open(path)?);
    let mut size = 0_u64;
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.header().entry_type().is_file() {
            size = size
                .checked_add(entry.size())
                .context("image layer size overflow")?;
        }
    }
    Ok(size)
}

fn short_command(command: &str) -> String {
    if command.chars().count() > 45 {
        let prefix: String = command.chars().take(44).collect();
        format!("{prefix}…")
    } else {
        command.to_owned()
    }
}

fn size_text(size: u64, human: bool) -> String {
    if !human {
        return size.to_string();
    }
    if size < 1000 {
        return format!("{size}B");
    }
    let mut value = size as f64;
    let mut units = ["kB", "MB", "GB", "TB", "PB", "EB"].into_iter();
    let mut unit = "B";
    while value >= 1000.0 {
        let Some(next) = units.next() else { break };
        unit = next;
        value /= 1000.0;
    }
    let precision = if value >= 100.0 {
        0
    } else if value >= 10.0 {
        1
    } else {
        2
    };
    let formatted = format!("{value:.precision$}");
    let number = if precision > 0 {
        formatted.trim_end_matches('0').trim_end_matches('.')
    } else {
        &formatted
    };
    format!("{number}{unit}")
}

fn age_text(seconds: i64) -> String {
    match seconds {
        ..=0 => "Less than a second ago".into(),
        1 => "1 second ago".into(),
        2..=59 => format!("{seconds} seconds ago"),
        60..=119 => "About a minute ago".into(),
        120..=3599 => format!("{} minutes ago", seconds / 60),
        3600..=7199 => "About an hour ago".into(),
        7200..=172799 => format!("{} hours ago", seconds / 3600),
        172800..=1209599 => format!("{} days ago", seconds / 86400),
        1209600..=5183999 => format!("{} weeks ago", seconds / 604800),
        5184000..=63071999 => format!("{} months ago", seconds / 2592000),
        _ => format!("{} years ago", seconds / 31536000),
    }
}

pub fn history(store: &Store, options: History) -> Result<()> {
    let lock = store.lock()?;
    let index = store.index()?;
    let image = index.resolve(&options.image)?;
    let history = image.config["history"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let id = if options.no_trunc {
        &image.id
    } else {
        image
            .id
            .strip_prefix("sha256:")
            .and_then(|id| id.get(..12))
            .unwrap_or(&image.id)
    };
    let empty = |entry: &Value| entry["empty_layer"] == true;
    let has_layer_mapping =
        history.iter().filter(|entry| !empty(entry)).count() == image.layers.len();
    let mut layers = image.layers.iter().rev();
    let now = DateTime::<Utc>::from(SystemTime::now());
    let mut rows = Vec::with_capacity(history.len());
    for (position, entry) in history.iter().rev().enumerate() {
        let id = if position == 0 { id } else { "<missing>" };
        let size = if options.quiet {
            None
        } else if empty(entry) {
            Some(0)
        } else if has_layer_mapping {
            layers
                .next()
                .map(|layer| layer_size(&store.layer(layer)))
                .transpose()
                .context("read history layer size")?
        } else {
            // Incomplete history may omit any layer, so its sizes cannot be matched reliably.
            None
        };
        let command = entry["created_by"].as_str().unwrap_or_default();
        let created = entry["created"]
            .as_str()
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok());
        let created_at = created
            .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true))
            .unwrap_or_default();
        let created_since = if options.human {
            created
                .map(|time| age_text(now.signed_duration_since(time).num_seconds()))
                .unwrap_or_default()
        } else {
            created_at.clone()
        };
        rows.push(HistoryRow {
            id,
            created_at,
            created_since,
            created_by: if options.no_trunc {
                command.to_owned()
            } else {
                short_command(command)
            },
            size: size
                .map(|size| size_text(size, options.human))
                .unwrap_or_default(),
            comment: entry["comment"].as_str().unwrap_or_default(),
        });
    }
    drop(lock);

    let mut output = io::stdout().lock();
    if options.quiet {
        for row in rows {
            writeln!(output, "{}", row.id)?;
        }
    } else {
        match options.format {
            Format::Json => {
                for row in rows {
                    serde_json::to_writer(&mut output, &row)?;
                    writeln!(output)?;
                }
            }
            Format::Table => {
                writeln!(output, "IMAGE\tCREATED\tCREATED BY\tSIZE\tCOMMENT")?;
                for row in rows {
                    writeln!(
                        output,
                        "{}\t{}\t{}\t{}\t{}",
                        row.id, row.created_since, row.created_by, row.size, row.comment
                    )?;
                }
            }
        }
    }
    Ok(())
}

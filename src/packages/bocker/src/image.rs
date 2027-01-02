use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat, Utc};
use clap::Args;
use serde::Serialize;
use serde_json::{Value, json};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};
use url::Url;

use crate::{
    containers::user_namespace::Ids,
    events::format::RowFormat,
    image::config::{import_changes, timestamp},
    image::platform::ImagePlatform,
    registry::is_loopback,
    store::{Image, Store, digest},
};

pub(crate) mod config;
pub(crate) mod index;
pub(crate) mod layers;
pub(crate) mod list;
pub(crate) mod load;
pub(crate) mod manifest_list;
pub(crate) mod platform;
pub(crate) mod prune;
pub(crate) mod reference;
pub(crate) mod remove;
pub(crate) mod save;
mod table;

pub(crate) fn created(image: &Image) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(image.config["created"].as_str()?).ok()
}

#[derive(Clone, Copy)]
pub(crate) struct Label<'a> {
    key: &'a str,
    value: Option<&'a str>,
}

impl<'a> Label<'a> {
    pub fn parse(input: &'a str) -> Result<Self> {
        let (key, value) = input
            .split_once('=')
            .map_or((input, None), |(key, value)| (key, Some(value)));
        ensure!(!key.is_empty(), "filter label requires a key");
        Ok(Self { key, value })
    }

    pub fn matches_map(&self, labels: &std::collections::BTreeMap<String, String>) -> bool {
        labels
            .get(self.key)
            .is_some_and(|value| self.value.is_none_or(|expected| value == expected))
    }

    pub fn matches(self, image: &Image) -> bool {
        image.config["config"]["Labels"]
            .get(self.key)
            .and_then(Value::as_str)
            .is_some_and(|value| self.value.is_none_or(|expected| value == expected))
    }
}

#[derive(Args)]
pub struct Import {
    /// Record a comment in the image history
    #[arg(short, long)]
    pub(crate) message: Option<String>,
    /// Apply a Dockerfile configuration instruction
    #[arg(short = 'c', long = "change", value_name = "INSTRUCTION")]
    pub(crate) changes: Vec<String>,
    /// Set image platform as OS/ARCH[/VARIANT]
    #[arg(long)]
    pub(crate) platform: Option<String>,
    /// Root filesystem tar archive, HTTP(S) URL, or - for stdin
    pub(crate) archive: PathBuf,
    /// Tag the resulting image as REPOSITORY[:TAG]
    pub(crate) reference: Option<String>,
}

pub fn import(store: &Store, options: Import) -> Result<String> {
    let url = options
        .archive
        .to_str()
        .filter(|name| name.starts_with("http://") || name.starts_with("https://"));
    let url = url
        .map(Url::parse)
        .transpose()
        .context("invalid import URL")?;
    let source: Box<dyn Read> = if options.archive == Path::new("-") {
        Box::new(io::stdin().lock())
    } else if let Some(url) = &url {
        download(url)?
    } else {
        Box::new(
            File::open(&options.archive)
                .with_context(|| format!("open {}", options.archive.display()))?,
        )
    };
    let origin = url.as_ref().map_or("-", Url::as_str).to_owned();
    import_from(store, options, source, &origin)
}

/// Imports a root filesystem archive read from `source`; `origin` names it
/// in the default history comment.
pub(crate) fn import_from(
    store: &Store,
    options: Import,
    source: Box<dyn Read>,
    origin: &str,
) -> Result<String> {
    let tag = options
        .reference
        .as_deref()
        .map(reference::parse_tag)
        .transpose()?;
    let image_config = import_changes(&options.changes)?;
    let platform = options
        .platform
        .as_deref()
        .map(ImagePlatform::parse)
        .transpose()?
        .unwrap_or_else(ImagePlatform::host);
    ensure!(
        platform.os == "linux",
        "import platform {platform} is unsupported: expected Linux"
    );
    let staging = layers::Staging::new_in(&store.root)?;
    let layer = staging.path().join("layer.tar");
    let root = staging.path().join("rootfs");
    fs::create_dir(&root)?;
    let diff_id = (|| -> Result<String> {
        // Read through EOF to verify the compression stream, including its trailer.
        io::copy(&mut layers::decoded(source)?, &mut File::create(&layer)?)?;
        validate_tar(&layer)?;
        // Only to check it.
        layers::apply(&layer, &root, &Ids::only_root())?;
        digest(File::open(&layer)?)
    })()
    .context("invalid root filesystem archive")?;

    let created = timestamp();
    let comment = options
        .message
        .unwrap_or_else(|| format!("Imported from {origin}"));
    let mut config = json!({
        "os": platform.os,
        "architecture": platform.architecture,
        "created": created,
        "config": image_config,
        "rootfs": {"type": "layers", "diff_ids": [format!("sha256:{diff_id}")]},
        "history": [{"created": created, "comment": comment}],
    });
    if let Some(variant) = platform.variant {
        config["variant"] = json!(variant);
    }
    let id = store.install_image(tag.as_deref(), &serde_json::to_vec(&config)?, &[layer])?;
    store.image_added("import", &id, &id);
    Ok(id)
}

fn download(url: &Url) -> Result<Box<dyn Read>> {
    let response = http_get(url).context("download root filesystem archive")?;
    Ok(Box::new(response.into_body().into_reader()))
}

/// GETs `url` with the platform's certificates; loopback hosts skip any
/// proxy. Shared by `import` and the builder's `ADD`.
pub(crate) fn http_get(url: &Url) -> Result<ureq::http::Response<ureq::Body>> {
    let mut config = Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(900)))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        );
    if is_loopback(url) {
        config = config.proxy(None);
    }
    let agent: Agent = config.build().into();
    Ok(agent.get(url.as_str()).call()?)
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
    /// Output as a table, newline-delimited JSON, or a Go template
    #[arg(long, default_value = "table")]
    format: String,
    /// Select the stored image platform as OS/ARCH[/VARIANT]
    #[arg(long)]
    platform: Option<String>,
}

pub(crate) fn layer_size(path: &Path) -> Result<u64> {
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

pub(crate) fn size_text(size: u64, human: bool) -> String {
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

pub(crate) fn age_text(seconds: i64) -> String {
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

pub fn history(store: &Store, options: History) -> Result<()> {
    let columns = "{{.ID}}\t{{.CreatedSince}}\t{{.CreatedBy}}\t{{.Size}}\t{{.Comment}}";
    let format = (!options.quiet)
        .then(|| RowFormat::parse("history", &options.format, columns))
        .transpose()?;
    let lock = store.lock()?;
    let index = store.index()?;
    let requested = options.platform.as_deref();
    let requested = requested.map(ImagePlatform::parse).transpose()?;
    let image = index
        .lookup_for(&options.image, requested.as_ref())?
        .with_context(|| format!("image {} is not loaded", options.image))?
        .image;
    if let Some(requested) = &requested {
        let actual = ImagePlatform::from_config(&image.config)?;
        ensure!(
            actual.matches(requested),
            "image {} platform {actual} does not match {requested}",
            options.image
        );
    }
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

    let mut out = io::stdout().lock();
    let Some(format) = format else {
        for row in rows {
            writeln!(out, "{}", row.id)?;
        }
        return Ok(());
    };
    let header = HistoryRow {
        comment: "COMMENT",
        created_at: "CREATED AT".into(),
        created_by: "CREATED BY".into(),
        created_since: "CREATED".into(),
        id: "IMAGE",
        size: "SIZE".into(),
    };
    format.write(out, &header, &rows)
}

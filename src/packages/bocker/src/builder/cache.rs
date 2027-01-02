//! The build cache: the directories `RUN --mount=type=cache` keeps between
//! builds, under `<store>/build-cache`, and in its `layers` folder what the
//! steps of builds changed (`layer_cache`). Listing and pruning cover both.
//!
//! Each cache mount is a directory named by the SHA-256 of its `id`, with a
//! `<name>.json` record (Docker's `exec.cachemount` fields) and a
//! `<name>.lock` file. A build holds the lock while its step runs: shared
//! for `sharing=shared`, exclusive for `locked` and `private`. Prune takes
//! the lock exclusively without waiting, so a cache in use is skipped. Lock
//! files stay, so every process locks the same file.
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::{PermissionsExt, lchown},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::{Args, Subcommand};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::layer_cache;
use crate::{
    containers::{cleanup::remove_tree, user_namespace::with_all_users},
    image::{layers::Staging, size_text},
    store::Store,
};

#[derive(Subcommand)]
pub enum BuilderAction {
    /// Remove build cache
    Prune(PruneOptions),
}

#[derive(Args)]
pub struct PruneOptions {
    /// Remove all build cache (the same as without it: Bocker removes all
    /// the cache no build is using)
    #[arg(short, long)]
    all: bool,
    /// Skip the confirmation prompt
    #[arg(short, long)]
    force: bool,
    /// Limit what is removed: until=TIME, id=ID
    #[arg(long)]
    filter: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    target: String,
    created_at: String,
    last_used_at: String,
    usage_count: u64,
}

/// A cache mount or a cached step, as `/system/df` shows it.
pub struct Entry {
    id: String,
    name: String,
    /// Docker's type: `exec.cachemount` or `regular`.
    kind: &'static str,
    description: String,
    created_at: String,
    last_used_at: String,
    usage_count: u64,
    in_use: bool,
    size: u64,
}

const MOUNT: &str = "exec.cachemount";
const STEP: &str = "regular";

/// A cache directory held for one step.
pub struct Held {
    pub directory: PathBuf,
    _lock: File,
    _private: Option<Staging>,
}

/// Gives a file of a mount its owner. Without an ID for it, it stays root's.
pub(super) fn give(path: &Path, (uid, gid): (u32, u32)) -> Result<()> {
    if (uid, gid) == (0, 0) {
        return Ok(());
    }
    with_all_users(|ids| {
        if ids.has_others() && ids.has(uid.into(), gid.into()) {
            lchown(path, Some(uid), Some(gid))?;
        }
        Ok(())
    })
}

fn directory(root: &Path) -> PathBuf {
    root.join("build-cache")
}

pub(super) fn now() -> String {
    DateTime::<Utc>::from(std::time::SystemTime::now()).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

/// Opens the cache `id` for a step that mounts it at `target`, creating it
/// with `mode` and `owner` if needed, and holds it until the result is dropped.
pub fn open(
    root: &Path,
    id: &str,
    target: &str,
    sharing: &str,
    mode: u32,
    owner: (u32, u32),
) -> Result<Held> {
    let caches = directory(root);
    fs::create_dir_all(&caches)?;
    let name = format!("{:x}", Sha256::digest(id.as_bytes()));
    let lock = File::create(caches.join(format!("{name}.lock")))?;
    let mut private: Option<Staging> = None;
    match sharing {
        "shared" => lock.lock_shared()?,
        "locked" => lock.lock_exclusive()?,
        // Another build is using it: this one gets its own, thrown away.
        "private" => {
            if lock.try_lock_exclusive().is_err() {
                lock.lock_shared()?;
                private = Some(
                    tempfile::Builder::new()
                        .prefix(".private-")
                        .tempdir_in(&caches)?
                        .into(),
                );
            }
        }
        other => bail!("invalid sharing {other}: use shared, private or locked"),
    }
    let path = caches.join(&name);
    if !path.exists() {
        fs::create_dir(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        give(&path, owner)?;
    }
    let record_path = caches.join(format!("{name}.json"));
    let record = match fs::read(&record_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
    {
        Some(mut record) => {
            record.last_used_at = now();
            record.usage_count += 1;
            record
        }
        None => Record {
            id: id.to_owned(),
            target: target.to_owned(),
            created_at: now(),
            last_used_at: now(),
            usage_count: 1,
        },
    };
    let temporary = caches.join(format!(".{name}.json"));
    fs::write(&temporary, serde_json::to_vec(&record)?)?;
    fs::rename(&temporary, &record_path)?;
    Ok(Held {
        directory: private
            .as_ref()
            .map_or(path, |private| private.path().to_owned()),
        _lock: lock,
        _private: private,
    })
}

/// Every cache mount and cached step in the store.
pub fn list(root: &Path) -> Result<Vec<Entry>> {
    let caches = directory(root);
    let mut entries: Vec<Entry> = layer_cache::list(root)?
        .into_iter()
        .map(|(key, record)| Entry {
            id: key.chars().take(25).collect(),
            name: key,
            kind: STEP,
            description: record.description,
            created_at: record.created_at,
            last_used_at: record.last_used_at,
            usage_count: record.usage_count,
            in_use: false,
            size: record.size,
        })
        .collect();
    let Ok(listing) = fs::read_dir(&caches) else {
        return Ok(entries);
    };
    for item in listing {
        let path = item?.path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|n| !n.starts_with('.'))
        else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<Record>(&fs::read(&path)?) else {
            continue;
        };
        let in_use = match File::open(caches.join(format!("{name}.lock"))) {
            Ok(lock) => lock.try_lock_exclusive().is_err(),
            Err(_) => false,
        };
        entries.push(Entry {
            id: name[..25].to_owned(),
            name: name.to_owned(),
            size: crate::engine_api::tree_size(&caches.join(name)),
            kind: MOUNT,
            description: format!("cached mount {} (id {})", record.target, record.id),
            created_at: record.created_at,
            last_used_at: record.last_used_at,
            usage_count: record.usage_count,
            in_use,
        });
    }
    entries.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(entries)
}

impl Entry {
    /// Docker's `BuildCache` object.
    pub fn to_json(&self) -> Value {
        json!({
            "ID": self.id,
            "Parent": "",
            "Parents": null,
            "Type": self.kind,
            "Description": self.description,
            "InUse": self.in_use,
            "Shared": false,
            "Size": self.size,
            "CreatedAt": self.created_at,
            "LastUsedAt": self.last_used_at,
            "UsageCount": self.usage_count,
        })
    }
}

/// What prune removes: caches last used before `until`, or with the IDs
/// in `ids` (when any are given). Caches have no labels, so a `label` filter
/// matches none of them and `label!` all.
#[derive(Default)]
pub struct Filters {
    pub until: Option<DateTime<Utc>>,
    pub ids: Vec<String>,
    pub labelled: bool,
}

impl Filters {
    /// Parses `key=value` filters.
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut filters = Self::default();
        for arg in args {
            let (name, value) = arg
                .split_once('=')
                .filter(|(_, value)| !value.is_empty())
                .with_context(|| format!("invalid filter {arg:?}"))?;
            match name {
                "until" => {
                    filters.until = Some(
                        crate::image::prune::parse_until(value)
                            .with_context(|| format!("invalid until filter {value:?}"))?,
                    )
                }
                "id" => filters.ids.push(value.to_owned()),
                "label" => filters.labelled = true,
                "label!" => {}
                _ => bail!("invalid filter {name:?}: use until or id"),
            }
        }
        Ok(filters)
    }

    fn matches(&self, entry: &Entry) -> bool {
        !self.labelled
            && self.until.is_none_or(|until| {
                DateTime::parse_from_rfc3339(&entry.last_used_at)
                    .is_ok_and(|used| used.to_utc() < until)
            })
            && (self.ids.is_empty() || self.ids.iter().any(|id| entry.id.starts_with(id.as_str())))
    }
}

/// Removes the caches no build is using that `filters` match, returning
/// their IDs and the bytes reclaimed.
pub fn prune(root: &Path, filters: &Filters) -> Result<(Vec<String>, u64)> {
    let caches = directory(root);
    let mut deleted = Vec::new();
    let mut reclaimed = 0;
    let mut steps = Vec::new();
    for entry in list(root)? {
        if entry.in_use || !filters.matches(&entry) {
            continue;
        }
        if entry.kind == STEP {
            steps.push(entry.name);
            deleted.push(entry.id);
            continue;
        }
        let lock = File::create(caches.join(format!("{}.lock", entry.name)))?;
        if lock.try_lock_exclusive().is_err() {
            continue;
        }
        let path = caches.join(&entry.name);
        if path.exists() {
            remove_tree(&path)?;
        }
        fs::remove_file(caches.join(format!("{}.json", entry.name)))?;
        reclaimed += entry.size;
        deleted.push(entry.id);
    }
    if !steps.is_empty() {
        reclaimed += layer_cache::remove(root, &steps)?;
    }
    Ok((deleted, reclaimed))
}

/// `bocker builder prune`, with Docker's prompt and output.
pub fn prune_command(store: &Store, options: PruneOptions) -> Result<()> {
    let filters = Filters::parse(&options.filter)?;
    let mut out = io::stdout().lock();
    if !options.force {
        let scope = if options.all {
            "all build cache"
        } else {
            "all dangling build cache"
        };
        writeln!(out, "WARNING! This will remove {scope}.")?;
        write!(out, "Are you sure you want to continue? [y/N] ")?;
        out.flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        let answer = answer.trim();
        if !answer.eq_ignore_ascii_case("y") && !answer.eq_ignore_ascii_case("yes") {
            writeln!(out)?;
            return Ok(());
        }
    }
    let (deleted, reclaimed) = prune(&store.root, &filters)?;
    if !deleted.is_empty() {
        writeln!(out, "Deleted build cache objects:")?;
        for id in &deleted {
            writeln!(out, "{id}")?;
        }
        writeln!(out)?;
    }
    writeln!(out, "Total reclaimed space: {}", size_text(reclaimed, true))?;
    Ok(())
}

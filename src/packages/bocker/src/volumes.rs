//! Local named and anonymous volumes under `<store>/volumes/<name>/`, and
//! host-folder volumes (`type=none`, `o=bind`, `device=PATH`), which mount
//! PATH wherever they are used, as Docker's local driver binds it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use gtmpl::{Context as TemplateContext, Value as TemplateValue};
use serde::{Deserialize, Serialize};

use crate::{
    containers::identity::new_id,
    events::format::{parse_template, write_template},
    image::{Label, size_text},
    store::{Store, read_json},
};

pub const ANONYMOUS_LABEL: &str = "com.docker.volume.anonymous";
const METADATA: &str = "volume.json";

#[derive(Subcommand)]
pub enum Action {
    /// Create a volume
    Create {
        /// Volume driver (only local is supported)
        #[arg(short, long, default_value = "local")]
        driver: String,
        /// Driver option: type=none, o=bind and device=/PATH make a host-folder volume
        #[arg(short = 'o', long = "opt", value_name = "KEY=VALUE")]
        options: Vec<String>,
        /// Set a volume label
        #[arg(long = "label", value_name = "KEY[=VALUE]")]
        labels: Vec<String>,
        name: Option<String>,
    },
    /// List volumes
    #[command(alias = "list")]
    Ls {
        /// Only print volume names
        #[arg(short, long)]
        quiet: bool,
        /// Filter by dangling=, name=, label= or driver=
        #[arg(short, long)]
        filter: Vec<String>,
        /// table, json, or a Go template
        #[arg(long, default_value = "table")]
        format: String,
    },
    /// Show volume details as JSON
    Inspect {
        #[arg(required = true, value_name = "VOLUME")]
        names: Vec<String>,
    },
    /// Remove volumes
    #[command(alias = "remove")]
    Rm {
        /// Ignore volumes that do not exist
        #[arg(short, long)]
        force: bool,
        #[arg(required = true, value_name = "VOLUME")]
        names: Vec<String>,
    },
    /// Remove unused volumes
    Prune(PruneOptions),
}

#[derive(Args)]
pub struct PruneOptions {
    /// Remove named volumes as well as anonymous ones
    #[arg(short, long)]
    all: bool,
    /// Skip the confirmation prompt
    #[arg(short, long)]
    force: bool,
    /// Limit pruning by label (label=, label!=)
    #[arg(long)]
    filter: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Volume {
    pub created_at: String,
    pub driver: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_deserializing)]
    pub mountpoint: PathBuf,
    pub name: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    pub scope: String,
}

impl Volume {
    pub fn anonymous(&self) -> bool {
        self.labels.contains_key(ANONYMOUS_LABEL)
    }

    /// The host folder a host-folder volume binds.
    pub fn device(&self) -> Option<&str> {
        (self.options.get("type").map(String::as_str) == Some("none"))
            .then(|| self.options.get("device").map(String::as_str))
            .flatten()
    }

    /// What a container mounts: the host folder, or the store's `_data`.
    pub fn source(&self) -> PathBuf {
        self.device()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.mountpoint.clone())
    }
}

/// `KEY=VALUE` driver options, as `volume create -o` takes them.
pub fn parse_options(options: &[String]) -> Result<BTreeMap<String, String>> {
    options
        .iter()
        .map(|option| {
            option
                .split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .with_context(|| format!("invalid option {option:?}: use KEY=VALUE"))
        })
        .collect()
}

/// Checks local driver options. The local driver's keys are `type`, `o` and
/// `device`; a rootless Bocker mounts only host folders: `type=none`, `o`
/// of `bind` (or `rbind`) and an absolute `device`.
pub fn local_options(options: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    if options.is_empty() {
        return Ok(options);
    }
    for key in options.keys() {
        ensure!(
            matches!(key.as_str(), "type" | "o" | "device"),
            "invalid option key: {key:?}"
        );
    }
    let bind = options
        .get("o")
        .is_some_and(|o| o.split(',').all(|flag| matches!(flag, "bind" | "rbind")));
    ensure!(
        options.get("type").map(String::as_str) == Some("none")
            && bind
            && options.contains_key("device"),
        "only host-folder volumes are supported: --opt type=none --opt o=bind --opt device=/PATH"
    );
    let device = &options["device"];
    ensure!(
        device.starts_with('/'),
        "volume device must be an absolute path, not {device:?}"
    );
    Ok(options)
}

pub fn validate_name(name: &str) -> Result<()> {
    ensure!(
        name.len() >= 2
            && name.len() <= 255
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
        "invalid volume name {name:?}: use [a-zA-Z0-9][a-zA-Z0-9_.-]+"
    );
    Ok(())
}

fn parse_labels(labels: &[String]) -> Result<BTreeMap<String, String>> {
    labels
        .iter()
        .map(|label| {
            let (key, value) = label.split_once('=').unwrap_or((label, ""));
            ensure!(
                !key.is_empty() && !key.contains(char::is_whitespace),
                "invalid label {label:?}"
            );
            Ok((key.to_owned(), value.to_owned()))
        })
        .collect()
}

impl Store {
    fn volume_root(&self, name: &str) -> PathBuf {
        self.root.join("volumes").join(name)
    }

    /// Reads a volume, or `None` when there is no such volume.
    pub fn volume(&self, name: &str) -> Result<Option<Volume>> {
        validate_name(name)?;
        let root = self.volume_root(name);
        let mut volume: Volume = match read_json(&root.join(METADATA)) {
            Ok(volume) => volume,
            Err(_) if !root.join(METADATA).exists() => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("read volume {name}")),
        };
        volume.mountpoint = root.join("_data");
        Ok(Some(volume))
    }

    fn existing_volume(&self, name: &str) -> Result<Volume> {
        self.volume(name)?
            .with_context(|| format!("no such volume: {name}"))
    }

    pub fn volumes(&self) -> Result<Vec<Volume>> {
        let mut volumes = Vec::new();
        let entries = match self.root.join("volumes").read_dir() {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(volumes),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if validate_name(&name).is_ok()
                && let Some(volume) = self.volume(&name)?
            {
                volumes.push(volume);
            }
        }
        volumes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(volumes)
    }

    /// Creates a volume, or returns the existing one with that name. The
    /// caller holds the store lock.
    pub(crate) fn ensure_volume(
        &self,
        name: Option<&str>,
        labels: BTreeMap<String, String>,
        options: BTreeMap<String, String>,
    ) -> Result<(Volume, bool)> {
        let name = match name {
            Some(name) => name.to_owned(),
            None => new_id()?,
        };
        if let Some(volume) = self.volume(&name)? {
            return Ok((volume, false));
        }
        let root = self.volume_root(&name);
        ensure!(
            !root.exists(),
            "{} exists but is not a volume",
            root.display()
        );
        fs::create_dir_all(self.root.join("volumes"))?;
        let temp = tempfile::Builder::new()
            .prefix(".volume-")
            .tempdir_in(self.root.join("volumes"))?;
        fs::create_dir(temp.path().join("_data"))?;
        let volume = Volume {
            created_at: crate::image::config::timestamp(),
            driver: "local".into(),
            labels,
            mountpoint: root.join("_data"),
            name,
            options,
            scope: "local".into(),
        };
        serde_json::to_writer_pretty(fs::File::create(temp.path().join(METADATA))?, &volume)?;
        fs::rename(temp.keep(), &root)?;
        self.volume_event("create", &volume.name);
        Ok((volume, true))
    }

    /// Volume names mapped to the IDs of containers that mount them.
    pub(crate) fn volume_users(&self) -> Result<BTreeMap<String, Vec<String>>> {
        let mut users = BTreeMap::<String, Vec<String>>::new();
        for record in self.container_records()? {
            for mount in &record.mounts {
                if let Some(name) = &mount.name {
                    users
                        .entry(name.clone())
                        .or_default()
                        .push(record.id.clone());
                }
            }
        }
        Ok(users)
    }

    /// Removes unused volumes, anonymous ones unless `all`, whose labels match
    /// every `include` and no `exclude`. Returns their names and size.
    pub(crate) fn prune_volumes(
        &self,
        all: bool,
        include: &[Label],
        exclude: &[Label],
    ) -> Result<(Vec<String>, u64)> {
        let _lock = self.lock()?;
        let users = self.volume_users()?;
        let mut deleted = Vec::new();
        let mut reclaimed = 0u64;
        for volume in self.volumes()? {
            if users.contains_key(&volume.name)
                || !(all || volume.anonymous())
                || !include.iter().all(|l| l.matches_map(&volume.labels))
                || exclude.iter().any(|l| l.matches_map(&volume.labels))
            {
                continue;
            }
            reclaimed = reclaimed.saturating_add(self.remove_volume_locked(&volume.name)?);
            deleted.push(volume.name);
        }
        self.prune_event("volume", reclaimed);
        Ok((deleted, reclaimed))
    }

    /// Records a volume's creation or removal, with Docker's attributes.
    fn volume_event(&self, action: &str, name: &str) {
        let attributes = BTreeMap::from([("driver".into(), "local".into())]);
        self.record_event("volume", action, name, attributes);
    }

    /// Removes a volume. The caller holds the store lock.
    pub(crate) fn remove_volume_locked(&self, name: &str) -> Result<u64> {
        let root = self.volume_root(name);
        let size = directory_size(&root)?;
        crate::containers::cleanup::remove_tree(&root)
            .with_context(|| format!("remove volume {name}"))?;
        self.volume_event("destroy", name);
        Ok(size)
    }
}

fn directory_size(path: &Path) -> Result<u64> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Ok(metadata.len());
    }
    let mut total = 0;
    // A folder of another container user can be closed to this one. Its
    // files don't count, rather than fail the whole command.
    let entries = match fs::read_dir(path) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => return Ok(0),
        entries => entries?,
    };
    for entry in entries {
        total += directory_size(&entry?.path())?;
    }
    Ok(total)
}

struct ListFilters {
    dangling: Option<bool>,
    names: Vec<String>,
    labels: Vec<String>,
    drivers: Vec<String>,
}

impl ListFilters {
    fn parse(args: &[String]) -> Result<Self> {
        let mut filters = Self {
            dangling: None,
            names: Vec::new(),
            labels: Vec::new(),
            drivers: Vec::new(),
        };
        for arg in args {
            let (key, value) = arg
                .split_once('=')
                .with_context(|| format!("invalid filter {arg:?}"))?;
            match key {
                "dangling" => {
                    filters.dangling = Some(match value {
                        "true" | "1" => true,
                        "false" | "0" => false,
                        _ => bail!("invalid filter 'dangling={value}'"),
                    })
                }
                "name" => filters.names.push(value.into()),
                "label" => {
                    Label::parse(value)?;
                    filters.labels.push(value.into())
                }
                "driver" => filters.drivers.push(value.into()),
                _ => bail!("invalid filter {key:?}"),
            }
        }
        Ok(filters)
    }

    fn matches(&self, volume: &Volume, in_use: bool) -> Result<bool> {
        Ok(self.dangling.is_none_or(|dangling| dangling != in_use)
            && (self.names.is_empty() || self.names.iter().any(|n| volume.name.contains(n)))
            && (self.drivers.is_empty() || self.drivers.contains(&volume.driver))
            && self
                .labels
                .iter()
                .map(|label| Label::parse(label))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .all(|label| label.matches_map(&volume.labels)))
    }
}

fn label_text(labels: &BTreeMap<String, String>) -> String {
    labels
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn row(volume: &Volume) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("Driver", volume.driver.clone()),
        ("Labels", label_text(&volume.labels)),
        ("Mountpoint", volume.mountpoint.display().to_string()),
        ("Name", volume.name.clone()),
        ("Scope", volume.scope.clone()),
    ])
}

fn context(row: &BTreeMap<&'static str, String>) -> TemplateContext {
    TemplateContext::from(TemplateValue::Object(
        row.iter()
            .map(|(key, value)| ((*key).to_owned(), TemplateValue::from(value.as_str())))
            .collect(),
    ))
}

fn list(store: &Store, quiet: bool, filter: &[String], format: &str) -> Result<()> {
    let filters = ListFilters::parse(filter)?;
    let users = store.volume_users()?;
    let mut volumes = Vec::new();
    for volume in store.volumes()? {
        if filters.matches(&volume, users.contains_key(&volume.name))? {
            volumes.push(volume);
        }
    }
    let mut out = io::stdout().lock();
    if quiet {
        for volume in volumes {
            writeln!(out, "{}", volume.name)?;
        }
        return Ok(());
    }
    let rows: Vec<_> = volumes.iter().map(row).collect();
    if format == "json" {
        for row in rows {
            serde_json::to_writer(&mut out, &row)?;
            writeln!(out)?;
        }
        return Ok(());
    }
    let (body, table) = match format {
        "table" => ("{{.Driver}}\t{{.Name}}", true),
        _ => format
            .strip_prefix("table ")
            .map_or((format, false), |body| (body, true)),
    };
    let template = parse_template("volume", body)?;
    let header = BTreeMap::from([
        ("Driver", "DRIVER".to_owned()),
        ("Labels", "LABELS".into()),
        ("Mountpoint", "MOUNTPOINT".into()),
        ("Name", "VOLUME NAME".into()),
        ("Scope", "SCOPE".into()),
    ]);
    let contexts = table
        .then(|| context(&header))
        .into_iter()
        .chain(rows.iter().map(context));
    write_template(out, &template, table, contexts)
}

fn confirm(message: &str) -> Result<bool> {
    let mut out = io::stdout().lock();
    writeln!(out, "WARNING! This will remove {message}.")?;
    write!(out, "Are you sure you want to continue? [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn prune(store: &Store, options: PruneOptions) -> Result<()> {
    let mut include = Vec::new();
    let mut exclude = Vec::new();
    for arg in &options.filter {
        match arg.split_once('=') {
            Some(("label", value)) => include.push(Label::parse(value)?),
            Some(("label!", value)) => exclude.push(Label::parse(value)?),
            _ => bail!("invalid prune filter {arg:?}"),
        }
    }
    let scope = if options.all {
        "all local volumes not used by at least one container"
    } else {
        "anonymous local volumes not used by at least one container"
    };
    if !options.force && !confirm(scope)? {
        return Ok(());
    }
    let (deleted, reclaimed) = store.prune_volumes(options.all, &include, &exclude)?;
    let mut out = io::stdout().lock();
    if !deleted.is_empty() {
        writeln!(out, "Deleted Volumes:")?;
        for name in deleted {
            writeln!(out, "{name}")?;
        }
        writeln!(out)?;
    }
    writeln!(out, "Total reclaimed space: {}", size_text(reclaimed, true))?;
    Ok(())
}

pub fn run(store: &Store, action: Action) -> Result<()> {
    match action {
        Action::Create {
            driver,
            options,
            labels,
            name,
        } => {
            ensure!(driver == "local", "unsupported volume driver {driver:?}");
            let options = local_options(parse_options(&options)?)?;
            if let Some(name) = &name {
                validate_name(name)?;
            }
            let labels = parse_labels(&labels)?;
            let _lock = store.lock()?;
            let (volume, _) = store.ensure_volume(name.as_deref(), labels, options)?;
            println!("{}", volume.name);
        }
        Action::Ls {
            quiet,
            filter,
            format,
        } => list(store, quiet, &filter, &format)?,
        Action::Inspect { names } => {
            let volumes = names
                .iter()
                .map(|name| store.existing_volume(name))
                .collect::<Result<Vec<_>>>()?;
            println!("{}", serde_json::to_string_pretty(&volumes)?);
        }
        Action::Rm { force, names } => {
            let _lock = store.lock()?;
            let users = store.volume_users()?;
            let mut failed = false;
            for name in names {
                let result = (|| -> Result<bool> {
                    if store.volume(&name)?.is_none() {
                        ensure!(force, "no such volume: {name}");
                        return Ok(false);
                    }
                    if let Some(ids) = users.get(&name) {
                        let ids: BTreeSet<_> = ids.iter().map(|id| &id[..12]).collect();
                        bail!(
                            "remove {name}: volume is in use - [{}]",
                            ids.into_iter().collect::<Vec<_>>().join(", ")
                        );
                    }
                    store.remove_volume_locked(&name)?;
                    Ok(true)
                })();
                match result {
                    Ok(true) => println!("{name}"),
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("bocker: {error:#}");
                        failed = true;
                    }
                }
            }
            ensure!(!failed, "one or more volumes could not be removed");
        }
        Action::Prune(options) => prune(store, options)?,
    }
    Ok(())
}

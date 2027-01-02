//! `-v`, `--mount`, `--tmpfs` and image `VOLUME` parsing, and attaching the
//! results to a new container's root filesystem.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    os::unix::fs::{MetadataExt, lchown, symlink},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Create,
    user_namespace::{where_permitted, with_all_users},
};
use crate::{
    image::layers,
    store::Store,
    volumes::{self, ANONYMOUS_LABEL},
};

/// A mount as recorded in `container.json` and shown by `inspect`.
#[derive(Clone, Deserialize, Serialize)]
pub struct MountRecord {
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(rename = "Name", default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "Source")]
    pub source: String,
    #[serde(rename = "Destination")]
    pub destination: String,
    #[serde(rename = "RW")]
    pub rw: bool,
}

enum Source {
    /// A host path, mounted recursively unless `bind-recursive=disabled`.
    Bind {
        path: PathBuf,
        recursive: bool,
    },
    Volume {
        name: Option<String>,
        nocopy: bool,
        /// Driver options for a volume this mount creates (`volume-opt`).
        options: BTreeMap<String, String>,
    },
    Tmpfs(Vec<String>),
}

pub(crate) struct Planned {
    source: Source,
    pub(super) target: String,
    readonly: bool,
}

/// Normalizes an absolute container path and rejects kernel filesystems.
fn target(text: &str) -> Result<String> {
    let path = text
        .strip_prefix('/')
        .with_context(|| format!("mount target {text:?} must be absolute"))?;
    let relative = layers::safe_relative(Path::new(path))
        .with_context(|| format!("invalid mount target {text:?}"))?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "cannot mount over the container root"
    );
    ensure!(
        !["proc", "dev", "sys"]
            .iter()
            .any(|kernel| relative.starts_with(kernel)),
        "mount {text:?} must be outside /proc, /dev and /sys"
    );
    Ok(format!("/{}", relative.display()))
}

fn bind_source(text: &str) -> Result<PathBuf> {
    Path::new(text)
        .canonicalize()
        .with_context(|| format!("bind source path does not exist: {text}"))
}

fn named(text: &str) -> bool {
    !(text.starts_with('.') || text.contains('/'))
}

fn parse_volume(text: &str) -> Result<Planned> {
    let parts: Vec<&str> = text.split(':').collect();
    let (source, destination, mode) = match parts.as_slice() {
        [destination] => (None, *destination, ""),
        [destination, mode] if destination.starts_with('/') && !mode.starts_with('/') => {
            (None, *destination, *mode)
        }
        [source, destination] => (Some(*source), *destination, ""),
        [source, destination, mode] => (Some(*source), *destination, *mode),
        _ => bail!("invalid volume specification {text:?}: use [SOURCE:]TARGET[:MODE]"),
    };
    ensure!(
        source.is_none_or(|s| !s.is_empty()),
        "invalid volume specification {text:?}"
    );
    let mut readonly = false;
    let mut nocopy = false;
    for option in mode.split(',').filter(|o| !o.is_empty()) {
        match option {
            "ro" => readonly = true,
            "rw" => readonly = false,
            "nocopy" => nocopy = true,
            // SELinux relabeling has no effect in a rootless user namespace.
            "z" | "Z" => {}
            _ => bail!("invalid mode {option:?} in volume {text:?}"),
        }
    }
    let target = target(destination)?;
    let source = match source {
        Some(source) if !named(source) => {
            ensure!(!nocopy, "nocopy applies only to volumes: {text:?}");
            // Like Docker, `-v` creates a missing host directory.
            if fs::symlink_metadata(source).is_err() {
                fs::create_dir_all(source)
                    .with_context(|| format!("create bind source {source}"))?;
            }
            Source::Bind {
                path: bind_source(source)?,
                recursive: true,
            }
        }
        name => {
            if let Some(name) = name {
                volumes::validate_name(name)?;
            }
            Source::Volume {
                name: name.map(str::to_owned),
                nocopy,
                options: BTreeMap::new(),
            }
        }
    };
    Ok(Planned {
        source,
        target,
        readonly,
    })
}

fn flag(value: Option<&str>, field: &str) -> Result<bool> {
    match value {
        None | Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        Some(_) => bail!("invalid boolean in '{field}'"),
    }
}

const TMPFS_DEFAULTS: [&str; 3] = ["noexec", "nosuid", "nodev"];

fn parse_mount(text: &str) -> Result<Planned> {
    let mut kind = "volume";
    let mut source = None;
    let mut destination = None;
    let mut readonly = false;
    let mut nocopy = None;
    let mut tmpfs = Vec::new();
    let mut recursive = None;
    let mut volume_opts: Vec<String> = Vec::new();
    let mut volume_key = None;
    for field in text.split(',') {
        let (key, value) = field
            .split_once('=')
            .map_or((field, None), |(key, value)| (key, Some(value)));
        let required = || value.with_context(|| format!("missing value in '{field}'"));
        match key {
            "type" => kind = required()?,
            "src" | "source" => source = Some(required()?),
            "dst" | "destination" | "target" => destination = Some(required()?),
            "readonly" | "ro" => readonly = flag(value, field)?,
            "volume-nocopy" => nocopy = Some(flag(value, field)?),
            "volume-opt" => {
                volume_opts.push(required()?.to_owned());
                volume_key.get_or_insert(key);
            }
            "volume-driver" => {
                let driver = required()?;
                ensure!(driver == "local", "unsupported volume driver {driver:?}");
                volume_key.get_or_insert(key);
            }
            "tmpfs-size" => {
                let bytes = super::runtime_options::size(required()?)?;
                tmpfs.push((key, format!("size={bytes}")));
            }
            "tmpfs-mode" => {
                let mode = required()?;
                u32::from_str_radix(mode, 8)
                    .ok()
                    .filter(|mode| *mode <= 0o7777)
                    .with_context(|| format!("invalid tmpfs mode in '{field}'"))?;
                tmpfs.push((key, format!("mode={mode}")));
            }
            "bind-recursive" => {
                recursive = Some(match required()? {
                    "enabled" => true,
                    "disabled" => false,
                    other => {
                        bail!("unsupported bind-recursive value {other:?}: use enabled or disabled")
                    }
                })
            }
            "consistency" => {}
            _ => bail!("unexpected key '{key}' in '{field}'"),
        }
    }
    let destination = target(destination.context("target is required")?)?;
    if kind != "bind" && recursive.is_some() {
        bail!("unexpected key 'bind-recursive' for mount type {kind:?}");
    }
    if kind != "volume" && nocopy.is_some() {
        bail!("unexpected key 'volume-nocopy' for mount type {kind:?}");
    }
    if let Some(key) = volume_key.filter(|_| kind != "volume") {
        bail!("unexpected key '{key}' for mount type {kind:?}");
    }
    if let Some((key, _)) = tmpfs.first().filter(|_| kind != "tmpfs") {
        bail!("unexpected key '{key}' for mount type {kind:?}");
    }
    let source = match kind {
        "bind" => {
            let path = source.context("source is required for bind mounts")?;
            Source::Bind {
                path: bind_source(path).map_err(|error| {
                    anyhow::anyhow!("invalid mount config for type \"bind\": {error:#}")
                })?,
                recursive: recursive.unwrap_or(true),
            }
        }
        "volume" => {
            if let Some(name) = source {
                volumes::validate_name(name)?;
            }
            Source::Volume {
                name: source.map(str::to_owned),
                nocopy: nocopy.unwrap_or(false),
                options: volumes::local_options(volumes::parse_options(&volume_opts)?)?,
            }
        }
        "tmpfs" => {
            ensure!(source.is_none(), "source is not supported for tmpfs mounts");
            let mut options: Vec<String> = TMPFS_DEFAULTS.map(str::to_owned).into();
            options.extend(tmpfs.into_iter().map(|(_, option)| option));
            Source::Tmpfs(options)
        }
        _ => bail!("invalid mount type {kind:?}: use bind, volume or tmpfs"),
    };
    Ok(Planned {
        source,
        target: destination,
        readonly,
    })
}

fn parse_tmpfs(text: &str) -> Result<Planned> {
    let (path, extra) = text.split_once(':').unwrap_or((text, ""));
    let target = target(path)?;
    let mut options: Vec<String> = TMPFS_DEFAULTS.map(str::to_owned).into();
    let mut readonly = false;
    for option in extra.split(',').filter(|o| !o.is_empty()) {
        match option {
            "ro" => readonly = true,
            "rw" => readonly = false,
            "exec" | "suid" | "dev" => options.retain(|o| o != &format!("no{option}")),
            _ => {}
        }
        if !matches!(option, "ro" | "rw") && !options.iter().any(|o| o == option) {
            options.push(option.to_owned());
        }
    }
    Ok(Planned {
        source: Source::Tmpfs(options),
        target,
        readonly,
    })
}

/// Splits a `--volumes-from` into the container and whether it is read-only.
fn volumes_from(text: &str) -> Result<(&str, bool)> {
    let (container, mode) = text.split_once(':').unwrap_or((text, ""));
    ensure!(!container.is_empty(), "--volumes-from needs a container");
    let mut readonly = false;
    for option in mode.split(',').filter(|option| !option.is_empty()) {
        match option {
            "ro" => readonly = true,
            "rw" | "z" | "Z" => {}
            _ => bail!("invalid mode {option:?} in --volumes-from {text:?}"),
        }
    }
    Ok((container, readonly))
}

pub(crate) fn parse_volumes_from(text: &str) -> Result<String> {
    volumes_from(text).map(|_| text.to_owned())
}

pub(super) fn parse_driver(text: &str) -> Result<String> {
    ensure!(
        matches!(text, "" | "local"),
        "unsupported volume driver {text:?}: Bocker has only local"
    );
    Ok(text.to_owned())
}

/// Parses every mount flag, and adds the mounts of other containers and
/// anonymous volumes for image `VOLUME` paths where no explicit mount is.
/// Nothing is created yet.
pub(crate) fn plan(
    options: &Create,
    config: &Value,
    inherited: Vec<Planned>,
) -> Result<Vec<Planned>> {
    let mut planned = Vec::new();
    for text in &options.mounts {
        planned.push(parse_volume(text)?);
    }
    for text in &options.mount_specs {
        planned.push(parse_mount(text)?);
    }
    for text in &options.tmpfs {
        planned.push(parse_tmpfs(text)?);
    }
    let mut targets = BTreeSet::new();
    for mount in &planned {
        ensure!(
            targets.insert(mount.target.clone()),
            "duplicate mount point: {}",
            mount.target
        );
    }
    // Of two containers with a mount at the same place, the last wins.
    for mount in inherited.into_iter().rev() {
        if targets.insert(mount.target.clone()) {
            planned.push(mount);
        }
    }
    if let Some(declared) = config["Volumes"].as_object() {
        for path in declared.keys() {
            let target = target(path).with_context(|| format!("image VOLUME {path}"))?;
            if targets.insert(target.clone()) {
                planned.push(Planned {
                    source: Source::Volume {
                        options: BTreeMap::new(),
                        name: None,
                        nocopy: false,
                    },
                    target,
                    readonly: false,
                });
            }
        }
    }
    for mount in &mut planned {
        if let Source::Volume { name, .. } = &mut mount.source
            && name.is_none()
        {
            *name = options.kept_volumes.get(&mount.target).cloned();
        }
    }
    // A folder goes before those in it, which it would hide otherwise.
    planned.sort_by_key(|mount| mount.target.matches('/').count());
    Ok(planned)
}

/// Creates the mount point in the root filesystem: a file for file binds,
/// a directory otherwise.
fn mount_point(root: &Path, target: &str, file: bool) -> Result<PathBuf> {
    let relative = layers::safe_relative(Path::new(&target[1..]))?;
    let path = layers::safe_parent(root, &relative, true)?;
    match fs::symlink_metadata(&path) {
        Ok(entry) if file => ensure!(
            entry.is_file(),
            "cannot bind a file over {target}: it is not a file in the image"
        ),
        Ok(entry) => ensure!(
            entry.is_dir(),
            "mount target {target} must be a directory in the image"
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if file {
                fs::File::create(&path)?;
            } else {
                fs::create_dir(&path)?;
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(path)
}

/// Copies what is in a folder, and its permissions. With `owners`, root of a
/// user namespace also gives the copies the owners.
pub(crate) fn copy_tree(from: &Path, to: &Path, owners: bool) -> Result<()> {
    // SAFETY: geteuid has no preconditions.
    let owners = owners && unsafe { libc::geteuid() } == 0;
    let give = |from: &Path, to: &Path| -> Result<()> {
        let metadata = fs::symlink_metadata(from)?;
        if owners {
            lchown(to, Some(metadata.uid()), Some(metadata.gid()))?;
        }
        // After that, because a new owner clears the setuid bit.
        if !metadata.is_symlink() {
            fs::set_permissions(to, metadata.permissions())?;
        }
        Ok(())
    };
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(&destination)?;
            copy_tree(&source, &destination, owners)?;
        } else if kind.is_symlink() {
            symlink(fs::read_link(&source)?, &destination)?;
            give(&source, &destination)?;
        } else if kind.is_file() {
            fs::copy(&source, &destination)?;
            give(&source, &destination)?;
        }
    }
    // Last, because this can close the folder to writing.
    give(from, to)
}

fn bind_options(readonly: bool, recursive: bool) -> Vec<&'static str> {
    vec![
        if recursive { "rbind" } else { "bind" },
        "nosuid",
        "nodev",
        if readonly { "ro" } else { "rw" },
    ]
}

impl Store {
    /// The volumes and binds of the containers in `--volumes-from`. Docker
    /// leaves out a tmpfs, too.
    pub(super) fn mounts_from(&self, containers: &[String]) -> Result<Vec<Planned>> {
        let mut planned = Vec::new();
        for text in containers {
            let (name, readonly) = volumes_from(text)?;
            let container = self.resolve_container(name)?;
            let spec: Value = serde_json::from_slice(&fs::read(
                self.bundle(&container.key)?.join("config.json"),
            )?)?;
            for mount in &container.mounts {
                let source =
                    match (mount.kind.as_str(), &mount.name) {
                        ("volume", Some(name)) => Source::Volume {
                            name: Some(name.clone()),
                            nocopy: true,
                            options: BTreeMap::new(),
                        },
                        ("bind", _) => Source::Bind {
                            path: bind_source(&mount.source)?,
                            recursive: !spec["mounts"].as_array().into_iter().flatten().any(
                                |given| {
                                    given["destination"] == mount.destination.as_str()
                                        && given["options"][0] == "bind"
                                },
                            ),
                        },
                        _ => continue,
                    };
                planned.push(Planned {
                    source,
                    target: mount.destination.clone(),
                    readonly: readonly || !mount.rw,
                });
            }
        }
        Ok(planned)
    }

    /// Creates volumes and mount points for planned mounts. Volumes created
    /// here are pushed to `created` so a failed create can remove them. The
    /// caller holds the store lock.
    pub(crate) fn attach_mounts(
        &self,
        planned: &[Planned],
        root: &Path,
        created: &mut Vec<String>,
    ) -> Result<(Vec<Value>, Vec<MountRecord>)> {
        let mut spec = Vec::new();
        let mut records = Vec::new();
        for mount in planned {
            let target = &mount.target;
            let rw = !mount.readonly;
            match &mount.source {
                Source::Bind {
                    path: source,
                    recursive,
                } => {
                    where_permitted(|| mount_point(root, target, !source.is_dir()))?;
                    spec.push(
                        json!({"destination": target, "type": "bind", "source": source,
                        "options": bind_options(mount.readonly, *recursive)}),
                    );
                    records.push(MountRecord {
                        kind: "bind".into(),
                        name: None,
                        source: source.display().to_string(),
                        destination: target.clone(),
                        rw,
                    });
                }
                Source::Volume {
                    name,
                    nocopy,
                    options,
                } => {
                    let labels = if name.is_none() {
                        BTreeMap::from([(ANONYMOUS_LABEL.to_owned(), String::new())])
                    } else {
                        BTreeMap::new()
                    };
                    let (volume, new) =
                        self.ensure_volume(name.as_deref(), labels, options.clone())?;
                    if new {
                        created.push(volume.name.clone());
                    }
                    let source = volume.source();
                    if let Some(device) = volume.device() {
                        fs::metadata(device).map_err(|error| {
                            anyhow::anyhow!(
                                "mount volume {}: device {device}: {error}",
                                volume.name
                            )
                        })?;
                    }
                    let directory = where_permitted(|| mount_point(root, target, false))?;
                    // The folder can be closed to this user.
                    let empty = || Ok(fs::read_dir(&source)?.next().is_none());
                    if !nocopy && where_permitted(empty)? {
                        // A folder of the host stays the user's.
                        let owners = volume.device().is_none();
                        with_all_users(|_| copy_tree(&directory, &source, owners)).with_context(
                            || format!("copy {target} into volume {}", volume.name),
                        )?;
                    }
                    spec.push(json!({"destination": target, "type": "bind",
                        "source": source, "options": bind_options(mount.readonly, true)}));
                    records.push(MountRecord {
                        kind: "volume".into(),
                        name: Some(volume.name.clone()),
                        source: source.display().to_string(),
                        destination: target.clone(),
                        rw,
                    });
                }
                Source::Tmpfs(options) => {
                    where_permitted(|| mount_point(root, target, false))?;
                    let mut options = options.clone();
                    if mount.readonly {
                        options.push("ro".into());
                    }
                    spec.push(
                        json!({"destination": target, "type": "tmpfs", "source": "tmpfs",
                        "options": options}),
                    );
                    records.push(MountRecord {
                        kind: "tmpfs".into(),
                        name: None,
                        source: String::new(),
                        destination: target.clone(),
                        rw,
                    });
                }
            }
        }
        Ok((spec, records))
    }
}

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::{ErrorKind, Write},
    os::unix::fs::{FileTypeExt, MetadataExt, lchown},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde_json::{Value, json};

use crate::{
    builder::{
        copy::{Copy, Reads},
        layer_cache::{ByPath, LayerCache, Manifest, State, key},
        parser::{Heredoc, Instruction},
        substitution::{Words, expand_args},
    },
    containers::{
        platform,
        user_namespace::{Ids, where_permitted, with_all_users},
    },
    image::config::{add_env, command, timestamp},
    image::layers,
    image::reference::parse_tag,
    networks::files::{build_hosts, parse_extra_host},
    registry::{self, PullPolicy},
    store::{Store, digest},
};

pub(crate) mod cache;
pub(crate) mod context;
mod copy;
mod git;
mod layer_cache;
mod mode;
pub(crate) mod parser;
mod patterns;
mod plan;
pub(crate) mod substitution;

mod run;

pub(crate) use patterns::{Patterns, clean};

#[derive(Args, Default)]
pub struct Build {
    /// Name the image (repeat for several names; without it the image is
    /// stored untagged)
    #[arg(short, long)]
    pub tag: Vec<String>,
    /// Build only up to this stage (`FROM ... AS STAGE`)
    #[arg(long)]
    pub target: Option<String>,
    /// Set an image label: KEY=VALUE
    #[arg(long = "label", value_name = "KEY=VALUE")]
    pub labels: Vec<String>,
    /// Path of the Dockerfile (default: CONTEXT/Dockerfile), or - to read it
    /// from stdin
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    /// A Dockerfile that is not in a file.
    #[arg(skip)]
    pub dockerfile: Option<String>,
    /// Set a build argument: KEY=VALUE, or KEY to take its value from the
    /// environment
    #[arg(long = "build-arg", value_name = "KEY=VALUE")]
    pub build_args: Vec<String>,
    #[arg(long, default_value = "none", value_parser = ["none", "host"])]
    pub network: String,
    /// Give `RUN --mount=type=secret` a secret: id=ID with src=PATH or
    /// env=VAR
    #[arg(long = "secret", value_name = "id=ID,src=PATH")]
    pub secrets: Vec<String>,
    /// Secrets by ID, beside those of `secrets`.
    #[arg(skip)]
    pub secret_values: BTreeMap<String, Vec<u8>>,
    /// Give `RUN --mount=type=ssh` an SSH agent: default (SSH_AUTH_SOCK) or
    /// ID=SOCKET
    #[arg(long, value_name = "default|ID=SOCKET")]
    pub ssh: Vec<String>,
    /// Run every step again instead of using the results of earlier builds
    #[arg(long)]
    pub no_cache: bool,
    /// Ask the registry for a newer version of every image that the build uses
    #[arg(long)]
    pub pull: bool,
    /// Print only the image ID. The output of a step is shown if it fails
    #[arg(short, long)]
    pub quiet: bool,
    /// Write the image ID to a file
    #[arg(long, value_name = "FILE")]
    pub iidfile: Option<PathBuf>,
    /// Add a host-to-IP mapping to /etc/hosts in RUN steps (IP may be
    /// host-gateway)
    #[arg(long = "add-host", value_name = "HOST:IP")]
    pub add_hosts: Vec<String>,
    /// Size of /dev/shm in RUN steps
    #[arg(long, value_name = "BYTES")]
    pub shm_size: Option<String>,
    /// Set a resource limit for RUN steps as TYPE=SOFT[:HARD]
    #[arg(long = "ulimit", value_name = "TYPE=SOFT[:HARD]")]
    pub ulimits: Vec<String>,
    /// Folder with the files of the build, or - to read a Dockerfile or a tar
    /// archive from stdin
    pub context: PathBuf,
}

impl Build {
    /// The settings that `RUN` steps get from the options.
    pub fn step_settings(&self) -> Result<run::Settings> {
        let settings = run::Settings {
            network: self.network.clone(),
            hosts: self
                .add_hosts
                .iter()
                .map(|host| parse_extra_host(host))
                .collect::<Result<_>>()?,
            // As in Docker, 0 is the usual size.
            shm_size: self.shm_size.clone().filter(|size| size != "0"),
            ulimits: self.ulimits.clone(),
            quiet: self.quiet,
        };
        settings.runtime().validate()?;
        Ok(settings)
    }
}

/// The images that a build uses, which are pulled if they are missing or, with
/// `--pull`, once in each build.
struct Images<'a> {
    store: &'a Store,
    pull: bool,
    quiet: bool,
    pulled: RefCell<BTreeSet<String>>,
}

impl Images<'_> {
    fn ensure(&self, image: &str) -> Result<()> {
        let policy = match self.pull && !self.pulled.borrow().contains(image) {
            true => PullPolicy::Always,
            false => PullPolicy::Missing,
        };
        let pulled = registry::obtain_image(self.store, image, policy, false, None)
            .with_context(|| format!("pull {image}"))?;
        if let Some(name) = pulled.filter(|_| !self.quiet) {
            eprintln!("Pulled {name}");
        }
        self.pulled.borrow_mut().insert(image.to_owned());
        Ok(())
    }
}

struct Stage {
    directory: layers::Staging,
    config: Value,
    shell: Vec<String>,
    history: Vec<Value>,
    /// The build arguments this stage declared, with their values.
    args: BTreeMap<String, String>,
    files: RefCell<Files>,
    /// The layer cache's key for the files as they are now, or `None` once
    /// a step's changes could not be kept.
    state: Option<String>,
}

/// A stage's files. Image layers and cached steps are unpacked only when
/// something needs them, so a build that is all cached unpacks nothing.
#[derive(Default)]
struct Files {
    /// The layers these files come from, in order.
    layers: Vec<Layer>,
    /// How many of them are in the root filesystem.
    applied: usize,
    /// Owners (uid, gid) that files can't have on disk, by path relative to
    /// the root filesystem: without subordinate IDs all but root, and with
    /// them only high numbers. The snapshot takes those owners from here.
    owners: Owners,
    /// The files after the last step, where known.
    manifest: Option<Manifest>,
}

/// A layer, linked into its stage's directory so that nothing removes it.
struct Layer {
    path: PathBuf,
    /// Whether a cached step made it, not an image.
    cached: bool,
}

/// Marks an error from unpacking a cached step: the build can still run
/// without the cache.
#[derive(Debug)]
struct CacheDamaged;

impl std::fmt::Display for CacheDamaged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("could not use the build cache")
    }
}

/// What the builder says after a step it took from the cache, as Docker does.
const USING_CACHE: &str = " ---> Using cache";

type Owners = BTreeMap<PathBuf, (u64, u64)>;

/// A path inside a layer or snapshot, without a leading `./` or `/`.
fn layer_path(path: &Path) -> PathBuf {
    path.components()
        .filter(|component| matches!(component, std::path::Component::Normal(_)))
        .collect()
}

/// Records the owners a layer gives its files, after its whiteouts, where
/// they aren't in `ids` and so can't be on disk.
fn layer_owners(layer: &Path, owners: &mut Owners, ids: &Ids) -> Result<()> {
    let mut archive = tar::Archive::new(layers::decoded(File::open(layer)?)?);
    for entry in archive.entries()? {
        let entry = entry?;
        let path = layer_path(&entry.path()?);
        if let Some(name) = layers::whiteout(&path) {
            let parent = path.parent().unwrap_or(Path::new("")).to_owned();
            let removed = if name == b".wh..opq" {
                parent.clone()
            } else {
                use std::os::unix::ffi::OsStrExt;
                parent.join(std::ffi::OsStr::from_bytes(name))
            };
            owners.retain(|owned, _| !(owned.starts_with(&removed) && owned != &parent));
            continue;
        }
        let header = entry.header();
        // A blank or malformed ID field reads as 0, as other tar readers do.
        let owner = (header.uid().unwrap_or(0), header.gid().unwrap_or(0));
        record(owners, path, owner, ids);
    }
    Ok(())
}

fn record(owners: &mut Owners, path: PathBuf, owner: (u64, u64), ids: &Ids) {
    if ids.has(owner.0, owner.1) {
        owners.remove(&path);
    } else {
        owners.insert(path, owner);
    }
}

/// `--chown` as numeric IDs, resolved against the stage's own passwd and
/// group files, as in Docker.
fn chown_ids(root: &Path, spec: &str) -> Result<(u64, u64)> {
    // A number alone is also the group, and a name has the group in the image.
    if let Ok(id) = spec.parse::<u32>() {
        return Ok((id.into(), id.into()));
    }
    where_permitted(|| {
        let user = crate::containers::users::resolve(root, spec, &[])?;
        Ok((user.uid.into(), user.gid.into()))
    })
}

/// Build arguments Docker passes to `RUN` without an `ARG` instruction.
const PROXY_ARGS: [&str; 10] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "FTP_PROXY",
    "ftp_proxy",
    "NO_PROXY",
    "no_proxy",
    "ALL_PROXY",
    "all_proxy",
];

/// `--build-arg` values: `KEY=VALUE`, or `KEY` for the variable's value in
/// this environment (skipped when it isn't set), as the Docker CLI does.
fn parse_build_args(values: &[String]) -> Result<BTreeMap<String, String>> {
    let mut args = BTreeMap::new();
    for value in values {
        let (name, value) = match value.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (value.as_str(), std::env::var(value).ok()),
        };
        ensure!(!name.is_empty(), "invalid build argument {value:?}");
        if let Some(value) = value {
            args.insert(name.to_owned(), value);
        }
    }
    Ok(args)
}

/// The names and defaults an `ARG` instruction declares.
fn declared_args(text: &str) -> Result<Vec<(String, Option<String>)>> {
    shell_words::split(text)?
        .into_iter()
        .map(|word| {
            let (name, default) = match word.split_once('=') {
                Some((name, default)) => (name.to_owned(), Some(default.to_owned())),
                None => (word, None),
            };
            ensure!(
                name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "invalid ARG name {name:?}"
            );
            Ok((name, default))
        })
        .collect()
}

/// The JSON form of arguments. Anything else, such as `[a-z].txt /x/`, is
/// for the shell form.
fn json_words(args: &str) -> Option<Vec<String>> {
    serde_json::from_str(args).ok()
}

/// How an instruction's arguments are read after substitution, or `None`
/// when Docker doesn't substitute in it.
fn substitution(instruction: &str, args: &str) -> Option<Words> {
    match instruction {
        "ENV" | "LABEL" | "ARG" => Some(Words::Shell),
        "COPY" | "ADD" | "VOLUME" if json_words(args).is_some() => Some(Words::Json),
        "COPY" | "ADD" => Some(Words::Shell),
        "FROM" | "WORKDIR" | "USER" | "EXPOSE" | "VOLUME" | "STOPSIGNAL" => Some(Words::Raw),
        _ => None,
    }
}

impl Stage {
    /// A variable's value for substitution: the image environment wins over
    /// a build argument, as in Docker.
    fn variable(&self, name: &str, build_args: &BTreeMap<String, String>) -> Option<String> {
        self.config["config"]["Env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|entry| {
                entry
                    .split_once('=')
                    .filter(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_owned())
            })
            .or_else(|| self.args.get(name).cloned())
            .or_else(|| {
                PROXY_ARGS
                    .contains(&name)
                    .then(|| build_args.get(name).cloned())
                    .flatten()
            })
    }

    /// `KEY=VALUE` entries for the build arguments `RUN` sees, leaving out
    /// names the image environment sets.
    fn run_env(&self, build_args: &BTreeMap<String, String>) -> Vec<String> {
        let set: BTreeSet<&str> = self.config["config"]["Env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.as_str()?.split_once('=').map(|(key, _)| key))
            .collect();
        let proxies = build_args
            .iter()
            .filter(|(name, _)| PROXY_ARGS.contains(&name.as_str()));
        self.args
            .iter()
            .chain(proxies)
            .filter(|(name, _)| !set.contains(name.as_str()))
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    }

    /// The root filesystem, unpacked up to the last step.
    fn root(&self) -> Result<PathBuf> {
        let root = self.directory.path().join("rootfs");
        let files = &mut *self.files.borrow_mut();
        if files.applied == files.layers.len() {
            return Ok(root);
        }
        files.manifest = None;
        let mut owners = std::mem::take(&mut files.owners);
        let missing = &files.layers[files.applied..];
        // An error comes with whether a cached step caused it.
        let applied = with_all_users(|ids| {
            for layer in missing {
                let applied = layers::apply(&layer.path, &root, ids)
                    .and_then(|()| layer_owners(&layer.path, &mut owners, ids));
                if let Err(error) = applied {
                    return Ok(Err((format!("{error:#}"), layer.cached)));
                }
            }
            Ok(Ok(ByPath(owners)))
        })?;
        match applied {
            Ok(owners) => files.owners = owners.0,
            Err((error, true)) => return Err(anyhow::anyhow!(error).context(CacheDamaged)),
            Err((error, false)) => bail!(error),
        }
        files.applied = files.layers.len();
        Ok(root)
    }

    /// Runs a step that changes files, or takes its changes from the cache.
    /// `inputs` is all the step reads besides the stage's files, or `None`
    /// when that is unknown. `say` gets the builder's lines.
    fn cached_step(
        &mut self,
        cache: &LayerCache,
        inputs: Option<Value>,
        description: &str,
        say: &mut dyn FnMut(&str),
        run: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let (Some(state), Some(inputs)) = (self.state.take(), inputs) else {
            return run(self);
        };
        let step = key(&json!([state, inputs]));
        let number = self.files.get_mut().layers.len();
        let path = self.directory.path().join(format!("layer-{number}"));
        if let Some(digest) = cache.find(&step, &path) {
            self.files
                .get_mut()
                .layers
                .push(Layer { path, cached: true });
            self.state = Some(key(&json!([step, digest])));
            say(USING_CACHE);
            return Ok(());
        }
        let root = self.root()?;
        let files = self.files.get_mut();
        let owners = files.owners.clone();
        let before = match files.manifest.take() {
            Some(manifest) => Ok(manifest),
            None => {
                with_all_users(|_| Ok(ByPath(layer_cache::manifest(&root)?))).map(|files| files.0)
            }
        };
        if let Ok(before) = &before {
            layer_cache::settle(before);
        }
        run(self)?;
        let files = self.files.get_mut();
        let saved = before.and_then(|before| {
            let after = with_all_users(|_| {
                let (mut after, readable) = layer_cache::readable(&root)?;
                layer_cache::write_changes(
                    &root,
                    State {
                        files: &before,
                        owners: &owners,
                    },
                    State {
                        files: &after,
                        owners: &files.owners,
                    },
                    std::io::BufWriter::new(File::create(&path)?),
                )?;
                readable.close(&mut after)?;
                Ok(ByPath(after))
            })?;
            files.manifest = Some(after.0);
            cache.save(&step, description, &path)
        });
        match saved {
            Ok(digest) => {
                files.layers.push(Layer { path, cached: true });
                files.applied += 1;
                self.state = Some(key(&json!([step, digest])));
            }
            Err(error) => {
                let _ = fs::remove_file(&path);
                say(&format!(
                    "[Warning] The rest of this stage is not cached: {error:#}"
                ));
            }
        }
        Ok(())
    }

    fn cwd(&self) -> &str {
        self.config["config"]["WorkingDir"]
            .as_str()
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or("/")
    }
}

/// The stages of a build that are complete, and the images that `--from`
/// took files from.
#[derive(Default)]
struct Stages {
    /// In the order of the Dockerfile, with the name after `AS`. `None` for a
    /// stage that the build doesn't need.
    built: Vec<Option<(Option<String>, Stage)>>,
    images: BTreeMap<String, Stage>,
}

impl Stages {
    fn named(&self, name: &str) -> Option<&Stage> {
        let same = |alias: &str| alias.eq_ignore_ascii_case(name);
        self.built
            .iter()
            .rev()
            .flatten()
            .find(|(alias, _)| alias.as_deref().is_some_and(same))
            .map(|(_, stage)| stage)
    }

    /// The stage or image of a `--from`: a name, a number or an image.
    fn get(&self, from: &str) -> Option<&Stage> {
        self.named(from)
            .or_else(|| Some(&self.built.get(from.parse::<usize>().ok()?)?.as_ref()?.1))
            .or_else(|| self.images.get(from))
    }

    /// Opens the image `from`, unless it is a stage. `later` has the names of
    /// the stages that come after this one.
    fn open(&mut self, images: &Images, from: &str, later: &[String]) -> Result<()> {
        if self.get(from).is_some() {
            return Ok(());
        }
        ensure!(
            !from.chars().all(|c| c.is_ascii_digit()),
            "invalid stage index {from}"
        );
        ensure!(
            !later.iter().any(|name| name.eq_ignore_ascii_case(from)),
            "build stage {from} must come before the stage that uses it"
        );
        let image = stage(images, from, self)?;
        self.images.insert(from.to_owned(), image);
        Ok(())
    }
}

fn stage(images: &Images, base: &str, previous: &Stages) -> Result<Stage> {
    let store = images.store;
    let directory = tempfile::Builder::new()
        .prefix("build-")
        .tempdir_in(&store.root)?;
    let directory = layers::Staging::from(directory);
    let root = directory.path().join("rootfs");
    fs::create_dir(&root)?;
    let mut files = Files::default();
    let mut add = |source: &Path, cached: bool| -> Result<()> {
        let number = files.layers.len();
        let path = directory.path().join(format!("layer-{number}"));
        // Where links aren't possible, a copy does.
        if fs::hard_link(source, &path).is_err() {
            fs::copy(source, &path).with_context(|| format!("open {}", source.display()))?;
        }
        files.layers.push(Layer { path, cached });
        Ok(())
    };
    if let Some(base) = previous.named(base) {
        if base.state.is_some() {
            for layer in &base.files.borrow().layers {
                add(&layer.path, layer.cached)?;
            }
        } else {
            let tar = snapshot(&base.root()?, directory.path(), &base.files.borrow().owners)?;
            let mut owners = Owners::new();
            let owners = with_all_users(|ids| {
                layers::apply(tar.path(), &root, ids)?;
                layer_owners(tar.path(), &mut owners, ids)?;
                Ok(ByPath(owners))
            })?;
            files.owners = owners.0;
        }
        return Ok(Stage {
            directory,
            config: base.config.clone(),
            shell: base.shell.clone(),
            history: base.history.clone(),
            args: BTreeMap::new(),
            files: RefCell::new(files),
            state: base.state.clone(),
        });
    }
    let state;
    let config = if base.eq_ignore_ascii_case("scratch") {
        state = key(&json!(["scratch", platform()]));
        json!({"os":"linux","architecture":platform(),"config": {}})
    } else {
        images.ensure(base)?;
        let _lock = store.lock()?;
        let index = store.index()?;
        let image = index.resolve(base)?;
        for layer in &image.layers {
            add(&store.layer(layer), false)?;
        }
        state = key(&json!(["image", image.id]));
        image.config.clone()
    };
    let history = config["history"].as_array().cloned().unwrap_or_default();
    Ok(Stage {
        directory,
        config,
        shell: vec!["/bin/sh".into(), "-c".into()],
        history,
        args: BTreeMap::new(),
        files: RefCell::new(files),
        state: Some(state),
    })
}

/// The names an archive has for each file with several, by device and inode.
type Links = HashMap<(u64, u64), Vec<PathBuf>>;

/// Adds what isn't a directory. A file the archive already has under
/// another name becomes a hard link to it.
fn append_file<W: Write>(
    archive: &mut tar::Builder<W>,
    source: &Path,
    metadata: &fs::Metadata,
    target: &Path,
    links: &mut Links,
) -> Result<()> {
    let kind = metadata.file_type();
    if kind.is_file() && metadata.nlink() > 1 {
        let names = links.entry((metadata.dev(), metadata.ino())).or_default();
        names.push(target.to_owned());
        if names.len() > 1 {
            let mut header = tar::Header::new_gnu();
            header.set_metadata(metadata);
            header.set_entry_type(tar::EntryType::Link);
            header.set_size(0);
            archive.append_link(&mut header, target, &names[0])?;
            return Ok(());
        }
    }
    if kind.is_file() || kind.is_symlink() {
        archive.append_path_with_name(source, target)?;
    } else {
        ensure!(
            !kind.is_socket(),
            "{}: a socket cannot be archived",
            target.display()
        );
        let mut header = tar::Header::new_gnu();
        header.set_metadata(metadata); // with the file's type
        header.set_size(0);
        archive.append_data(&mut header, target, std::io::empty())?;
    }
    Ok(())
}

/// Archives a root filesystem as one layer.
fn snapshot(root: &Path, temp: &Path, owners: &Owners) -> Result<tempfile::NamedTempFile> {
    let path = with_all_users(|_| {
        let layer = write_snapshot(root, temp, owners)?;
        Ok(layer.into_temp_path().keep()?)
    })?;
    let file = File::open(&path)?;
    let path = tempfile::TempPath::try_from_path(path)?;
    Ok(tempfile::NamedTempFile::from_parts(file, path))
}

fn write_snapshot(root: &Path, temp: &Path, owners: &Owners) -> Result<tempfile::NamedTempFile> {
    let mut archive = tar::Builder::new(tempfile::NamedTempFile::new_in(temp)?);
    archive.follow_symlinks(false);
    archive.sparse(false); // `rewrite` and Docker need regular files
    let (files, _readable) = layer_cache::readable(root)?;
    let mut links = Links::new();
    let mut pending = vec![PathBuf::from(".")];
    while let Some(path) = pending.pop() {
        let source = root.join(&path);
        let metadata = fs::symlink_metadata(&source)?;
        if metadata.is_dir() {
            archive.append_dir(&path, &source)?;
            let mut children = fs::read_dir(&source)?
                .map(|entry| Ok(path.join(entry?.file_name())))
                .collect::<std::io::Result<Vec<_>>>()?;
            children.sort_by(|a, b| b.cmp(a));
            pending.extend(children);
        } else {
            append_file(&mut archive, &source, &metadata, &path, &mut links)?;
        }
    }
    let raw = archive.into_inner()?;
    // A name that `RUN` linked to a file has no owner recorded, but the file
    // may have one under another name.
    let mut owners = owners.clone();
    for names in links.into_values() {
        let names: Vec<_> = names.iter().map(|name| layer_path(name)).collect();
        if let Some(owner) = names.iter().find_map(|name| owners.get(name)).copied() {
            owners.extend(names.into_iter().map(|name| (name, owner)));
        }
    }
    // Give each entry the owner that the builder knows if it's not on disk.
    rewrite(raw.path(), temp, |path, header| {
        if let Some(stat) = files.get(&layer_path(path))
            && !header.entry_type().is_symlink()
        {
            header.set_mode(stat.mode());
        }
        let path = layer_path(path);
        let known = owners.get(&path);
        let (uid, gid) = match files.get(&path) {
            Some(stat) => stat.owner(known),
            None => known.copied().unwrap_or((0, 0)),
        };
        header.set_uid(uid);
        header.set_gid(gid);
        header.set_username("")?;
        header.set_groupname("")?;
        Ok(())
    })
}

/// Copies an archive, letting `change` adjust each entry's header.
fn rewrite(
    source: &Path,
    temp: &Path,
    mut change: impl FnMut(&Path, &mut tar::Header) -> Result<()>,
) -> Result<tempfile::NamedTempFile> {
    let output = tempfile::NamedTempFile::new_in(temp)?;
    {
        let mut archive = tar::Builder::new(output.as_file());
        let mut input = tar::Archive::new(File::open(source)?);
        for entry in input.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.into_owned();
            let mut header = entry.header().clone();
            change(&path, &mut header)?;
            let kind = header.entry_type();
            if kind.is_symlink() || kind.is_hard_link() {
                let link = entry
                    .link_name()?
                    .context("link without a target")?
                    .into_owned();
                archive.append_link(&mut header, &path, link)?;
            } else {
                archive.append_data(&mut header, &path, &mut entry)?;
            }
        }
        archive.finish()?;
    }
    Ok(output)
}

fn container_path(cwd: &str, path: &str) -> Result<PathBuf> {
    let joined = Path::new(cwd).join(path);
    layers::safe_relative(joined.strip_prefix("/")?)
}

/// Makes `WORKDIR`'s directory, unless the image has it. New folders belong to
/// the user of the image, as in Docker.
fn make_directory(stage: &mut Stage, directory: &Path) -> Result<()> {
    let root = stage.root()?;
    let owner = match stage.config["config"]["User"].as_str() {
        // Only a step that runs needs a user that the image has.
        Some(user) if !user.is_empty() => chown_ids(&root, user).unwrap_or((0, 0)),
        _ => (0, 0),
    };
    let relative = directory.strip_prefix("/")?;
    let mut owners = std::mem::take(&mut stage.files.get_mut().owners);
    let owners = with_all_users(|ids| {
        let mut path = root.clone();
        let mut new = Vec::new();
        for part in relative {
            path.push(part);
            if matches!(fs::symlink_metadata(&path), Err(error) if error.kind() == ErrorKind::NotFound)
            {
                new.push(path.clone());
            }
        }
        create_directory(&root, relative)?;
        for path in new {
            if ids.has_others() && ids.has(owner.0, owner.1) {
                lchown(&path, Some(owner.0 as u32), Some(owner.1 as u32))?;
            }
            record(
                &mut owners,
                path.strip_prefix(&root)?.to_owned(),
                owner,
                ids,
            );
        }
        Ok(ByPath(owners))
    })?;
    stage.files.get_mut().owners = owners.0;
    Ok(())
}

fn create_directory(root: &Path, relative: &Path) -> Result<()> {
    let mut opened = layers::Opened::new(root);
    opened.parents(relative)?;
    let destination = layers::safe_parent(root, relative, true)?;
    match fs::symlink_metadata(&destination) {
        Ok(metadata) => ensure!(metadata.is_dir(), "WORKDIR is not a directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir(destination)?,
        Err(error) => return Err(error.into()),
    }
    opened.close()
}

/// Runs an instruction that changes only the image's settings.
fn step(image: &mut Value, shell: &mut Vec<String>, instruction: &str, args: &str) -> Result<()> {
    match instruction {
        "ENV" => add_env(&mut image["config"], args)?,
        "STOPSIGNAL" => {
            crate::image::config::normalize_signal(args)?;
            image["config"]["StopSignal"] = json!(args);
        }
        "HEALTHCHECK" => {
            image["config"]["Healthcheck"] = crate::image::config::healthcheck(args, shell)?
        }
        "CMD" => image["config"]["Cmd"] = json!(command(args, shell)?),
        "ENTRYPOINT" => image["config"]["Entrypoint"] = json!(command(args, shell)?),
        "SHELL" => *shell = serde_json::from_str(args)?,
        "MAINTAINER" => image["author"] = json!(args),
        "USER" => image["config"]["User"] = json!(args),
        "EXPOSE" => crate::image::config::expose(&mut image["config"], args)?,
        "VOLUME" => crate::image::config::add_volumes(&mut image["config"], args)?,
        "LABEL" => {
            for label in shell_words::split(args)? {
                let (name, value) = label.split_once('=').context("LABEL requires KEY=VALUE")?;
                image["config"]["Labels"][name] = json!(value);
            }
        }
        _ => bail!("unsupported Dockerfile instruction {instruction}"),
    }
    Ok(())
}

/// The instruction in an `ONBUILD`, and its arguments.
fn trigger(text: &str) -> Result<(String, &str)> {
    let (trigger, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let trigger = trigger.to_ascii_uppercase();
    match trigger.as_str() {
        "ONBUILD" => bail!("Chaining ONBUILD via `ONBUILD ONBUILD` isn't allowed"),
        "FROM" | "MAINTAINER" => bail!("{trigger} isn't allowed as an ONBUILD trigger"),
        _ => {}
    }
    let rest = rest.trim();
    ensure!(!rest.is_empty(), "{trigger} requires at least one argument");
    Ok((trigger, rest))
}

/// Builds an image and returns its first name, or its ID when untagged.
pub fn build(store: &Store, options: &Build) -> Result<String> {
    name(options, build_id(store, options)?)
}

/// The first name of the image that a build made, or its ID when untagged.
pub fn name(options: &Build, id: String) -> Result<String> {
    options.tag.first().map_or(Ok(id), |tag| parse_tag(tag))
}

/// Builds an image, with messages on stderr, and returns its ID.
pub fn build_id(store: &Store, options: &Build) -> Result<String> {
    let mut step = String::new();
    build_with(store, options, &mut |line| {
        if options.quiet {
        } else if line == USING_CACHE {
            // Without the step's own output, say why there is none.
            eprintln!("Using cache: {step}");
        } else if line.starts_with("[Warning]") {
            eprintln!("{line}");
        } else {
            step = line.to_owned();
        }
    })
}

/// Builds an image, tags it with every `tag`, and returns its ID. `step`
/// gets Docker's `Step N/M : INSTRUCTION args` line before each instruction
/// runs, ` ---> Using cache` after it when it needn't run, and warnings.
pub fn build_with(
    store: &Store,
    options: &Build,
    step_line: &mut dyn FnMut(&str),
) -> Result<String> {
    let images = Images {
        store,
        pull: options.pull,
        quiet: options.quiet,
        pulled: RefCell::default(),
    };
    match attempt(&images, options, !options.no_cache, step_line) {
        Err(error) if !options.no_cache && error.is::<CacheDamaged>() => {
            step_line(&format!("[Warning] Building without the cache: {error:#}"));
            attempt(&images, options, false, step_line)
        }
        result => result,
    }
}

fn attempt(
    images: &Images,
    options: &Build,
    lookup: bool,
    step_line: &mut dyn FnMut(&str),
) -> Result<String> {
    let store = images.store;
    let settings = options.step_settings()?;
    let cache = LayerCache::open(&store.root, lookup)?;
    let tags = options
        .tag
        .iter()
        .map(|tag| {
            let tag = parse_tag(tag)?;
            ensure!(!tag.contains('@'), "build tag cannot be a digest");
            Ok(tag)
        })
        .collect::<Result<Vec<_>>>()?;
    let context = options
        .context
        .canonicalize()
        .context("resolve build context")?;
    ensure!(context.is_dir(), "build context must be a directory");
    ensure!(
        !store.root.starts_with(&context),
        "move BOCKER_HOME outside the build context"
    );
    let file = options
        .file
        .clone()
        .unwrap_or_else(|| context.join("Dockerfile"));
    let (source, filter) = match &options.dockerfile {
        Some(source) => (source.clone(), context::filter(&context, None)?),
        None => (
            fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?,
            context::filter(&context, Some(&file))?,
        ),
    };
    ensure!(!source.trim().is_empty(), "the Dockerfile cannot be empty");
    // A context from stdin or the Engine API is in a folder of the store, which
    // means nothing to the user.
    let file = match file.strip_prefix(&context) {
        Ok(name) if options.dockerfile.is_some() || context.starts_with(&store.root) => {
            name.to_owned()
        }
        _ => file,
    };
    let build_args = parse_build_args(&options.build_args)?;
    let mut secrets = run::parse_secrets(&options.secrets)?;
    secrets.extend(options.secret_values.clone());
    let ssh = run::parse_ssh(&options.ssh)?;
    // Arguments declared before the first FROM, for FROM lines and for
    // stages that declare them again.
    let mut globals: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    let mut current: Option<Stage> = None;
    let mut previous = Stages::default();
    let mut alias = None;
    let parser::Dockerfile {
        escape,
        instructions: mut parsed,
    } = parser::parse(&source)?;
    let place = |parsed: &Instruction| {
        let Instruction { line, name, .. } = parsed;
        format!("{}:{line}: {name}", file.display())
    };
    let stages = plan::stages(&parsed, escape, &build_args, &place)?;
    // The name of each stage, to tell a stage that comes later from an image.
    let names: Vec<String> = stages
        .iter()
        .map(|stage| stage.name.clone().unwrap_or_default())
        .collect();
    let target = match options.target.as_deref().filter(|t| !t.is_empty()) {
        Some(target) => plan::named(&stages, target)
            .with_context(|| format!("failed to reach build target {target} in Dockerfile"))?,
        None => stages
            .len()
            .checked_sub(1)
            .context("Dockerfile has no FROM instruction")?,
    };
    for (number, stage) in stages.iter().enumerate() {
        plan::check(stage, &stages[..number], &parsed, &place)?;
    }
    let needed = plan::needed(&stages, target, &|stage, base| {
        let triggers = || {
            images.ensure(base)?;
            let index = store.index()?;
            Ok::<_, anyhow::Error>(index.resolve(base)?.config["config"]["OnBuild"].clone())
        };
        triggers().with_context(|| place(&parsed[stage.range.start]))
    })?;
    for (number, stage) in stages.iter().enumerate().rev() {
        if needed.contains(&number) {
            continue;
        }
        for skipped in parsed.drain(stage.range.clone()) {
            if skipped.name == "ARG" {
                let declared = declared_args(&skipped.args).unwrap_or_default();
                consumed.extend(declared.into_iter().map(|(name, _)| name));
            }
        }
    }
    let mut needed = needed.into_iter();
    let total = parsed.len();
    // Instructions to run, with their step number; ONBUILD triggers from a
    // base are queued ahead of the rest without a number of their own.
    let mut queue: std::collections::VecDeque<_> = parsed
        .into_iter()
        .enumerate()
        .map(|(position, parsed)| (Some(position + 1), escape, parsed))
        .collect();
    while let Some((position, escape, parsed)) = queue.pop_front() {
        if let Some(position) = position {
            step_line(&format!("Step {position}/{total} : {}", parsed.summary()));
        }
        let line = parsed.line;
        let instruction = parsed.name.clone();
        let args = match instruction.as_str() {
            "COPY" | "ADD" => parsed.without_heredocs(),
            _ => parsed.args.clone(),
        };
        if instruction == "MAINTAINER" {
            step_line(
                "[Warning] MAINTAINER is deprecated. \
                 Use LABEL org.opencontainers.image.authors=NAME instead.",
            );
        }
        let execute = || -> Result<Vec<String>> {
            // The options of `COPY` and `ADD` are shell words, also before a
            // JSON array.
            let flags = match instruction.as_str() {
                "COPY" | "ADD" => copy::flags_end(&args),
                _ => 0,
            };
            let (flags, args) = args.split_at(flags);
            let args = args.trim_start().to_owned();
            let flags = match current.as_ref() {
                Some(stage) if !flags.is_empty() => {
                    let lookup = |name: &str| stage.variable(name, &build_args);
                    expand_args(flags, &lookup, Words::Shell, escape)? + " "
                }
                _ => String::new(),
            };
            let args = match substitution(&instruction, &args) {
                Some(words) if instruction == "FROM" || current.is_none() => {
                    let lookup = |name: &str| globals.get(name).cloned().flatten();
                    expand_args(&args, &lookup, words, escape)?
                }
                Some(words) => {
                    let stage = current
                        .as_ref()
                        .context("Dockerfile must start with FROM")?;
                    let lookup = |name: &str| stage.variable(name, &build_args);
                    expand_args(&args, &lookup, words, escape)?
                }
                None => args,
            };
            let args = flags + &args;
            if instruction == "ARG" {
                for (name, default) in declared_args(&args)? {
                    consumed.insert(name.clone());
                    let given = build_args.get(&name).cloned();
                    match current.as_mut() {
                        None => {
                            globals.insert(name, given.or(default));
                        }
                        Some(stage) => {
                            let value = given
                                .or(default)
                                .or_else(|| globals.get(&name).cloned().flatten());
                            match value {
                                Some(value) => stage.args.insert(name, value),
                                None => stage.args.remove(&name),
                            };
                        }
                    }
                }
                if let Some(stage) = current.as_mut() {
                    stage.history.push(json!({
                        "created": timestamp(),
                        "created_by": format!("ARG {args}"),
                    }));
                }
                return Ok(Vec::new());
            }
            if instruction == "FROM" {
                if let Some(stage) = current.take() {
                    previous.built.push(Some((alias.take(), stage)));
                }
                let number = needed.next().context("FROM without a stage")?;
                previous.built.resize_with(number, || None);
                let base;
                (base, alias) = plan::from_words(&args)?;
                let mut next = stage(images, &base, &previous)?;
                // Run the base's triggers now; they do not pass on further.
                let triggers = match next.config["config"]
                    .as_object_mut()
                    .and_then(|config| config.remove("OnBuild"))
                {
                    Some(Value::Array(triggers)) => triggers
                        .into_iter()
                        .filter_map(|trigger| trigger.as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                };
                current = Some(next);
                return Ok(triggers);
            } else if instruction == "ONBUILD" {
                let stage = current
                    .as_mut()
                    .context("Dockerfile must start with FROM")?;
                let args = parsed.text();
                let (trigger, rest) = trigger(&args)?;
                let config = &mut stage.config["config"];
                if !config["OnBuild"].is_array() {
                    config["OnBuild"] = json!([]);
                }
                config["OnBuild"]
                    .as_array_mut()
                    .expect("OnBuild is an array")
                    .push(json!(format!("{trigger} {rest}")));
                stage.history.push(json!({
                    "created": timestamp(),
                    "created_by": format!("ONBUILD {args}"),
                }));
            } else {
                let stage = current
                    .as_mut()
                    .context("Dockerfile must start with FROM")?;
                if instruction == "COPY" || instruction == "ADD" {
                    if let Some(from) = copy::from(&instruction, &args)? {
                        previous.open(images, &from, &names[previous.built.len()..])?;
                    }
                    let lookup = |name: &str| stage.variable(name, &build_args);
                    let inline = parsed
                        .heredocs
                        .iter()
                        .map(|heredoc| {
                            let Heredoc { name, expand, .. } = heredoc;
                            let mut content = heredoc.content();
                            if *expand {
                                content = substitution::expand(&content, &lookup, Words::Heredoc)?;
                            }
                            Ok((name.clone(), content))
                        })
                        .collect::<Result<_>>()?;
                    let copy = Copy::new(
                        &instruction,
                        &args,
                        &Reads {
                            context: &context,
                            ignore: &filter,
                            stages: &previous,
                            agent: ssh.get("default").map(PathBuf::as_path),
                        },
                        inline,
                        stage.directory.path(),
                    )?;
                    for warning in copy.warnings(&args) {
                        step_line(&warning);
                    }
                    let inputs = copy.inputs(stage.cwd()).ok().flatten();
                    let description = format!("{instruction} {args}");
                    stage.cached_step(&cache, inputs, &description, step_line, |stage| {
                        copy.run(stage)
                    })?;
                } else if instruction == "RUN" {
                    let run_env = stage.run_env(&build_args);
                    let inputs = run::Inputs {
                        images,
                        context: &context,
                        ignore: &filter,
                        previous: &previous,
                        settings: &settings,
                        secrets: &secrets,
                        ssh: &ssh,
                    };
                    let read = run::cache_inputs(stage, &parsed, &inputs).ok().flatten();
                    let description = format!("RUN {args}");
                    stage.cached_step(&cache, read, &description, step_line, |stage| {
                        run::run(stage, &parsed, &inputs, &run_env)
                    })?;
                } else if instruction == "WORKDIR" {
                    let directory = Path::new("/").join(container_path(stage.cwd(), &args)?);
                    let inputs = json!(["WORKDIR", directory, &stage.config["config"]["User"]]);
                    let description = format!("WORKDIR {args}");
                    stage.cached_step(&cache, Some(inputs), &description, step_line, |stage| {
                        make_directory(stage, &directory)
                    })?;
                    stage.config["config"]["WorkingDir"] = json!(directory);
                } else {
                    step(&mut stage.config, &mut stage.shell, &instruction, &args)?;
                }
                let args = match instruction.as_str() {
                    "RUN" => parsed.text(),
                    _ if !parsed.heredocs.is_empty() => parsed.args.clone(),
                    _ => args,
                };
                stage.history.push(json!({
                    "created": timestamp(),
                    "created_by": format!("{instruction} {args}"),
                }));
            }
            Ok(Vec::new())
        };
        let mut execute = execute;
        let triggers =
            execute().with_context(|| format!("{}:{line}: {instruction}", file.display()))?;
        if !triggers.is_empty() {
            step_line(&format!(
                "# Executing {} build trigger{}",
                triggers.len(),
                if triggers.len() == 1 { "" } else { "s" }
            ));
            for trigger in triggers.into_iter().rev() {
                let parser::Dockerfile {
                    escape,
                    instructions,
                } = parser::parse(&trigger)
                    .with_context(|| format!("invalid ONBUILD trigger {trigger:?}"))?;
                let [mut trigger] = <[Instruction; 1]>::try_from(instructions)
                    .map_err(|_| anyhow::anyhow!("ONBUILD trigger must be one instruction"))?;
                let name = &trigger.name;
                ensure!(
                    !["FROM", "ONBUILD", "MAINTAINER"].contains(&name.as_str()),
                    "{}:{line}: {name} isn't allowed as an ONBUILD trigger",
                    file.display()
                );
                trigger.line = line;
                queue.push_front((None, escape, trigger));
            }
        }
    }
    let unused: Vec<&str> = build_args
        .keys()
        .filter(|name| !consumed.contains(*name) && !PROXY_ARGS.contains(&name.as_str()))
        .map(String::as_str)
        .collect();
    if !unused.is_empty() {
        step_line(&format!(
            "[Warning] One or more build-args [{}] were not consumed",
            unused.join(" ")
        ));
    }
    let mut final_stage = current.context("Dockerfile has no FROM instruction")?;
    for label in &options.labels {
        let (name, value) = label.split_once('=').unwrap_or((label, ""));
        ensure!(!name.is_empty(), "invalid label {label:?}");
        final_stage.config["config"]["Labels"][name] = json!(value);
    }
    // The same files, settings and history make the same image.
    let image_key = final_stage.state.as_ref().map(|state| {
        let mut config = final_stage.config.clone();
        for changing in ["created", "rootfs", "history"] {
            config[changing] = Value::Null;
        }
        let steps: Vec<_> = final_stage
            .history
            .iter()
            .map(|entry| &entry["created_by"])
            .collect();
        key(&json!(["image", state, config, steps]))
    });
    if let Some(id) = image_key.as_ref().and_then(|key| cache.image(key))
        && store.index()?.images.contains_key(&id)
    {
        for tag in &tags {
            store.tag_image(&id, tag)?;
        }
        return Ok(id);
    }
    let layer = snapshot(
        &final_stage.root()?,
        final_stage.directory.path(),
        &final_stage.files.borrow().owners,
    )?;
    final_stage.config["rootfs"] =
        json!({"type":"layers","diff_ids":[format!("sha256:{}", digest(layer.reopen()?)?)]});
    // The builder publishes one flattened layer. Keep the step and base
    // history, but tie bytes only to the actual snapshot that is stored.
    final_stage.history.retain(Value::is_object);
    for entry in &mut final_stage.history {
        entry["empty_layer"] = json!(true);
    }
    let created = timestamp();
    final_stage.history.push(json!({
        "created": created,
        "created_by": "Bocker filesystem snapshot",
    }));
    final_stage.config["created"] = json!(created);
    final_stage.config["history"] = json!(final_stage.history);
    let config = serde_json::to_vec(&final_stage.config)?;
    let id = store.install_image(
        tags.first().map(String::as_str),
        &config,
        &[layer.path().to_owned()],
    )?;
    for extra in tags.iter().skip(1) {
        store.tag_image(&tags[0], extra)?;
    }
    if let Some(key) = image_key {
        let index = store.index()?;
        let images = index.images.keys().map(String::as_str).collect();
        // The image is built, whatever becomes of the cache.
        if let Err(error) = cache
            .save_image(&key, &id)
            .and_then(|()| cache.trim(&images))
        {
            step_line(&format!("[Warning] build cache: {error:#}"));
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All names of a file have one owner on disk. `RUN ln` adds a name
    /// that has none recorded, which must not give the file to root.
    #[test]
    fn hard_links_share_their_owner_in_a_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("b"), "x").unwrap();
        for link in ["a", "c"] {
            fs::hard_link(root.join("b"), root.join(link)).unwrap();
        }
        fs::write(root.join("other"), "x").unwrap();
        let owners = Owners::from([("b".into(), (7, 8))]);
        let layer = snapshot(&root, temp.path(), &owners).unwrap();
        let mut read = Owners::new();
        layer_owners(layer.path(), &mut read, &Ids::only_root()).unwrap();
        let expected = ["a", "b", "c"].map(|name| (name.into(), (7, 8)));
        assert_eq!(read, Owners::from(expected));
    }
    /// A `RUN` step can leave a file with holes, such as `lastlog`.
    #[test]
    fn a_snapshot_holds_files_with_holes_in_full() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let file = File::create(root.join("lastlog")).unwrap();
        file.set_len(1 << 20).unwrap();
        fs::write(root.join("next"), "x").unwrap();
        let layer = snapshot(&root, temp.path(), &Owners::new()).unwrap();
        let mut archive = tar::Archive::new(File::open(layer.path()).unwrap());
        let files: Vec<_> = archive
            .entries()
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| !entry.header().entry_type().is_dir())
            .map(|entry| (entry.header().entry_type(), entry.size()))
            .collect();
        let regular = tar::EntryType::Regular;
        assert_eq!(files, [(regular, 1 << 20), (regular, 1)]);
    }
}

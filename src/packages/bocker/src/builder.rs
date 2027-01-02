use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::Write,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{Value, json};

use crate::{
    builder::{
        layer_cache::{LayerCache, Manifest, State, hash_tree, key},
        parser::{Heredoc, Instruction},
        substitution::{Words, expand_args},
    },
    containers::platform,
    image::config::{add_env, command, timestamp},
    image::layers,
    image::{reference::parse_tag, size_text},
    registry::{self, PullPolicy},
    store::{Store, digest},
};

pub(crate) mod cache;
mod layer_cache;
pub(crate) mod parser;
pub(crate) mod substitution;

mod run;

/// The size of a `COPY` or `ADD` from the build context that gets a warning.
const LARGE_COPY: u64 = 1_000_000_000;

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
    #[arg(short, long)]
    pub file: Option<PathBuf>,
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
    /// Give `RUN --mount=type=ssh` an SSH agent: default (SSH_AUTH_SOCK) or
    /// ID=SOCKET
    #[arg(long, value_name = "default|ID=SOCKET")]
    pub ssh: Vec<String>,
    /// Run every step again instead of using the results of earlier builds
    #[arg(long)]
    pub no_cache: bool,
    pub context: PathBuf,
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
    /// Owners (uid, gid) of the files not owned by root, by path relative
    /// to the root filesystem. Files on disk all belong to the user running
    /// the build, so the snapshot takes owners from here.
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

/// Records the owners a layer gives its files, after its whiteouts.
fn layer_owners(layer: &Path, owners: &mut Owners) -> Result<()> {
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
        if owner == (0, 0) {
            owners.remove(&path);
        } else {
            owners.insert(path, owner);
        }
    }
    Ok(())
}

/// `--chown` as numeric IDs, resolved against the stage's own passwd and
/// group files. Without a group, the group ID is the user ID, as in Docker.
fn chown_ids(root: &Path, spec: &str) -> Result<(u64, u64)> {
    let user = crate::containers::users::resolve(root, spec, &[])?;
    let gid = if spec.contains(':') {
        user.gid
    } else {
        user.uid
    };
    Ok((user.uid.into(), gid.into()))
}

/// Options before the sources of `COPY` and `ADD`.
#[derive(Default)]
struct CopyOptions {
    from: Option<String>,
    chown: Option<String>,
    chmod: Option<u32>,
}

/// Splits `--flag[=value]` words off the front of `COPY`/`ADD` arguments.
fn copy_options<'a>(name: &str, mut args: &'a str) -> Result<(CopyOptions, &'a str)> {
    let mut options = CopyOptions::default();
    while args.starts_with("--") {
        let (flag, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let (key, value) = flag
            .split_once('=')
            .map_or((flag, None), |(key, value)| (key, Some(value)));
        match (key, value) {
            ("--from", Some(stage)) if name == "COPY" => options.from = Some(stage.to_owned()),
            ("--chown", Some(owner)) if !owner.is_empty() => options.chown = Some(owner.to_owned()),
            ("--chmod", Some(mode)) => {
                options.chmod = Some(
                    u32::from_str_radix(mode, 8)
                        .ok()
                        .filter(|mode| *mode <= 0o7777)
                        .with_context(|| format!("invalid --chmod value {mode:?}: use octal"))?,
                )
            }
            // Bocker publishes one flattened layer, so --link changes nothing.
            ("--link", None | Some("true" | "false")) => {}
            _ => bail!("unsupported {name} option {flag}"),
        }
        args = rest.trim_start();
    }
    Ok((options, args))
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

/// How an instruction's arguments are read after substitution, or `None`
/// when Docker doesn't substitute in it.
fn substitution(instruction: &str, args: &str) -> Option<Words> {
    match instruction {
        "ENV" | "LABEL" | "ARG" => Some(Words::Shell),
        "COPY" | "ADD" | "VOLUME" if args.starts_with('[') => Some(Words::Json),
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
        while let Some(layer) = files.layers.get(files.applied) {
            files.manifest = None;
            if layer.cached {
                layers::apply(&layer.path, &root)
                    .and_then(|()| layer_owners(&layer.path, &mut files.owners))
                    .context(CacheDamaged)?;
            } else {
                layers::apply(&layer.path, &root)?;
                layer_owners(&layer.path, &mut files.owners)?;
            }
            files.applied += 1;
        }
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
            None => layer_cache::manifest(&root),
        };
        if let Ok(before) = &before {
            layer_cache::settle(before);
        }
        run(self)?;
        let files = self.files.get_mut();
        let saved = before.and_then(|before| {
            let after = layer_cache::manifest(&root)?;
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
            files.manifest = Some(after);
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

fn stage(store: &Store, base: &str, previous: &BTreeMap<String, Stage>) -> Result<Stage> {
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
    if let Some(base) = previous.get(base) {
        if base.state.is_some() {
            for layer in &base.files.borrow().layers {
                add(&layer.path, layer.cached)?;
            }
        } else {
            let tar = snapshot(&base.root()?, directory.path(), &Owners::new())?;
            layers::apply(tar.path(), &root)?;
            files.owners = base.files.borrow().owners.clone();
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
        registry::ensure_image(store, base, PullPolicy::Missing, false, None, false)?;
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
    let mut archive = tar::Builder::new(tempfile::NamedTempFile::new_in(temp)?);
    archive.follow_symlinks(false);
    archive.sparse(false); // `rewrite` and Docker need regular files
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
    // Every file on disk belongs to the user running the build: give each
    // entry its recorded owner, or root.
    rewrite(raw.path(), temp, |path, header| {
        let (uid, gid) = owners.get(&layer_path(path)).copied().unwrap_or((0, 0));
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

fn context_filter(context: &Path) -> Result<Gitignore> {
    let mut filters = GitignoreBuilder::new(context);
    let ignore = context.join(".dockerignore");
    if ignore.is_file()
        && let Some(error) = filters.add(ignore)
    {
        return Err(error.into());
    }
    Ok(filters.build()?)
}

/// The entries of a directory of the build context that `ignore` keeps, with
/// their paths in the context.
fn context_entries(
    directory: &Path,
    relative: &Path,
    ignore: &Gitignore,
) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut kept = Vec::new();
    for entry in directory.read_dir()? {
        let entry = entry?;
        let child = relative.join(entry.file_name());
        if !ignore
            .matched_path_or_any_parents(&child, entry.file_type()?.is_dir())
            .is_ignore()
        {
            kept.push((entry.path(), child));
        }
    }
    Ok(kept)
}

/// The size of what `COPY` reads from `source`. A file with holes, such as a
/// disk image, counts in full, because the build reads and stores it so.
fn context_size(source: &Path, relative: &Path, ignore: &Gitignore) -> Result<u64> {
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_dir() {
        return Ok(if metadata.is_file() {
            metadata.len()
        } else {
            0
        });
    }
    let mut size = 0u64;
    for (path, child) in context_entries(source, relative, ignore)? {
        size = size.saturating_add(context_size(&path, &child, ignore)?);
    }
    Ok(size)
}

fn append_tree(
    archive: &mut tar::Builder<&File>,
    source: &Path,
    target: &Path,
    relative: &Path,
    ignore: Option<&Gitignore>,
    links: &mut Links,
) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        if !target.as_os_str().is_empty() {
            archive.append_dir(target, source)?;
        }
        let mut entries = source.read_dir()?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let child = relative.join(entry.file_name());
            if ignore.is_some_and(|rules| {
                rules
                    .matched_path_or_any_parents(
                        &child,
                        entry.file_type().is_ok_and(|kind| kind.is_dir()),
                    )
                    .is_ignore()
            }) {
                continue;
            }
            append_tree(
                archive,
                &entry.path(),
                &target.join(entry.file_name()),
                &child,
                ignore,
                links,
            )?;
        }
    } else {
        ensure!(
            metadata.is_file() || metadata.is_symlink(),
            "unsupported COPY source {}",
            source.display()
        );
        ensure!(!target.as_os_str().is_empty(), "cannot copy a file over /");
        append_file(archive, source, &metadata, target, links)?;
    }
    Ok(())
}

/// Whether `path` is a tar archive, compressed or not, which `ADD` unpacks.
fn is_archive(path: &Path) -> Result<bool> {
    let input = layers::decoded(File::open(path)?)?;
    let mut archive = tar::Archive::new(input);
    Ok(matches!(archive.entries()?.next(), Some(Ok(_))))
}

/// Adds the entries of the archive at `source` under `destination`.
fn unpack_into(archive: &mut tar::Builder<&File>, source: &Path, destination: &Path) -> Result<()> {
    let mut input = tar::Archive::new(layers::decoded(File::open(source)?)?);
    for entry in input.entries()? {
        let mut entry = entry?;
        let path = layers::safe_relative(&entry.path()?)?;
        if path.as_os_str().is_empty() {
            continue;
        }
        let target = destination.join(&path);
        let mut header = entry.header().clone();
        match header.entry_type() {
            tar::EntryType::Symlink => {
                let link = entry.link_name()?.context("symlink without a target")?;
                archive.append_link(&mut header, &target, link)?;
            }
            tar::EntryType::Link => {
                let link = entry.link_name()?.context("hard link without a target")?;
                let link = destination.join(layers::safe_relative(&link)?);
                archive.append_link(&mut header, &target, link)?;
            }
            _ => archive.append_data(&mut header, &target, &mut entry)?,
        }
    }
    Ok(())
}

/// A file `ADD` downloaded, dated by `Last-Modified`, as Docker does.
struct Download {
    file: tempfile::NamedTempFile,
    modified: u64,
}

fn is_url(source: &str) -> bool {
    source.starts_with("http://") || source.starts_with("https://")
}

fn download(url: &str, temp: &Path) -> Result<Download> {
    let parsed = url::Url::parse(url).with_context(|| format!("invalid ADD URL {url}"))?;
    let response = crate::image::http_get(&parsed).with_context(|| format!("download {url}"))?;
    let modified = response
        .headers()
        .get("last-modified")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
        .map_or(0, |time| time.timestamp().max(0) as u64);
    let mut file = tempfile::NamedTempFile::new_in(temp)?;
    std::io::copy(&mut response.into_body().into_reader(), &mut file)?;
    Ok(Download { file, modified })
}

/// Adds the file downloaded from `url`, mode 0600. Remote archives are not
/// unpacked.
fn add_url(
    archive: &mut tar::Builder<&File>,
    url: &str,
    download: &Download,
    destination: &Path,
    directory: bool,
) -> Result<()> {
    let target = if directory {
        let parsed = url::Url::parse(url)?;
        let name = parsed
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .with_context(|| format!("cannot determine a file name from {url}"))?;
        destination.join(layers::safe_relative(Path::new(name))?)
    } else {
        destination.to_owned()
    };
    let mut header = tar::Header::new_gnu();
    header.set_size(download.file.as_file().metadata()?.len());
    header.set_mode(0o600);
    header.set_mtime(download.modified);
    header.set_entry_type(tar::EntryType::Regular);
    archive.append_data(&mut header, &target, File::open(download.file.path())?)?;
    Ok(())
}

/// A `COPY` or `ADD` instruction, with what it reads.
struct Copy<'a> {
    name: &'a str,
    options: CopyOptions,
    sources: Vec<String>,
    destination: String,
    context: &'a Path,
    ignore: &'a Gitignore,
    previous: &'a BTreeMap<String, Stage>,
    downloads: BTreeMap<String, Download>,
    /// Files from heredocs, with their names.
    inline: Vec<(String, String)>,
}

impl<'a> Copy<'a> {
    /// Reads the instruction, and downloads what `ADD` takes from URLs: the
    /// cache can't tell otherwise whether it changed.
    fn new(
        name: &'a str,
        args: &str,
        context: &'a Path,
        ignore: &'a Gitignore,
        previous: &'a BTreeMap<String, Stage>,
        inline: Vec<(String, String)>,
        temp: &Path,
    ) -> Result<Self> {
        let (options, args) = copy_options(name, args)?;
        let mut sources: Vec<String> = if args.starts_with('[') {
            serde_json::from_str(args)?
        } else {
            shell_words::split(args)?
        };
        ensure!(
            sources.len() + inline.len() >= 2 && !sources.is_empty(),
            "{name} needs a source and destination"
        );
        let destination = sources.pop().unwrap();
        let mut downloads = BTreeMap::new();
        if name == "ADD" {
            for url in sources.iter().filter(|source| is_url(source)) {
                downloads.insert(url.clone(), download(url, temp)?);
            }
        }
        Ok(Self {
            name,
            options,
            sources,
            destination,
            context,
            ignore,
            previous,
            downloads,
            inline,
        })
    }

    /// The stage of `--from`.
    fn stage(&self) -> Result<Option<&Stage>> {
        self.options
            .from
            .as_ref()
            .map(|from| {
                self.previous
                    .get(from)
                    .with_context(|| format!("unknown build stage {from}"))
            })
            .transpose()
    }

    /// A source's path in `base` and on disk, and its metadata.
    fn source(&self, base: &Path, entry: &str) -> Result<(PathBuf, PathBuf, fs::Metadata)> {
        let name = self.name;
        let relative = layers::safe_relative(Path::new(entry.trim_start_matches('/')))?;
        let source = layers::safe_parent(base, &relative, false)?;
        let metadata =
            fs::symlink_metadata(&source).with_context(|| format!("{name} source {entry}"))?;
        if self.options.from.is_none() {
            ensure!(
                !self
                    .ignore
                    .matched_path_or_any_parents(&relative, metadata.is_dir())
                    .is_ignore(),
                "{name} source {entry} is excluded by .dockerignore"
            );
        }
        Ok((relative, source, metadata))
    }

    /// A warning if the instruction reads very much from the build context,
    /// which is often there by accident. It only looks at sizes, so it can
    /// come before the build reads the files.
    fn size_warning(&self, args: &str) -> Result<Option<String>> {
        if self.options.from.is_some() {
            return Ok(None);
        }
        let mut total = 0u64;
        let mut largest = (0, PathBuf::new());
        for entry in &self.sources {
            if self.downloads.contains_key(entry) {
                continue;
            }
            let (relative, source, metadata) = self.source(self.context, entry)?;
            let parts = if metadata.is_dir() {
                context_entries(&source, &relative, self.ignore)?
            } else {
                vec![(source, relative)]
            };
            for (path, relative) in parts {
                let size = context_size(&path, &relative, self.ignore)?;
                total = total.saturating_add(size);
                if size > largest.0 {
                    largest = (size, relative);
                }
            }
        }
        let (size, path) = largest;
        Ok((total >= LARGE_COPY).then(|| {
            format!(
                "[Warning] {} {args} reads {} from the build context, {} {} ({}). \
                 To leave out files that the image doesn't need, list them in .dockerignore.",
                self.name,
                size_text(total, true),
                if size > total / 2 {
                    "most of it in"
                } else {
                    "and the largest part is"
                },
                path.display(),
                size_text(size, true),
            )
        }))
    }

    /// What the instruction reads, for the layer cache. `None` for a stage
    /// that isn't cached.
    fn inputs(&self, cwd: &str) -> Result<Option<Value>> {
        let mut read = Vec::new();
        if let Some(stage) = self.stage()? {
            let Some(state) = &stage.state else {
                return Ok(None);
            };
            read.push(state.clone());
        } else {
            for entry in &self.sources {
                read.push(match self.downloads.get(entry) {
                    Some(download) => digest(File::open(download.file.path())?)?,
                    None => {
                        let (relative, source, _) = self.source(self.context, entry)?;
                        hash_tree(&source, &relative, Some(self.ignore))?
                    }
                });
            }
        }
        Ok(Some(json!([
            self.name,
            self.options.from.is_some(),
            self.options.chown,
            self.options.chmod,
            self.sources,
            self.destination,
            cwd,
            read,
            self.inline,
        ])))
    }

    fn run(&self, stage: &mut Stage) -> Result<()> {
        let name = self.name;
        let add = name == "ADD";
        let from = self.stage()?;
        let base = match from {
            Some(from) => from.root()?,
            None => self.context.to_owned(),
        };
        let root = stage.root()?;
        let owner = match &self.options.chown {
            Some(spec) => chown_ids(&root, spec)?,
            None => (0, 0),
        };
        let items = &self.sources;
        let dest = &self.destination;
        let relative = container_path(stage.cwd(), dest)?;
        let directory = dest.ends_with('/')
            || dest == "."
            || fs::symlink_metadata(layers::safe_parent(&root, &relative, false)?)
                .is_ok_and(|entry| entry.is_dir());
        ensure!(
            items.len() + self.inline.len() == 1 || directory,
            "{name} with multiple sources requires a directory destination"
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let file = tempfile::NamedTempFile::new_in(stage.directory.path())?;
        {
            let mut archive = tar::Builder::new(file.as_file());
            archive.follow_symlinks(false);
            archive.sparse(false); // as in `snapshot`
            for entry in items {
                if let Some(download) = self.downloads.get(entry) {
                    add_url(&mut archive, entry, download, &relative, directory)?;
                    continue;
                }
                let (rel, source, meta) = self.source(&base, entry)?;
                if add && meta.is_file() && is_archive(&source)? {
                    unpack_into(&mut archive, &source, &relative)?;
                    continue;
                }
                let target = if directory && !meta.is_dir() {
                    relative.join(rel.file_name().context("invalid source name")?)
                } else {
                    relative.clone()
                };
                append_tree(
                    &mut archive,
                    &source,
                    &target,
                    &rel,
                    from.is_none().then_some(self.ignore),
                    // Per source: the next one may replace files of this one.
                    &mut Links::new(),
                )?;
            }
            for (file, content) in &self.inline {
                let target = if directory {
                    relative.join(layers::safe_relative(Path::new(file))?)
                } else {
                    relative.clone()
                };
                ensure!(!target.as_os_str().is_empty(), "cannot copy a file over /");
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o644);
                header.set_mtime(now);
                header.set_entry_type(tar::EntryType::Regular);
                archive.append_data(&mut header, &target, content.as_bytes())?;
            }
            archive.finish()?;
        }
        // Apply --chmod, and record the owner of every copied path.
        let mut copied = Vec::new();
        let file = rewrite(file.path(), stage.directory.path(), |path, header| {
            if let Some(mode) = self.options.chmod
                && !header.entry_type().is_symlink()
            {
                header.set_mode(mode);
            }
            copied.push(layer_path(path));
            Ok(())
        })?;
        layers::apply(file.path(), &root)?;
        let owners = &mut stage.files.get_mut().owners;
        for path in copied {
            if owner == (0, 0) {
                owners.remove(&path);
            } else {
                owners.insert(path, owner);
            }
        }
        Ok(())
    }
}

/// Makes `WORKDIR`'s directory, unless the image has it.
fn make_directory(root: &Path, directory: &Path) -> Result<()> {
    let relative = directory.strip_prefix("/")?;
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
fn step(stage: &mut Stage, instruction: &str, args: &str) -> Result<()> {
    match instruction {
        "ENV" => add_env(&mut stage.config["config"], args)?,
        "STOPSIGNAL" => {
            crate::image::config::normalize_signal(args)?;
            stage.config["config"]["StopSignal"] = json!(args);
        }
        "HEALTHCHECK" => {
            stage.config["config"]["Healthcheck"] =
                crate::image::config::healthcheck(args, &stage.shell)?
        }
        "CMD" => stage.config["config"]["Cmd"] = json!(command(args, &stage.shell)?),
        "ENTRYPOINT" => stage.config["config"]["Entrypoint"] = json!(command(args, &stage.shell)?),
        "SHELL" => stage.shell = serde_json::from_str(args)?,
        "MAINTAINER" => stage.config["author"] = json!(args),
        "USER" => stage.config["config"]["User"] = json!(args),
        "EXPOSE" => crate::image::config::expose(&mut stage.config["config"], args)?,
        "VOLUME" => crate::image::config::add_volumes(&mut stage.config["config"], args)?,
        "LABEL" => {
            for label in shell_words::split(args)? {
                let (name, value) = label.split_once('=').context("LABEL requires KEY=VALUE")?;
                stage.config["config"]["Labels"][name] = json!(value);
            }
        }
        _ => bail!("unsupported Dockerfile instruction {instruction}"),
    }
    Ok(())
}

/// Builds an image and returns its first name, or its ID when untagged.
pub fn build(store: &Store, options: &Build) -> Result<String> {
    let mut step = String::new();
    let id = build_with(store, options, &mut |line| {
        if line == USING_CACHE {
            // Without the step's own output, say why there is none.
            eprintln!("Using cache: {step}");
        } else if line.starts_with("[Warning]") {
            eprintln!("{line}");
        } else {
            step = line.to_owned();
        }
    })?;
    match options.tag.first() {
        Some(tag) => parse_tag(tag),
        None => Ok(id),
    }
}

/// Builds an image, tags it with every `tag`, and returns its ID. `step`
/// gets Docker's `Step N/M : INSTRUCTION args` line before each instruction
/// runs, ` ---> Using cache` after it when it needn't run, and warnings.
pub fn build_with(
    store: &Store,
    options: &Build,
    step_line: &mut dyn FnMut(&str),
) -> Result<String> {
    match attempt(store, options, !options.no_cache, step_line) {
        Err(error) if !options.no_cache && error.is::<CacheDamaged>() => {
            step_line(&format!("[Warning] Building without the cache: {error:#}"));
            attempt(store, options, false, step_line)
        }
        result => result,
    }
}

fn attempt(
    store: &Store,
    options: &Build,
    lookup: bool,
    step_line: &mut dyn FnMut(&str),
) -> Result<String> {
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
    let source = fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
    let filter = context_filter(&context)?;
    let build_args = parse_build_args(&options.build_args)?;
    let secrets = run::parse_secrets(&options.secrets)?;
    let ssh = run::parse_ssh(&options.ssh)?;
    // Arguments declared before the first FROM, for FROM lines and for
    // stages that declare them again.
    let mut globals: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    let mut current: Option<Stage> = None;
    let mut previous = BTreeMap::new();
    let mut number = 0;
    let mut alias = None;
    let parser::Dockerfile {
        escape,
        instructions: mut parsed,
    } = parser::parse(&source)?;
    if let Some(target) = options.target.as_deref().filter(|t| !t.is_empty()) {
        // Keep the instructions up to the end of the target stage.
        let mut found = false;
        let mut end = parsed.len();
        for (position, Instruction { name, args, .. }) in parsed.iter().enumerate() {
            if name != "FROM" {
                continue;
            }
            if found {
                end = position;
                break;
            }
            let words: Vec<&str> = args.split_whitespace().collect();
            found = words.len() == 3 && words[2].eq_ignore_ascii_case(target);
        }
        ensure!(found, "failed to reach build target {target} in Dockerfile");
        parsed.truncate(end);
    }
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
                None => args.clone(),
            };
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
                    if let Some(alias) = alias.take() {
                        previous.insert(alias, stage);
                    } else {
                        previous.insert((number - 1).to_string(), stage);
                    }
                }
                let words = args.split_whitespace().collect::<Vec<_>>();
                ensure!(
                    words.len() == 1 || (words.len() == 3 && words[1].eq_ignore_ascii_case("AS")),
                    "expected FROM image [AS stage]"
                );
                alias = words.get(2).map(|name| name.to_string());
                let mut next = stage(store, words[0], &previous)?;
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
                number += 1;
                return Ok(triggers);
            } else if instruction == "ONBUILD" {
                let stage = current
                    .as_mut()
                    .context("Dockerfile must start with FROM")?;
                let args = parsed.text();
                let (trigger, rest) = args
                    .split_once(char::is_whitespace)
                    .unwrap_or((args.as_str(), ""));
                let trigger = trigger.to_ascii_uppercase();
                match trigger.as_str() {
                    "ONBUILD" => bail!("Chaining ONBUILD via `ONBUILD ONBUILD` isn't allowed"),
                    "FROM" | "MAINTAINER" => {
                        bail!("{trigger} isn't allowed as an ONBUILD trigger")
                    }
                    _ => {}
                }
                ensure!(
                    !rest.trim().is_empty(),
                    "{trigger} requires at least one argument"
                );
                let config = &mut stage.config["config"];
                if !config["OnBuild"].is_array() {
                    config["OnBuild"] = json!([]);
                }
                config["OnBuild"]
                    .as_array_mut()
                    .expect("OnBuild is an array")
                    .push(json!(format!("{trigger} {}", rest.trim())));
                stage.history.push(json!({
                    "created": timestamp(),
                    "created_by": format!("ONBUILD {args}"),
                }));
            } else {
                let stage = current
                    .as_mut()
                    .context("Dockerfile must start with FROM")?;
                if instruction == "COPY" || instruction == "ADD" {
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
                        &context,
                        &filter,
                        &previous,
                        inline,
                        stage.directory.path(),
                    )?;
                    // The step itself reports what is wrong with its sources.
                    if let Some(warning) = copy.size_warning(&args).ok().flatten() {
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
                        store,
                        context: &context,
                        previous: &previous,
                        network: &options.network,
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
                    let inputs = json!(["WORKDIR", directory]);
                    let description = format!("WORKDIR {args}");
                    stage.cached_step(&cache, Some(inputs), &description, step_line, |stage| {
                        make_directory(&stage.root()?, &directory)
                    })?;
                    stage.config["config"]["WorkingDir"] = json!(directory);
                } else {
                    step(stage, &instruction, &args)?;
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
        layer_owners(layer.path(), &mut read).unwrap();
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

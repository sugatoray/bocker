use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{Value, json};

use crate::{
    containers::{Create, make_spec, platform},
    image_config::{add_env, command, instructions, timestamp},
    layers,
    reference::parse_tag,
    registry::{self, PullPolicy},
    store::{Store, digest},
    substitution::{Words, expand},
};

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
    pub context: PathBuf,
}

struct Stage {
    directory: tempfile::TempDir,
    config: Value,
    shell: Vec<String>,
    history: Vec<Value>,
    /// The build arguments this stage declared, with their values.
    args: BTreeMap<String, String>,
    /// Owners (uid, gid) of the files not owned by root, by path relative
    /// to the root filesystem. Files on disk all belong to the user running
    /// the build, so the snapshot takes owners from here.
    owners: Owners,
}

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
        let owner = (header.uid()?, header.gid()?);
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

    fn root(&self) -> PathBuf {
        self.directory.path().join("rootfs")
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
    let root = directory.path().join("rootfs");
    fs::create_dir(&root)?;
    if let Some(base) = previous.get(base) {
        let tar = snapshot(&base.root(), directory.path(), &Owners::new())?;
        layers::apply(tar.path(), &root)?;
        return Ok(Stage {
            directory,
            config: base.config.clone(),
            shell: base.shell.clone(),
            history: base.history.clone(),
            args: BTreeMap::new(),
            owners: base.owners.clone(),
        });
    }
    let mut owners = Owners::new();
    let config = if base.eq_ignore_ascii_case("scratch") {
        json!({"os":"linux","architecture":platform(),"config": {}})
    } else {
        registry::ensure_image(store, base, PullPolicy::Missing, false, None)?;
        let _lock = store.lock()?;
        let index = store.index()?;
        let image = index.resolve(base)?;
        for layer in &image.layers {
            layers::apply(&store.layer(layer), &root)?;
            layer_owners(&store.layer(layer), &mut owners)?;
        }
        image.config.clone()
    };
    let history = config["history"].as_array().cloned().unwrap_or_default();
    Ok(Stage {
        directory,
        config,
        shell: vec!["/bin/sh".into(), "-c".into()],
        history,
        args: BTreeMap::new(),
        owners,
    })
}

fn snapshot(root: &Path, temp: &Path, owners: &Owners) -> Result<tempfile::NamedTempFile> {
    let mut archive = tar::Builder::new(tempfile::NamedTempFile::new_in(temp)?);
    archive.follow_symlinks(false);
    archive.append_dir_all(".", root)?;
    let raw = archive.into_inner()?;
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
    if ignore.is_file() {
        if let Some(error) = filters.add(ignore) {
            return Err(error.into());
        }
    }
    Ok(filters.build()?)
}

fn append_tree(
    archive: &mut tar::Builder<&File>,
    source: &Path,
    target: &Path,
    relative: &Path,
    ignore: Option<&Gitignore>,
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
            )?;
        }
    } else {
        ensure!(
            metadata.is_file() || metadata.is_symlink(),
            "unsupported COPY source {}",
            source.display()
        );
        ensure!(!target.as_os_str().is_empty(), "cannot copy a file over /");
        archive.append_path_with_name(source, target)?;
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

/// Downloads `url` as one file, mode 0600, dated by `Last-Modified`, as
/// Docker's `ADD` does. Remote archives are not unpacked.
fn add_url(
    archive: &mut tar::Builder<&File>,
    url: &str,
    destination: &Path,
    directory: bool,
    temp: &Path,
) -> Result<()> {
    let parsed = url::Url::parse(url).with_context(|| format!("invalid ADD URL {url}"))?;
    let target = if directory {
        let name = parsed
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .with_context(|| format!("cannot determine a file name from {url}"))?;
        destination.join(layers::safe_relative(Path::new(name))?)
    } else {
        destination.to_owned()
    };
    let response = crate::image::http_get(&parsed).with_context(|| format!("download {url}"))?;
    let modified = response
        .headers()
        .get("last-modified")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
        .map_or(0, |time| time.timestamp().max(0) as u64);
    let mut file = tempfile::NamedTempFile::new_in(temp)?;
    std::io::copy(&mut response.into_body().into_reader(), &mut file)?;
    let mut header = tar::Header::new_gnu();
    header.set_size(file.as_file().metadata()?.len());
    header.set_mode(0o600);
    header.set_mtime(modified);
    header.set_entry_type(tar::EntryType::Regular);
    archive.append_data(&mut header, &target, File::open(file.path())?)?;
    Ok(())
}

fn copy(
    stage: &mut Stage,
    context: &Path,
    args: &str,
    ignore: &Gitignore,
    previous: &BTreeMap<String, Stage>,
    add: bool,
) -> Result<()> {
    let name = if add { "ADD" } else { "COPY" };
    let (options, args) = copy_options(name, args)?;
    let (base, from_stage) = match &options.from {
        Some(from) => {
            let previous = previous
                .get(from)
                .with_context(|| format!("unknown build stage {from}"))?;
            (previous.root(), true)
        }
        None => (context.to_owned(), false),
    };
    let owner = match &options.chown {
        Some(spec) => chown_ids(&stage.root(), spec)?,
        None => (0, 0),
    };
    let mut items: Vec<String> = if args.starts_with('[') {
        serde_json::from_str(args)?
    } else {
        shell_words::split(args)?
    };
    ensure!(items.len() >= 2, "{name} needs a source and destination");
    let dest = items.pop().unwrap();
    let relative = container_path(stage.cwd(), &dest)?;
    let root = stage.root();
    let directory = dest.ends_with('/')
        || dest == "."
        || fs::symlink_metadata(layers::safe_parent(&root, &relative, false)?)
            .is_ok_and(|entry| entry.is_dir());
    let file = tempfile::NamedTempFile::new_in(stage.directory.path())?;
    {
        let mut archive = tar::Builder::new(file.as_file());
        archive.follow_symlinks(false);
        for entry in &items {
            if add && (entry.starts_with("http://") || entry.starts_with("https://")) {
                ensure!(
                    items.len() == 1 || directory,
                    "ADD with multiple sources requires a directory destination"
                );
                add_url(
                    &mut archive,
                    entry,
                    &relative,
                    directory,
                    stage.directory.path(),
                )?;
                continue;
            }
            let rel = layers::safe_relative(Path::new(entry.trim_start_matches('/')))?;
            let source = layers::safe_parent(&base, &rel, false)?;
            let meta =
                fs::symlink_metadata(&source).with_context(|| format!("{name} source {entry}"))?;
            if !from_stage {
                ensure!(
                    !ignore
                        .matched_path_or_any_parents(&rel, meta.is_dir())
                        .is_ignore(),
                    "{name} source {entry} is excluded by .dockerignore"
                );
            }
            if add && meta.is_file() && is_archive(&source)? {
                unpack_into(&mut archive, &source, &relative)?;
                continue;
            }
            let target = if directory && !meta.is_dir() {
                relative.join(rel.file_name().context("invalid source name")?)
            } else {
                ensure!(
                    items.len() == 1 || directory,
                    "{name} with multiple sources requires a directory destination"
                );
                relative.clone()
            };
            append_tree(
                &mut archive,
                &source,
                &target,
                &rel,
                (!from_stage).then_some(ignore),
            )?;
        }
        archive.finish()?;
    }
    // Apply --chmod, and record the owner of every copied path.
    let mut copied = Vec::new();
    let file = rewrite(file.path(), stage.directory.path(), |path, header| {
        if let Some(mode) = options.chmod
            && !header.entry_type().is_symlink()
        {
            header.set_mode(mode);
        }
        copied.push(layer_path(path));
        Ok(())
    })?;
    layers::apply(file.path(), &root)?;
    for path in copied {
        if owner == (0, 0) {
            stage.owners.remove(&path);
        } else {
            stage.owners.insert(path, owner);
        }
    }
    Ok(())
}

fn step(
    store: &Store,
    stage: &mut Stage,
    instruction: &str,
    args: &str,
    network: &str,
    run_env: &[String],
) -> Result<()> {
    match instruction {
        "RUN" => {
            let options = Create {
                command: command(args, &stage.shell)?,
                entrypoint: Some(String::new()),
                network: network.to_owned(),
                ..Default::default()
            };
            let name = stage
                .directory
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .context("invalid build name")?;
            // Build arguments reach RUN's environment, not the image's.
            let mut config = stage.config.clone();
            let mut env: Vec<Value> = config["config"]["Env"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            env.extend(run_env.iter().map(|entry| json!(entry)));
            config["config"]["Env"] = json!(env);
            let spec = make_spec(&options, &config, name, &stage.root(), None)?;
            serde_json::to_writer(
                File::create(stage.directory.path().join("config.json"))?,
                &spec,
            )?;
            let status = store
                .runtime()?
                .args(["run", "--no-new-keyring", "--bundle"])
                .arg(stage.directory.path())
                .arg(name)
                .status()?;
            ensure!(status.success(), "RUN failed with {status}");
        }
        "WORKDIR" => {
            let relative = container_path(stage.cwd(), args)?;
            let root = stage.root();
            let destination = layers::safe_parent(&root, &relative, true)?;
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => ensure!(metadata.is_dir(), "WORKDIR is not a directory"),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(destination)?
                }
                Err(error) => return Err(error.into()),
            }
            stage.config["config"]["WorkingDir"] = json!(Path::new("/").join(relative));
        }
        "ENV" => add_env(&mut stage.config["config"], args)?,
        "STOPSIGNAL" => {
            crate::image_config::normalize_signal(args)?;
            stage.config["config"]["StopSignal"] = json!(args);
        }
        "HEALTHCHECK" => {
            stage.config["config"]["Healthcheck"] =
                crate::image_config::healthcheck(args, &stage.shell)?
        }
        "CMD" => stage.config["config"]["Cmd"] = json!(command(args, &stage.shell)?),
        "ENTRYPOINT" => stage.config["config"]["Entrypoint"] = json!(command(args, &stage.shell)?),
        "SHELL" => stage.shell = serde_json::from_str(args)?,
        "USER" => stage.config["config"]["User"] = json!(args),
        "EXPOSE" => crate::image_config::expose(&mut stage.config["config"], args)?,
        "VOLUME" => crate::image_config::add_volumes(&mut stage.config["config"], args)?,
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
    let id = build_with(store, options, &mut |line| {
        if line.starts_with("[Warning]") {
            eprintln!("{line}");
        }
    })?;
    match options.tag.first() {
        Some(tag) => parse_tag(tag),
        None => Ok(id),
    }
}

/// Builds an image, tags it with every `tag`, and returns its ID. `step`
/// gets Docker's `Step N/M : INSTRUCTION args` line before each instruction
/// runs, and warnings.
pub fn build_with(
    store: &Store,
    options: &Build,
    step_line: &mut dyn FnMut(&str),
) -> Result<String> {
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
    // Arguments declared before the first FROM, for FROM lines and for
    // stages that declare them again.
    let mut globals: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut consumed = BTreeSet::new();
    let mut current: Option<Stage> = None;
    let mut previous = BTreeMap::new();
    let mut number = 0;
    let mut alias = None;
    let mut parsed = instructions(&source)?;
    if let Some(target) = options.target.as_deref().filter(|t| !t.is_empty()) {
        // Keep the instructions up to the end of the target stage.
        let mut found = false;
        let mut end = parsed.len();
        for (position, (_, instruction, args)) in parsed.iter().enumerate() {
            if instruction != "FROM" {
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
        .map(|(position, (line, instruction, args))| (Some(position + 1), line, instruction, args))
        .collect();
    while let Some((position, line, instruction, args)) = queue.pop_front() {
        if let Some(position) = position {
            step_line(&format!("Step {position}/{total} : {instruction} {args}"));
        }
        let execute = || -> Result<Vec<String>> {
            let args = match substitution(&instruction, &args) {
                Some(words) if instruction == "FROM" || current.is_none() => {
                    let lookup = |name: &str| globals.get(name).cloned().flatten();
                    expand(&args, &lookup, words)?
                }
                Some(words) => {
                    let stage = current
                        .as_ref()
                        .context("Dockerfile must start with FROM")?;
                    let lookup = |name: &str| stage.variable(name, &build_args);
                    expand(&args, &lookup, words)?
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
                    copy(
                        stage,
                        &context,
                        &args,
                        &filter,
                        &previous,
                        instruction == "ADD",
                    )?;
                } else {
                    let run_env = stage.run_env(&build_args);
                    step(
                        store,
                        stage,
                        &instruction,
                        &args,
                        &options.network,
                        &run_env,
                    )?;
                }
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
                let (name, rest) = trigger
                    .split_once(char::is_whitespace)
                    .unwrap_or((trigger.as_str(), ""));
                ensure!(
                    !["FROM", "ONBUILD", "MAINTAINER"]
                        .contains(&name.to_ascii_uppercase().as_str()),
                    "{}:{line}: {name} isn't allowed as an ONBUILD trigger",
                    file.display()
                );
                queue.push_front((
                    None,
                    line,
                    name.to_ascii_uppercase(),
                    rest.trim().to_owned(),
                ));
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
    let layer = snapshot(
        &final_stage.root(),
        final_stage.directory.path(),
        &final_stage.owners,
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
    for label in &options.labels {
        let (name, value) = label.split_once('=').unwrap_or((label, ""));
        ensure!(!name.is_empty(), "invalid label {label:?}");
        final_stage.config["config"]["Labels"][name] = json!(value);
    }
    let config = serde_json::to_vec(&final_stage.config)?;
    let id = store.install_image(
        tags.first().map(String::as_str),
        &config,
        &[layer.path().to_owned()],
    )?;
    for extra in tags.iter().skip(1) {
        store.tag_image(&tags[0], extra)?;
    }
    Ok(id)
}

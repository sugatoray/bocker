//! `COPY` and `ADD`.
//!
//! [`Copy::find`] turns the sources of an instruction into the list of files
//! to copy. The layer cache, the warning about large copies and the archive
//! that is unpacked over the stage's files all use that list, so they agree
//! on what the instruction reads.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    Links, Stage, Stages, append_file, chown_ids, git, json_words,
    layer_cache::{ByPath, hash_tree, readable as readable_files},
    layer_owners, layer_path,
    mode::Mode,
    parser,
    patterns::{Patterns, clean, compile, is_pattern},
    rewrite,
};
use crate::{
    containers::user_namespace::{Ids, with_all_users},
    image::{layers, size_text},
    store::digest,
};

/// The size of a copy from the build context that gets a warning.
const LARGE_COPY: u64 = 1_000_000_000;

/// Options before the sources of `COPY` and `ADD`.
#[derive(Default)]
struct Options {
    from: Option<String>,
    chown: Option<String>,
    chmod: Option<Mode>,
    exclude: Vec<String>,
    parents: bool,
    checksum: Option<String>,
    /// Whether archives are unpacked. Usually, only local ones are.
    unpack: Option<bool>,
    keep_git_dir: bool,
}

/// Where the `--flag[=value]` words at the front of `args` end.
pub(super) fn flags_end(args: &str) -> usize {
    parser::words(args)
        .into_iter()
        .take_while(|word| args[word.clone()].starts_with("--"))
        .last()
        .map_or(0, |word| word.end)
}

/// The image or stage of `--from`, if the instruction has one.
pub(super) fn from(name: &str, args: &str) -> Result<Option<String>> {
    Ok(options(name, args)?.0.from)
}

/// The `--from` of `COPY` as the Dockerfile has it, before its variables have
/// values.
pub(super) fn given_from(args: &str) -> Option<String> {
    shell_words::split(&args[..flags_end(args)])
        .ok()?
        .iter()
        .rev()
        .find_map(|flag| flag.strip_prefix("--from="))
        .filter(|from| !from.is_empty())
        .map(str::to_owned)
}

/// Checks the form of an instruction that doesn't run: the names of its
/// options, and that it has a source and a destination.
pub(super) fn check(name: &str, parsed: &parser::Instruction) -> Result<()> {
    let args = parsed.without_heredocs();
    let (flags, rest) = args.split_at(flags_end(&args));
    // As in Docker, a mode is read only when the instruction runs, and so is
    // what has a variable.
    let fixed: Vec<_> = shell_words::split(flags)?
        .into_iter()
        .filter(|flag| !flag.starts_with("--chmod=") && !flag.contains('$'))
        .collect();
    read_options(name, fixed)?;
    let words =
        json_words(rest.trim_start()).map_or_else(|| parser::words(rest).len(), |w| w.len());
    ensure!(
        words + parsed.heredocs.len() >= 2 && words > 0,
        "{name} needs a source and destination"
    );
    Ok(())
}

fn options<'a>(name: &str, args: &'a str) -> Result<(Options, &'a str)> {
    let (flags, rest) = args.split_at(flags_end(args));
    Ok((
        read_options(name, shell_words::split(flags)?)?,
        rest.trim_start(),
    ))
}

fn read_options(name: &str, flags: Vec<String>) -> Result<Options> {
    let mut options = Options::default();
    for flag in flags {
        let (key, value) = flag
            .split_once('=')
            .map_or((flag.as_str(), None), |(key, value)| (key, Some(value)));
        let switch = || match value.map(str::to_ascii_lowercase).as_deref() {
            None | Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(other) => {
                bail!("expecting boolean value for flag {key}, not: {other}")
            }
        };
        match (key, value) {
            ("--from", Some(stage)) if name == "COPY" => {
                options.from = Some(stage.to_owned()).filter(|stage| !stage.is_empty())
            }
            ("--chown", Some(owner)) if !owner.is_empty() => options.chown = Some(owner.to_owned()),
            ("--chmod", Some(mode)) => options.chmod = Some(Mode::parse(mode)?),
            ("--exclude", Some(pattern)) => options.exclude.push(pattern.to_owned()),
            ("--exclude", None) => bail!("missing a value on flag: --exclude"),
            ("--parents", _) if name == "COPY" => options.parents = switch()?,
            ("--checksum", Some(sum)) if name == "ADD" => {
                options.checksum = Some(sum.to_owned()).filter(|sum| !sum.is_empty())
            }
            ("--unpack", _) if name == "ADD" => options.unpack = Some(switch()?),
            ("--keep-git-dir", _) if name == "ADD" => options.keep_git_dir = switch()?,
            // Bocker publishes one flattened layer, so --link changes nothing.
            ("--link", _) => {
                switch()?;
            }
            _ => bail!("unsupported {name} option {flag}"),
        }
    }
    Ok(options)
}

/// Checks the form of `--checksum`, and returns its SHA-256 digest.
fn checksum(text: &str) -> Result<&str> {
    let sum = text
        .strip_prefix("sha256:")
        .context("unsupported digest algorithm: use sha256:DIGEST")?;
    ensure!(
        sum.len() == 64
            && sum
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "invalid checksum digest {sum:?}: use 64 hexadecimal digits"
    );
    Ok(sum)
}

/// Follows the links in `path` inside `root`, as a program that runs there
/// does. Names that don't exist stay as they are. The result is relative to
/// `root`, and has no links but the last name, unless `last` follows it too.
pub(super) fn resolve(root: &Path, path: &Path, last: bool) -> Result<PathBuf> {
    let mut resolved = PathBuf::new();
    let mut pending: Vec<_> = clean(path)
        .iter()
        .rev()
        .map(|part| part.to_owned())
        .collect();
    let mut links = 0;
    while let Some(part) = pending.pop() {
        if part == ".." {
            resolved.pop();
            continue;
        }
        let next = resolved.join(&part);
        let link = match fs::read_link(root.join(&next)) {
            Ok(link) if last || !pending.is_empty() => link,
            _ => {
                resolved = next;
                continue;
            }
        };
        links += 1;
        ensure!(links <= 255, "too many links in {}", path.display());
        if link.is_absolute() {
            resolved = PathBuf::new();
        }
        pending.extend(
            link.components()
                .rev()
                .filter(|part| matches!(part, Component::Normal(_) | Component::ParentDir))
                .map(|part| part.as_os_str().to_owned()),
        );
    }
    Ok(resolved)
}

/// The names in a folder, sorted.
pub(super) fn names(directory: &Path) -> Result<Vec<std::ffi::OsString>> {
    let mut names = directory
        .read_dir()
        .with_context(|| format!("read {}", directory.display()))?
        .map(|entry| Ok(entry?.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

pub(super) fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// The paths in `base` that a pattern matches one name at a time. Links to
/// folders count only before the first wildcard, as in Docker.
fn matches(base: &Path, pattern: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![PathBuf::new()];
    let mut wildcard = false;
    for part in pattern.components() {
        let part = part.as_os_str().to_string_lossy();
        // `**` is `*` here.
        let name = compile(&part.replace("**", "*"))?;
        let mut next = Vec::new();
        for directory in found {
            let directory_path = base.join(resolve(base, &directory, !wildcard)?);
            if !is_dir(&directory_path) {
                continue;
            }
            for entry in names(&directory_path)? {
                if name.is_match(&entry.to_string_lossy()) {
                    next.push(directory.join(entry));
                }
            }
        }
        found = next;
        wildcard |= is_pattern(&part);
    }
    Ok(found)
}

/// The paths in `base` that a pattern with `**` matches, for `--parents`.
/// What is in a matching folder belongs to it, and isn't listed.
fn deep_matches(base: &Path, pattern: &Path) -> Result<Vec<PathBuf>> {
    let whole = compile(&pattern.to_string_lossy())?;
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(path) = pending.pop() {
        if !path.as_os_str().is_empty() && whole.is_match(&path.to_string_lossy()) {
            found.push(path);
        } else if is_dir(&base.join(&path)) {
            let names = names(&base.join(&path))?;
            pending.extend(names.iter().rev().map(|name| path.join(name)));
        }
    }
    Ok(found)
}

/// A file, folder or link to copy.
pub(super) struct Entry {
    /// Where it is on disk.
    pub path: PathBuf,
    /// Where it goes, below the destination. Empty for a folder whose
    /// content is copied.
    pub to: PathBuf,
    /// Its path in the build context or the source stage.
    pub relative: PathBuf,
    pub metadata: fs::Metadata,
}

/// What one source, or one match of a wildcard, gives.
struct Found {
    /// The source's path in the build context or the source stage.
    relative: PathBuf,
    /// Whether the content of a folder goes to the destination.
    directory: bool,
    entries: Vec<Entry>,
}

/// Which files below a source are copied.
pub(super) struct Filter<'a> {
    pub ignore: Option<&'a Patterns>,
    pub exclude: &'a Patterns,
}

impl Filter<'_> {
    fn ignored(&self, relative: &Path) -> bool {
        self.ignore.is_some_and(|ignore| ignore.excludes(relative))
    }

    /// Whether something in an ignored folder can be there.
    fn ignored_partly(&self) -> bool {
        self.ignore.is_some_and(Patterns::takes_back)
    }

    /// Adds `entry` and all that is in it.
    pub fn walk(&self, entry: Entry, entries: &mut Vec<Entry>) -> Result<()> {
        let ignored = self.ignored(&entry.relative);
        let excluded = self.exclude.excludes(&entry.to);
        if !entry.metadata.is_dir() {
            if !excluded && !ignored {
                entries.push(entry);
            }
            return Ok(());
        }
        if excluded && !self.exclude.takes_back() || ignored && !self.ignored_partly() {
            return Ok(());
        }
        let position = entries.len();
        let names = names(&entry.path)?;
        let (path, to, relative) = (entry.path.clone(), entry.to.clone(), entry.relative.clone());
        entries.push(entry);
        for name in names {
            let relative = relative.join(&name);
            let path = path.join(&name);
            let metadata = fs::symlink_metadata(&path)?;
            let to = to.join(&name);
            let child = Entry {
                path,
                to,
                relative,
                metadata,
            };
            self.walk(child, entries)?;
        }
        // An excluded folder is there only for what is taken back.
        if (excluded || ignored) && entries.len() == position + 1 {
            entries.pop();
        }
        Ok(())
    }
}

/// Whether `path` is a tar archive, compressed or not, which `ADD` unpacks.
fn is_archive(path: &Path) -> Result<bool> {
    let input = layers::decoded(File::open(path)?)?;
    let mut archive = tar::Archive::new(input);
    Ok(matches!(archive.entries()?.next(), Some(Ok(_))))
}

/// Adds the entries of the archive at `source` under `destination`, and their
/// paths to `unpacked`.
fn unpack_into(
    archive: &mut tar::Builder<&File>,
    source: &Path,
    destination: &Path,
    unpacked: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let mut input = tar::Archive::new(layers::decoded(File::open(source)?)?);
    for entry in input.entries()? {
        let mut entry = entry?;
        let path = layers::safe_relative(&entry.path()?)?;
        if path.as_os_str().is_empty() {
            continue;
        }
        let target = destination.join(&path);
        unpacked.insert(layer_path(&target));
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

/// Where an instruction reads from.
pub(super) struct Reads<'a> {
    pub context: &'a Path,
    pub ignore: &'a Patterns,
    pub stages: &'a Stages,
    /// The socket of `--ssh default`.
    pub agent: Option<&'a Path>,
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

/// The name of the file that a URL gives in a folder.
fn url_name(url: &str) -> Result<PathBuf> {
    let parsed = url::Url::parse(url)?;
    let name = parsed
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .filter(|name| !name.is_empty())
        .with_context(|| format!("cannot determine a file name from {url}"))?;
    Ok(name.into())
}

/// A `COPY` or `ADD` instruction, with what it reads.
pub(super) struct Copy<'a> {
    name: &'a str,
    options: Options,
    exclude: Patterns,
    sources: Vec<String>,
    destination: String,
    /// The stage or image of `--from`.
    from: Option<&'a Stage>,
    downloads: BTreeMap<String, Download>,
    /// The repositories that `ADD` fetched, by source.
    checkouts: BTreeMap<String, git::Checkout>,
    /// Files from heredocs, with their names.
    inline: Vec<(String, String)>,
    /// What each source gives, when they are in the build context.
    found: Vec<Vec<Found>>,
}

impl<'a> Copy<'a> {
    /// Reads the instruction, and downloads what `ADD` takes from URLs: the
    /// cache can't tell otherwise whether it changed.
    pub fn new(
        name: &'a str,
        args: &str,
        reads: &Reads<'a>,
        inline: Vec<(String, String)>,
        temp: &Path,
    ) -> Result<Self> {
        let (options, args) = options(name, args)?;
        let mut sources = match json_words(args) {
            Some(words) => words,
            None => shell_words::split(args)?,
        };
        ensure!(
            sources.len() + inline.len() >= 2 && !sources.is_empty(),
            "{name} needs a source and destination"
        );
        let destination = sources.pop().unwrap();
        let mut repositories = BTreeMap::new();
        for source in &sources {
            if let Some(repository) = git::Source::parse(source)? {
                ensure!(name == "ADD", "source can't be a git ref for {name}");
                let sum = options.checksum.as_deref();
                let repository = repository.with_options(sum, options.keep_git_dir)?;
                repositories.insert(source.clone(), repository);
            }
            ensure!(
                name == "ADD" || !is_url(source),
                "source can't be a URL for {name}"
            );
        }
        if options.checksum.is_some() {
            ensure!(
                sources.len() + inline.len() == 1,
                "checksum can't be specified for multiple sources"
            );
            ensure!(
                sources
                    .iter()
                    .all(|source| is_url(source) || repositories.contains_key(source)),
                "checksum requires HTTP(S) or Git sources"
            );
        }
        let mut checkouts = BTreeMap::new();
        for (source, repository) in &repositories {
            checkouts.insert(source.clone(), repository.fetch(temp, reads.agent)?);
        }
        let sum = match repositories.is_empty() {
            true => options.checksum.as_deref().map(checksum).transpose()?,
            false => None,
        };
        let mut downloads = BTreeMap::new();
        if name == "ADD" {
            for url in &sources {
                if !is_url(url) || repositories.contains_key(url) {
                    continue;
                }
                let download = download(url, temp)?;
                if let Some(sum) = sum {
                    let actual = digest(File::open(download.file.path())?)?;
                    ensure!(
                        actual == sum,
                        "digest mismatch sha256:{actual}: sha256:{sum}"
                    );
                }
                downloads.insert(url.clone(), download);
            }
        }
        let from = options
            .from
            .as_ref()
            .map(|from| {
                reads
                    .stages
                    .get(from)
                    .with_context(|| format!("unknown build stage {from}"))
            })
            .transpose()?;
        let mut copy = Self {
            exclude: Patterns::new(options.exclude.iter().map(String::as_str))?,
            name,
            options,
            sources,
            destination,
            from,
            downloads,
            checkouts,
            inline,
            found: Vec::new(),
        };
        if from.is_none() {
            copy.found = copy.find(reads.context, Some(reads.ignore))?;
        }
        Ok(copy)
    }

    /// What each source gives in `base`. Nothing for a URL.
    fn find(&self, base: &Path, ignore: Option<&Patterns>) -> Result<Vec<Vec<Found>>> {
        let filter = Filter {
            ignore,
            exclude: &self.exclude,
        };
        self.sources
            .iter()
            .map(|source| {
                if self.downloads.contains_key(source) {
                    return Ok(Vec::new());
                }
                if let Some(checkout) = self.checkouts.get(source) {
                    return self.find_checkout(checkout);
                }
                self.find_source(base, &filter, source)
                    .with_context(|| format!("{} source {source}", self.name))
            })
            .collect()
    }

    /// The files of a repository, for which `.dockerignore` doesn't count.
    fn find_checkout(&self, checkout: &git::Checkout) -> Result<Vec<Found>> {
        let filter = Filter {
            ignore: None,
            exclude: &self.exclude,
        };
        let mut entries = Vec::new();
        let entry = Entry {
            path: checkout.path.clone(),
            to: PathBuf::new(),
            relative: PathBuf::new(),
            metadata: fs::symlink_metadata(&checkout.path)?,
        };
        filter.walk(entry, &mut entries)?;
        Ok(vec![Found {
            relative: PathBuf::new(),
            directory: true,
            entries,
        }])
    }

    fn find_source(&self, base: &Path, filter: &Filter, source: &str) -> Result<Vec<Found>> {
        let parents = self.options.parents;
        // `--parents` keeps the folders after a `/./`.
        let (dropped, kept) = source
            .trim_start_matches("./")
            .split_once("/./")
            .filter(|_| parents)
            .unwrap_or(("", source));
        let dropped = clean(Path::new(dropped));
        let whole = dropped.join(clean(Path::new(kept)));
        let dropped = dropped.components().count();
        // A file can have a name such as `[id].js`.
        let wildcard = is_pattern(source) && fs::symlink_metadata(base.join(&whole)).is_err();
        let paths = match (wildcard, parents) {
            (false, _) => vec![whole],
            (true, false) => matches(base, &whole)?,
            (true, true) => deep_matches(base, &whole)?,
        };
        let mut found = Vec::new();
        for path in paths {
            // Without `--parents`, a source that is a link gives its target.
            let relative = if parents {
                path.clone()
            } else {
                resolve(base, &path, true)?
            };
            let disk = layers::safe_parent(base, &relative, false)?;
            let metadata = fs::symlink_metadata(&disk)?;
            let to: PathBuf = if parents {
                path.components().skip(dropped).collect()
            } else if metadata.is_dir() {
                PathBuf::new()
            } else {
                path.file_name().context("invalid source name")?.into()
            };
            let ignored = filter.ignored(&relative);
            let reason = if ignored && !(metadata.is_dir() && filter.ignored_partly())
                || path != relative && filter.ignored(&path)
            {
                Some(".dockerignore")
            } else if parents && !self.exclude.takes_back() && self.exclude.excludes(&to) {
                Some("--exclude")
            } else {
                None
            };
            if let Some(reason) = reason {
                ensure!(wildcard, "it is excluded by {reason}");
                continue;
            }
            let mut entries = Vec::new();
            let above = to.components().count().saturating_sub(1);
            for depth in 1..=above {
                let part = |path: &Path, depth| path.components().take(depth).collect::<PathBuf>();
                let relative = part(&path, dropped + depth);
                let path = base.join(&relative);
                entries.push(Entry {
                    metadata: fs::symlink_metadata(&path)?,
                    path,
                    to: part(&to, depth),
                    relative,
                });
            }
            let directory = metadata.is_dir() && !parents;
            let entry = Entry {
                path: disk,
                to,
                relative: relative.clone(),
                metadata,
            };
            if directory || parents {
                filter.walk(entry, &mut entries)?;
            } else {
                entries.push(entry);
            }
            if ignored && entries.len() == above {
                ensure!(wildcard, "it is excluded by .dockerignore");
                continue;
            }
            found.push(Found {
                relative,
                directory,
                entries,
            });
        }
        Ok(found)
    }

    /// Warnings about what the instruction reads from the build context:
    /// nothing for a wildcard, or very much, which is often there by
    /// accident. They only look at names and sizes, so they can come before
    /// the build reads the files.
    pub fn warnings(&self, args: &str) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut sizes = BTreeMap::<PathBuf, u64>::new();
        for (source, found) in self.sources.iter().zip(&self.found) {
            if found.is_empty() && !self.downloads.contains_key(source) {
                warnings.push(format!("[Warning] {} {source} matches no files", self.name));
            }
            if self.checkouts.contains_key(source) {
                continue;
            }
            for found in found {
                for entry in found.entries.iter().filter(|e| e.metadata.is_file()) {
                    let below = entry.relative.strip_prefix(&found.relative).ok();
                    let part = below.and_then(|below| below.components().next());
                    let part = match part {
                        Some(part) => found.relative.join(part),
                        None => found.relative.clone(),
                    };
                    // A file with holes, such as a disk image, counts in
                    // full, because the build reads and stores it so.
                    let size = sizes.entry(part).or_default();
                    *size = size.saturating_add(entry.metadata.len());
                }
            }
        }
        let total = sizes.values().fold(0u64, |a, b| a.saturating_add(*b));
        if total >= LARGE_COPY
            && let Some((path, size)) = sizes.iter().max_by_key(|(_, size)| **size)
        {
            warnings.push(format!(
                "[Warning] {} {args} reads {} from the build context, {} {} ({}). \
                 To leave out files that the image doesn't need, list them in .dockerignore.",
                self.name,
                size_text(total, true),
                if *size > total / 2 {
                    "most of it in"
                } else {
                    "and the largest part is"
                },
                path.display(),
                size_text(*size, true),
            ));
        }
        warnings
    }

    /// What the instruction reads, for the layer cache. `None` for a stage
    /// that isn't cached.
    pub fn inputs(&self, cwd: &str) -> Result<Option<Value>> {
        let mut read = Vec::new();
        if let Some(stage) = self.from {
            let Some(state) = &stage.state else {
                return Ok(None);
            };
            read.push(json!(state));
        }
        for (source, found) in self.sources.iter().zip(&self.found) {
            if let Some(download) = self.downloads.get(source) {
                read.push(json!(digest(File::open(download.file.path())?)?));
            }
            if let Some(checkout) = self.checkouts.get(source) {
                read.push(checkout.key.clone());
                continue;
            }
            for found in found {
                let mut files = Vec::new();
                for entry in &found.entries {
                    let content = if !entry.metadata.is_dir() {
                        hash_tree(&entry.path, Path::new(""), None)?
                    } else if entry.to.as_os_str().is_empty() {
                        continue; // only its content is copied
                    } else {
                        format!("{:o}", entry.metadata.mode())
                    };
                    files.push(json!([entry.to.as_os_str().as_bytes(), content]));
                }
                read.push(json!([found.directory, files]));
            }
        }
        Ok(Some(json!([
            self.name,
            self.from.is_some(),
            self.options.chown,
            self.options.chmod,
            self.options.exclude,
            self.options.parents,
            self.options.unpack,
            self.sources,
            self.destination,
            cwd,
            read,
            self.inline,
        ])))
    }

    pub fn run(&self, stage: &mut Stage) -> Result<()> {
        // Root of a user namespace could read files that this user may not.
        if self.from.is_none() {
            for entry in self.found.iter().flatten().flat_map(|found| &found.entries) {
                if entry.metadata.is_file() {
                    File::open(&entry.path)
                        .with_context(|| format!("read {}", entry.relative.display()))?;
                }
            }
        }
        // First, so that this process knows that they are unpacked.
        stage.root()?;
        if let Some(from) = self.from {
            from.root()?;
        }
        let owners = with_all_users(|ids| {
            self.write(stage, ids)?;
            Ok(ByPath(std::mem::take(&mut stage.files.get_mut().owners)))
        })?;
        stage.files.get_mut().owners = owners.0;
        Ok(())
    }

    fn write(&self, stage: &mut Stage, ids: &Ids) -> Result<()> {
        let name = self.name;
        let found;
        let readable;
        // Files of a stage or an image keep their owners, as in Docker.
        let mut owners = BTreeMap::new();
        let (sources, modes) = match self.from {
            Some(from) => {
                let root = from.root()?;
                readable = readable_files(&root)?;
                found = self.find(&root, None)?;
                (&found, Some(&readable.0))
            }
            None => (&self.found, None),
        };
        // The modes of the copied files that had to be made readable.
        let mut closed = BTreeMap::new();
        let root = stage.root()?;
        let owner = match &self.options.chown {
            Some(spec) => Some(chown_ids(&root, spec)?),
            None => None,
        };
        let count = sources.iter().flatten().count() + self.downloads.len() + self.inline.len();
        if count == 0 {
            return Ok(());
        }
        let given = Path::new(stage.cwd()).join(&self.destination);
        // Folders on the way may be closed to their owner.
        let mut opened = layers::Opened::new(&root);
        opened.parents(&clean(&given).join("file"))?;
        // `/lib/` can be a link to `/usr/lib/`.
        let destination = resolve(&root, &given, true)?;
        opened.parents(&destination.join("file"))?;
        let directory = self.options.parents
            || self.destination.ends_with('/')
            || self.destination == "."
            || self.destination.ends_with("/.")
            || sources.iter().flatten().any(|found| found.directory)
            || is_dir(&root.join(&destination));
        ensure!(
            count == 1 || directory,
            "{name} with multiple sources requires a directory destination"
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let header = |kind, mode, size| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_mode(mode);
            header.set_size(size);
            header.set_mtime(now);
            header
        };
        // Where a file with this name goes.
        let place = |to: &Path| -> Result<PathBuf> {
            let target = if directory {
                destination.join(layers::safe_relative(to)?)
            } else {
                destination.clone()
            };
            ensure!(!target.as_os_str().is_empty(), "cannot copy a file over /");
            ensure!(
                !is_dir(&root.join(&target)),
                "cannot replace directory /{} with a file",
                target.display()
            );
            Ok(target)
        };
        let not_directory = |target: &Path| {
            fs::symlink_metadata(root.join(target)).is_ok_and(|metadata| !metadata.is_dir())
        };
        // What `--chmod` is not for: the files of archives, and with letters, the
        // folders that only the destination needs.
        let mut unpacked = BTreeSet::new();
        let mut unchanged = BTreeSet::new();
        let file = tempfile::NamedTempFile::new_in(stage.directory.path())?;
        {
            let mut archive = tar::Builder::new(file.as_file());
            archive.follow_symlinks(false);
            archive.sparse(false); // as in `snapshot`
            // The folders that the destination needs.
            let mut folder = PathBuf::new();
            let mut above = destination.components();
            if !directory {
                above.next_back();
            }
            for part in above {
                folder.push(part);
                ensure!(
                    !not_directory(&folder),
                    "cannot copy to non-directory: /{}",
                    folder.display()
                );
                if !is_dir(&root.join(&folder)) {
                    let mut header = header(tar::EntryType::Directory, 0o755, 0);
                    archive.append_data(&mut header, &folder, std::io::empty())?;
                    if matches!(self.options.chmod, Some(Mode::Letters(_))) {
                        unchanged.insert(layer_path(&folder));
                    }
                }
            }
            // An archive makes the destination a folder, also without a slash.
            let unpack = |archive: &mut _, path: &Path, unpacked: &mut _| -> Result<()> {
                if !directory && !is_dir(&root.join(&destination)) {
                    let mut header = header(tar::EntryType::Directory, 0o755, 0);
                    let archive: &mut tar::Builder<&File> = archive;
                    archive.append_data(&mut header, &destination, std::io::empty())?;
                }
                unpack_into(archive, path, &destination, unpacked)
            };
            for (source, found) in self.sources.iter().zip(sources) {
                if let Some(download) = self.downloads.get(source) {
                    if self.options.unpack == Some(true) && is_archive(download.file.path())? {
                        let path = download.file.path();
                        unpack(&mut archive, path, &mut unpacked)?;
                        continue;
                    }
                    let size = download.file.as_file().metadata()?.len();
                    let mut header = header(tar::EntryType::Regular, 0o600, size);
                    header.set_mtime(download.modified);
                    let target = place(&if directory {
                        url_name(source)?
                    } else {
                        PathBuf::new()
                    })?;
                    archive.append_data(&mut header, target, File::open(download.file.path())?)?;
                }
                for found in found {
                    // For each source: the next one may replace its files.
                    let mut links = Links::new();
                    for entry in &found.entries {
                        let target = match entry.metadata.is_dir() || directory {
                            true => destination.join(&entry.to),
                            false => destination.clone(),
                        };
                        owners.remove(&target);
                        unpacked.remove(&target);
                        if let (Some(stat), Some(from)) = (
                            modes.and_then(|files| files.get(&entry.relative)),
                            self.from,
                        ) && !entry.to.as_os_str().is_empty()
                        {
                            let files = from.files.borrow();
                            let known = files.owners.get(&entry.relative);
                            owners.insert(target.clone(), stat.owner(known));
                            let mode = stat.mode();
                            // A later source can replace the file.
                            if mode == entry.metadata.mode() & 0o7777 {
                                closed.remove(&target);
                            } else {
                                closed.insert(target.clone(), mode);
                            }
                        }
                        if entry.metadata.is_dir() {
                            if entry.to.as_os_str().is_empty() {
                                continue;
                            }
                            let target = destination.join(&entry.to);
                            ensure!(
                                !not_directory(&target),
                                "cannot copy to non-directory: /{}",
                                target.display()
                            );
                            archive.append_dir(target, &entry.path)?;
                            continue;
                        }
                        ensure!(
                            entry.metadata.is_file() || entry.metadata.is_symlink(),
                            "unsupported {name} source {}",
                            entry.relative.display()
                        );
                        if name == "ADD"
                            && !found.directory
                            && self.options.unpack != Some(false)
                            && is_archive(&entry.path)?
                        {
                            unpack(&mut archive, &entry.path, &mut unpacked)?;
                            continue;
                        }
                        let target = place(&entry.to)?;
                        append_file(
                            &mut archive,
                            &entry.path,
                            &entry.metadata,
                            &target,
                            &mut links,
                        )?;
                    }
                }
            }
            for (file, content) in &self.inline {
                let mut header = header(tar::EntryType::Regular, 0o644, content.len() as u64);
                archive.append_data(&mut header, place(Path::new(file))?, content.as_bytes())?;
            }
            archive.finish()?;
        }
        opened.close()?;
        // Apply --chmod and --chown.
        let file = rewrite(file.path(), stage.directory.path(), |path, header| {
            if let Some(mode) = closed.get(&layer_path(path)) {
                header.set_mode(*mode);
            }
            if let Some(mode) = &self.options.chmod
                && !header.entry_type().is_symlink()
                && !unchanged.contains(&layer_path(path))
                && !unpacked.contains(&layer_path(path))
            {
                let directory = header.entry_type().is_dir();
                let mode = mode.of(header.mode()?, directory);
                // The build reads the files as its own user, who can't get into
                // a folder without the permission to search it, as root can.
                let folder = match directory {
                    true => 0o700 | (mode & 0o444) >> 2,
                    false => 0,
                };
                header.set_mode(mode | folder);
            }
            let path = layer_path(path);
            let owner = match owner {
                // What an archive holds has the owners in it.
                None if unpacked.contains(&path) => return Ok(()),
                None => owners.get(&path).copied().unwrap_or((0, 0)),
                Some(owner) => owner,
            };
            header.set_uid(owner.0);
            header.set_gid(owner.1);
            Ok(())
        })?;
        layers::apply(file.path(), &root, ids)?;
        layer_owners(file.path(), &mut stage.files.get_mut().owners, ids)
    }
}

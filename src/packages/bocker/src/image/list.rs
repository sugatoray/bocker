use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, hash_map::Entry},
    io::{self, Write},
    path::Path,
    time::SystemTime,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Utc};
use clap::Args;
use globset::{GlobBuilder, GlobMatcher};
use serde::Serialize;
use serde_json::Value;

use crate::{
    events::format::RowFormat,
    image::index::{MultiImage, Part, platform_name},
    image::reference::{Reference, id_prefix, repository_name},
    image::table::{Cells, Row as TableRow, Screen, Style, table},
    image::{Label, age_text, created, layer_size, size_text},
    store::{Image, Index, Store},
};

#[derive(Args)]
pub struct Options {
    /// List images with this repository and optional tag
    repository: Option<String>,
    /// Also show untagged images
    #[arg(short, long)]
    all: bool,
    /// Filter by reference, dangling, label, before, since, or until
    #[arg(short, long)]
    filter: Vec<String>,
    /// Output a table, newline-delimited JSON, or a Go template
    #[arg(long)]
    format: Option<String>,
    /// Only show unique image IDs
    #[arg(short, long)]
    quiet: bool,
    /// Show full image IDs
    #[arg(long)]
    no_trunc: bool,
    /// Include the repository digest column
    #[arg(long)]
    digests: bool,
    /// Show the platforms of multi-platform images as a tree
    #[arg(long)]
    tree: bool,
}

impl Options {
    /// Refuses what Docker doesn't support together with `--tree` yet.
    fn check_tree(&self) -> Result<()> {
        for (given, name) in [
            (self.quiet, "quiet"),
            (self.no_trunc, "no-trunc"),
            (self.digests, "show-digest"),
            (self.format.is_some(), "format"),
        ] {
            ensure!(!given, "--{name} is not yet supported with --tree");
        }
        Ok(())
    }
}

#[derive(Default)]
struct Filters<'a> {
    dangling: BTreeSet<bool>,
    labels: Vec<Label<'a>>,
    references: Vec<GlobMatcher>,
    before: Option<DateTime<FixedOffset>>,
    since: Option<DateTime<FixedOffset>>,
    until: Option<DateTime<FixedOffset>>,
}

/// Docker's `until` value: Unix seconds, an RFC 3339 time, a date, a time
/// without zone (UTC), or a duration such as `10m` or `1h30m` before now.
pub(crate) fn until_time(value: &str, now: DateTime<Utc>) -> Result<DateTime<FixedOffset>> {
    let utc = |time: DateTime<Utc>| time.fixed_offset();
    if let Ok(seconds) = value.parse::<f64>() {
        let whole = seconds.trunc() as i64;
        let nanos = ((seconds - seconds.trunc()) * 1e9) as u32;
        return DateTime::from_timestamp(whole, nanos)
            .map(utc)
            .with_context(|| format!("invalid until time {value:?}"));
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(value) {
        return Ok(time);
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(time) = chrono::NaiveDateTime::parse_from_str(value, format) {
            return Ok(utc(time.and_utc()));
        }
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Ok(utc(date.and_hms_opt(0, 0, 0).expect("midnight").and_utc()));
    }
    let nanos = crate::image::config::duration_nanos(value)
        .with_context(|| format!("invalid until time {value:?}"))?;
    Ok(utc(now - chrono::Duration::nanoseconds(nanos as i64)))
}

impl<'a> Filters<'a> {
    fn parse(index: &Index, filters: &'a [String]) -> Result<Self> {
        let mut parsed = Self::default();
        for filter in filters {
            let (key, value) = filter
                .split_once('=')
                .filter(|(_, value)| !value.is_empty())
                .with_context(|| format!("invalid image filter {filter:?}"))?;
            match key {
                "dangling" => {
                    parsed.dangling.insert(
                        value
                            .parse()
                            .context("dangling filter requires true or false")?,
                    );
                }
                "label" => parsed.labels.push(Label::parse(value)?),
                "reference" => parsed.references.push(
                    GlobBuilder::new(value)
                        .literal_separator(true)
                        .build()
                        .context("invalid reference filter pattern")?
                        .compile_matcher(),
                ),
                "before" | "since" => {
                    let date = created(index.resolve(value)?)
                        .with_context(|| format!("image {value} has no creation date"))?;
                    if key == "before" {
                        parsed.before =
                            Some(parsed.before.map_or(date, |current| current.min(date)));
                    } else {
                        parsed.since = Some(parsed.since.map_or(date, |current| current.max(date)));
                    }
                }
                "until" => {
                    let date = until_time(value, DateTime::<Utc>::from(SystemTime::now()))?;
                    parsed.until = Some(parsed.until.map_or(date, |current| current.min(date)));
                }
                _ => bail!("invalid image filter {key:?}"),
            }
        }
        Ok(parsed)
    }

    fn matches(&self, entry: EntryRow<'_>) -> bool {
        (self.dangling.is_empty() || self.dangling.contains(&entry.dangling))
            && self.labels.iter().all(|label| label.matches(entry.image))
            && self
                .before
                .is_none_or(|cutoff| entry.created.is_some_and(|date| date < cutoff))
            && self
                .since
                .is_none_or(|cutoff| entry.created.is_some_and(|date| date > cutoff))
            && self
                .until
                .is_none_or(|cutoff| entry.created.is_some_and(|date| date < cutoff))
            && (self.references.is_empty()
                || entry
                    .reference
                    .is_some_and(|name| self.matches_reference(name)))
    }

    fn matches_reference(&self, name: &str) -> bool {
        let canonical = Reference::parse(name).ok().map(|reference| {
            let repository = format!("{}/{}", reference.registry, reference.repository);
            let full = format!("{repository}{}", selector(&reference.name));
            (repository, full, reference.name)
        });
        self.references.iter().any(|pattern| {
            pattern.is_match(name)
                || pattern.is_match(split_name(name).0)
                || canonical
                    .as_ref()
                    .is_some_and(|(repository, full, familiar)| {
                        pattern.is_match(full)
                            || pattern.is_match(repository)
                            || pattern.is_match(familiar)
                            || pattern.is_match(split_name(familiar).0)
                    })
        })
    }
}

#[derive(Clone, Copy)]
struct EntryRow<'a> {
    reference: Option<&'a str>,
    /// A digest a registry gave the image in the tag's repository.
    digest: Option<&'a str>,
    /// Whether the image has no tag at all.
    dangling: bool,
    /// The image that the name stands for.
    image: &'a Image,
    /// All platforms of it, with the digest of their index.
    whole: Option<(&'a str, &'a MultiImage)>,
    created: Option<DateTime<FixedOffset>>,
}

impl<'a> EntryRow<'a> {
    fn images(&self, index: &'a Index) -> Vec<&'a Image> {
        self.whole
            .map_or_else(|| vec![self.image], |(_, whole)| index.images_of(whole))
    }

    /// How many containers use one of the platforms.
    fn containers(&self, index: &Index, containers: &HashMap<String, u64>) -> u64 {
        let images = self.images(index).into_iter();
        images.filter_map(|image| containers.get(&image.id)).sum()
    }
}

fn selector(reference: &str) -> &str {
    let (repository, _, _) = split_name(reference);
    &reference[repository.len()..]
}

pub(crate) fn split_name(reference: &str) -> (&str, &str, &str) {
    if let Some((repo, digest)) = reference.split_once('@') {
        return (repo, "<none>", digest);
    }
    reference
        .rsplit_once(':')
        .filter(|(_, tag)| !tag.contains('/'))
        .map_or((reference, "latest", "<none>"), |(repo, tag)| {
            (repo, tag, "<none>")
        })
}

fn displayed_id(id: &str, full: bool) -> &str {
    if full {
        id
    } else {
        id_prefix(id).and_then(|hex| hex.get(..12)).unwrap_or(id)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Row<'a> {
    containers: String,
    repository: &'a str,
    tag: &'a str,
    digest: &'a str,
    #[serde(rename = "ID")]
    id: &'a str,
    created_at: String,
    created_since: String,
    size: String,
    shared_size: &'a str,
    unique_size: &'a str,
}

/// The images' rows: one for each tag, and one for each untagged image.
fn tag_entries(index: &Index) -> Vec<EntryRow<'_>> {
    let mut entries = Vec::new();
    let mut named = BTreeSet::new();
    for (name, id) in &index.tags {
        if let Some(image) = index.images.get(id) {
            named.insert(id);
            entries.push(EntryRow {
                reference: Some(name),
                digest: None,
                dangling: false,
                image,
                whole: index.tagged(name),
                created: created(image),
            });
        }
    }
    let members = index.members();
    entries.extend(
        index
            .images
            .values()
            .filter(|image| !named.contains(&image.id) && !members.contains(image.id.as_str()))
            .map(|image| EntryRow {
                reference: None,
                digest: None,
                dangling: true,
                image,
                whole: None,
                created: created(image),
            }),
    );
    entries
}

/// The rows Docker shows with digests: one for each tag and digest of the
/// same repository, and one for each digest whose repository has no tag.
fn digest_entries<'a>(index: &'a Index) -> Vec<EntryRow<'a>> {
    let mut entries = Vec::new();
    let members = index.members();
    for image in index.images.values() {
        let (pinned, tags): (Vec<&str>, Vec<&str>) = index
            .tags
            .iter()
            .filter(|(_, id)| **id == image.id)
            .map(|(name, _)| name.as_str())
            .partition(|name| name.contains('@'));
        if tags.is_empty() && pinned.is_empty() && members.contains(image.id.as_str()) {
            continue;
        }
        let row = |reference: Option<&'a str>, digest| EntryRow {
            reference,
            digest,
            dangling: tags.is_empty() && pinned.is_empty(),
            image,
            whole: reference.and_then(|name| index.tagged(name)),
            created: created(image),
        };
        let mut digests: BTreeSet<&str> = index.repo_digests(&image.id).into_iter().collect();
        digests.extend(&pinned);
        let mut shown = BTreeSet::new();
        for tag in &tags {
            let repository = repository_name(tag);
            let own: Vec<_> = digests
                .iter()
                .filter(|name| repository_name(name) == repository)
                .collect();
            if own.is_empty() {
                entries.push(row(Some(*tag), None));
            }
            for name in own {
                shown.insert(*name);
                entries.push(row(Some(*tag), Some(split_name(name).2)));
            }
        }
        let rest: Vec<_> = digests.difference(&shown).collect();
        if tags.is_empty() && rest.is_empty() {
            entries.push(row(None, None));
        }
        entries.extend(rest.into_iter().map(|name| row(Some(*name), None)));
    }
    entries
}

/// The size of each image's layers, from one size for each layer.
struct Sizes<'a> {
    store: &'a Store,
    layers: HashMap<&'a str, u64>,
    layer: fn(&Path) -> Result<u64>,
}

impl<'a> Sizes<'a> {
    fn new(store: &'a Store, layer: fn(&Path) -> Result<u64>) -> Self {
        Self {
            store,
            layers: HashMap::new(),
            layer,
        }
    }

    fn image(&mut self, image: &'a Image) -> Result<u64> {
        let mut size = 0_u64;
        for layer in &image.layers {
            let bytes = match self.layers.entry(layer.as_str()) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => *entry.insert((self.layer)(&self.store.layer(layer))?),
            };
            size = size.checked_add(bytes).context("image size overflow")?;
        }
        Ok(size)
    }

    fn images(&mut self, images: &[&'a Image]) -> Result<u64> {
        let mut size = 0_u64;
        for image in images {
            size = size
                .checked_add(self.image(image)?)
                .context("image size overflow")?;
        }
        Ok(size)
    }
}

fn stored_size(path: &Path) -> Result<u64> {
    let metadata = path
        .metadata()
        .with_context(|| format!("read the size of {}", path.display()))?;
    Ok(metadata.len())
}

/// One manifest of an image, with the bytes of it that are in the store.
pub(crate) struct Manifest<'a> {
    /// What the index says about it, if the image has one.
    pub part: Option<&'a Part>,
    /// None for an attestation, or a platform that is not in the store.
    pub image: Option<&'a Image>,
    pub content: u64,
    pub unpacked: u64,
}

impl<'a> Manifest<'a> {
    /// The manifest's digest, or the ID of an image without an index.
    pub fn digest(&self) -> &'a str {
        let id = self.image.map_or("", |image| &image.id);
        self.part.map_or(id, Part::digest)
    }

    pub fn is_attestation(&self) -> bool {
        self.part.is_some_and(|part| part.attests().is_some())
    }

    pub fn is_stored(&self) -> bool {
        self.part.is_none_or(Part::is_stored)
    }

    /// What has the platform: the index, or else the image's config.
    pub fn platform(&self) -> Option<&'a Value> {
        let named = self.part.map(|part| &part.descriptor["platform"]);
        let named = named.filter(|platform| platform_name(platform).is_some());
        named.or_else(|| self.image.map(|image| &image.config))
    }
}

/// Measures the parts of images. The caller holds the store lock.
pub(crate) struct ContentSizes<'a> {
    store: &'a Store,
    index: &'a Index,
    unpacked: Sizes<'a>,
    stored: Sizes<'a>,
}

impl<'a> ContentSizes<'a> {
    pub fn new(store: &'a Store, index: &'a Index) -> Self {
        Self {
            store,
            index,
            unpacked: Sizes::new(store, layer_size),
            stored: Sizes::new(store, stored_size),
        }
    }

    fn blobs(&self, digests: &[String]) -> Result<u64> {
        let sizes = digests
            .iter()
            .map(|digest| stored_size(&self.store.blob(digest)?));
        sizes.sum()
    }

    fn content(&mut self, image: &'a Image) -> Result<u64> {
        let config = self.store.image_config(image)?.len() as u64;
        Ok(self.stored.image(image)?.saturating_add(config))
    }

    /// The manifests of an image in the order of its index, or the image alone
    /// if it has none.
    pub fn manifests(
        &mut self,
        image: &'a Image,
        whole: Option<(&'a str, &'a MultiImage)>,
    ) -> Result<Vec<Manifest<'a>>> {
        let parts = whole.map_or_else(
            || vec![(None, Some(image))],
            |(_, whole)| {
                let parts = whole.parts.iter().map(|part| {
                    let image = part.image.as_ref().and_then(|id| self.index.images.get(id));
                    (Some(part), image)
                });
                parts.collect()
            },
        );
        let measured = parts.into_iter().map(|(part, image)| {
            let mut content = part.map_or(Ok(0), |part| self.blobs(&part.blobs))?;
            let mut unpacked = 0;
            if let Some(image) = image {
                content += self.content(image)?;
                unpacked = self.unpacked.image(image)?;
            }
            Ok(Manifest {
                part,
                image,
                content,
                unpacked,
            })
        });
        measured.collect()
    }
}

/// Collects the cells of the table.
struct Rows<'a> {
    index: &'a Index,
    containers: &'a HashMap<String, u64>,
    sizes: ContentSizes<'a>,
}

impl<'a> Rows<'a> {
    /// The cells for an image with all its platforms.
    fn cells(&mut self, entry: &EntryRow<'a>) -> Result<Cells> {
        let images = entry.images(self.index);
        let mut content = 0;
        for image in &images {
            content += self.sizes.content(image)?;
        }
        if let Some((digest, whole)) = entry.whole {
            content += stored_size(&self.sizes.store.blob(digest)?)?;
            for part in &whole.parts {
                content += self.sizes.blobs(&part.blobs)?;
            }
        }
        Ok(Cells {
            id: displayed_id(&entry.image.id, false).to_owned(),
            disk_usage: size_text(self.sizes.unpacked.images(&images)?, true),
            content_size: size_text(content, true),
            in_use: entry.containers(self.index, self.containers) > 0,
        })
    }

    /// One row for each platform: its name, its cells, and whether the store
    /// has it.
    fn platforms(&mut self, entry: &EntryRow<'a>) -> Result<Vec<(String, Cells, bool)>> {
        let manifests = self.sizes.manifests(entry.image, entry.whole)?;
        let platforms = manifests
            .into_iter()
            .filter(|found| !found.is_attestation());
        let platforms = platforms.map(|found| {
            let platform = found.platform().and_then(platform_name);
            let image = found.image;
            let cells = Cells {
                id: displayed_id(found.digest(), false).to_owned(),
                disk_usage: size_text(found.unpacked, true),
                content_size: size_text(found.content, true),
                in_use: image.is_some_and(|image| self.containers.contains_key(&image.id)),
            };
            (platform.unwrap_or_default(), cells, found.is_stored())
        });
        Ok(platforms.collect())
    }

    fn tree(&mut self, entries: &[EntryRow<'a>]) -> Result<Vec<TableRow>> {
        // The names of one image stand together.
        let mut groups: Vec<Vec<&EntryRow<'a>>> = Vec::new();
        for entry in entries {
            let same = |other: &EntryRow<'_>| {
                other.image.id == entry.image.id
                    && other.whole.map(|(digest, _)| digest)
                        == entry.whole.map(|(digest, _)| digest)
            };
            match groups.iter_mut().find(|group| same(group[0])) {
                Some(group) => group.push(entry),
                None => groups.push(vec![entry]),
            }
        }
        let mut rows = Vec::new();
        for group in groups {
            let last = group.len() - 1;
            for (at, entry) in group.iter().enumerate() {
                rows.push(TableRow {
                    name: entry.reference.map(str::to_owned),
                    cells: (at == last).then(|| self.cells(entry)).transpose()?,
                    style: Style::Image,
                });
            }
            let platforms = self.platforms(group[0])?;
            let last = platforms.len().saturating_sub(1);
            for (at, (name, cells, stored)) in platforms.into_iter().enumerate() {
                let branch = if at == last { "└─" } else { "├─" };
                rows.push(TableRow {
                    name: Some(format!("{branch} {name}")),
                    cells: Some(cells),
                    style: if stored {
                        Style::Platform
                    } else {
                        Style::Missing
                    },
                });
            }
            rows.push(TableRow {
                name: None,
                cells: None,
                style: Style::Space,
            });
        }
        Ok(rows)
    }
}

/// The terminal on standard output, if it has a size.
fn screen() -> Option<Screen> {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) };
    (result == 0 && size.ws_col > 0).then(|| Screen {
        columns: size.ws_col.into(),
        color: std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
    })
}

pub fn list(store: &Store, options: Options) -> Result<()> {
    if options.tree {
        options.check_tree()?;
    }
    let lock = store.lock()?;
    let index = store.index()?;
    let filters = Filters::parse(&index, &options.filter)?;
    let requested = options
        .repository
        .as_deref()
        .map(Reference::parse)
        .transpose()?;
    // Like Docker, a template that asks for digests gets them unasked.
    let with_digests = options.digests
        || options
            .format
            .as_deref()
            .is_some_and(|format| format.contains(".Digest"));
    let mut entries = if with_digests {
        digest_entries(&index)
    } else {
        tag_entries(&index)
    };
    // Docker lists these only when asked, with --all or the filter.
    let dangling = options.all || !filters.dangling.is_empty();
    entries.retain(|entry| {
        (dangling || !entry.dangling)
            && requested.as_ref().is_none_or(|requested| {
                entry
                    .reference
                    .and_then(|name| Reference::parse(name).ok())
                    .is_some_and(|name| {
                        name.registry == requested.registry
                            && name.repository == requested.repository
                            && (selector(options.repository.as_deref().unwrap_or_default())
                                .is_empty()
                                || name.selector == requested.selector)
                    })
            })
            && filters.matches(*entry)
    });
    let mut output = io::stdout().lock();
    entries.sort_by_key(|entry| Reverse(entry.created));
    if options.quiet {
        drop(lock);
        let mut seen = BTreeSet::new();
        for entry in entries {
            if seen.insert(&entry.image.id) {
                writeln!(
                    output,
                    "{}",
                    displayed_id(&entry.image.id, options.no_trunc)
                )?;
            }
        }
        return Ok(());
    }

    let format = options.format.as_deref().unwrap_or("table");
    let now = DateTime::<Utc>::from(SystemTime::now());
    let mut containers: HashMap<String, u64> = HashMap::new();
    for record in store.container_records()? {
        *containers.entry(record.image_id).or_insert(0) += 1;
    }
    if options.format.is_none() && !options.digests && !options.no_trunc {
        // By name, and the images without one last, the newest first.
        entries.sort_by_key(|entry| (entry.reference.is_none(), entry.reference));
        let mut rows = Rows {
            index: &index,
            containers: &containers,
            sizes: ContentSizes::new(store, &index),
        };
        let rows = if options.tree {
            rows.tree(&entries)?
        } else {
            let rows = entries.iter().map(|entry| {
                Ok(TableRow {
                    name: entry.reference.map(str::to_owned),
                    cells: Some(rows.cells(entry)?),
                    style: Style::Image,
                })
            });
            rows.collect::<Result<_>>()?
        };
        drop(lock);
        output.write_all(table(&rows, screen()).as_bytes())?;
        return Ok(());
    }
    let mut sizes = Sizes::new(store, layer_size);
    let mut rows = Vec::new();
    for entry in entries {
        let (repository, tag, digest) = entry
            .reference
            .map_or(("<none>", "<none>", "<none>"), split_name);
        let digest = entry.digest.unwrap_or(digest);
        rows.push(Row {
            containers: entry.containers(&index, &containers).to_string(),
            repository,
            tag,
            digest,
            id: displayed_id(&entry.image.id, options.no_trunc),
            size: size_text(sizes.images(&entry.images(&index))?, true),
            created_at: entry
                .created
                .map(|date| date.to_utc().format("%Y-%m-%d %H:%M:%S %z %Z").to_string())
                .unwrap_or_default(),
            created_since: entry
                .created
                .map(|date| age_text((now - date.to_utc()).num_seconds()))
                .unwrap_or_default(),
            shared_size: "N/A",
            unique_size: "N/A",
        });
    }
    drop(lock);

    let columns = if options.digests {
        "{{.Repository}}\t{{.Tag}}\t{{.Digest}}\t{{.ID}}\t{{.CreatedSince}}\t{{.Size}}"
    } else {
        "{{.Repository}}\t{{.Tag}}\t{{.ID}}\t{{.CreatedSince}}\t{{.Size}}"
    };
    let format = RowFormat::parse("image list", format, columns)?;
    let header = Row {
        containers: "CONTAINERS".into(),
        repository: "REPOSITORY",
        tag: "TAG",
        digest: "DIGEST",
        id: "IMAGE ID",
        created_at: "CREATED AT".into(),
        created_since: "CREATED".into(),
        size: "SIZE".into(),
        shared_size: "SHARED SIZE",
        unique_size: "UNIQUE SIZE",
    };
    format.write(output, &header, &rows)
}

/// An image with the names of it that a filter matched, and the images of all
/// its platforms.
pub(crate) struct SelectedImage<'a> {
    pub image: &'a Image,
    pub names: Vec<&'a str>,
    pub platforms: Vec<&'a Image>,
    /// What the registry or archive said about all platforms.
    pub whole: Option<(&'a str, &'a MultiImage)>,
}

/// Images matching `docker images --filter` style filters, newest first. The
/// caller holds the store lock.
pub(crate) fn select<'a>(index: &'a Index, filters: &[String]) -> Result<Vec<SelectedImage<'a>>> {
    let filters = Filters::parse(index, filters)?;
    let mut selected: Vec<SelectedImage<'a>> = Vec::new();
    for entry in tag_entries(index) {
        if !filters.matches(entry) {
            continue;
        }
        let seen = selected
            .iter_mut()
            .find(|seen| seen.image.id == entry.image.id);
        let platforms = entry.images(index);
        match seen {
            Some(seen) => {
                seen.names.extend(entry.reference);
                seen.whole = seen.whole.or(entry.whole);
                // Two indexes can have the same image for this computer.
                for image in platforms {
                    if !seen.platforms.iter().any(|known| known.id == image.id) {
                        seen.platforms.push(image);
                    }
                }
            }
            None => selected.push(SelectedImage {
                image: entry.image,
                names: entry.reference.into_iter().collect(),
                platforms,
                whole: entry.whole,
            }),
        }
    }
    selected.sort_by_key(|found| Reverse(created(found.image)));
    Ok(selected)
}

use std::{
    collections::BTreeSet,
    io::{self, Write},
    time::SystemTime,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use clap::Args;

use crate::{
    image::config::duration_nanos,
    image::{Label, created, size_text},
    store::{Image, Store},
};

#[derive(Args)]
pub struct Options {
    /// Remove all unused images, including tagged images
    #[arg(short, long)]
    all: bool,
    /// Skip the confirmation prompt
    #[arg(short, long)]
    force: bool,
    /// Limit pruning by age or label (until=, label=, label!=)
    #[arg(long)]
    filter: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Filters<'a> {
    until: Option<DateTime<Utc>>,
    include_labels: Vec<Label<'a>>,
    exclude_labels: Vec<Label<'a>>,
}

impl<'a> Filters<'a> {
    pub(crate) fn parse(args: &'a [String]) -> Result<Self> {
        let mut filters = Self::default();
        for arg in args {
            let (name, value) = arg
                .split_once('=')
                .filter(|(_, value)| !value.is_empty())
                .with_context(|| format!("invalid prune filter {arg:?}"))?;
            match name {
                "until" => {
                    ensure!(
                        filters.until.is_none(),
                        "only one until filter is supported"
                    );
                    filters.until = Some(
                        parse_until(value)
                            .with_context(|| format!("invalid until filter {value:?}"))?,
                    );
                }
                "label" => filters.include_labels.push(Label::parse(value)?),
                "label!" => filters.exclude_labels.push(Label::parse(value)?),
                _ => bail!("invalid prune filter {name:?}"),
            }
        }
        Ok(filters)
    }

    pub(crate) fn matches_container(&self, record: &crate::containers::Container) -> bool {
        self.matches_record(record.created.as_deref(), &record.labels)
    }

    /// Matches a record by its RFC 3339 creation time and labels.
    pub(crate) fn matches_record(
        &self,
        created: Option<&str>,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        self.until.is_none_or(|until| {
            created
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|date| date < until)
        }) && self
            .include_labels
            .iter()
            .all(|label| label.matches_map(labels))
            && !self
                .exclude_labels
                .iter()
                .any(|label| label.matches_map(labels))
    }

    pub(crate) fn matches(&self, image: &Image) -> bool {
        self.until
            .is_none_or(|until| created(image).is_some_and(|date| date.to_utc() < until))
            && self.include_labels.iter().all(|label| label.matches(image))
            && !self.exclude_labels.iter().any(|label| label.matches(image))
    }
}

pub(crate) fn parse_until(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(date) = DateTime::parse_from_rfc3339(value) {
        return Some(date.to_utc());
    }
    if let Ok(date) = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(date.and_utc());
    }
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Some(date.and_hms_opt(0, 0, 0)?.and_utc());
    }
    if let Ok(seconds) = value.parse() {
        return DateTime::from_timestamp(seconds, 0);
    }
    let nanos = duration_nanos(value).ok()?;
    DateTime::<Utc>::from(SystemTime::now())
        .checked_sub_signed(TimeDelta::nanoseconds(i64::try_from(nanos).ok()?))
}

pub fn prune(store: &Store, options: Options) -> Result<()> {
    let filters = Filters::parse(&options.filter)?;
    let mut out = io::stdout().lock();
    if !options.force {
        let scope = if options.all {
            "all images without at least one container associated to them"
        } else {
            "all dangling images"
        };
        writeln!(out, "WARNING! This will remove {scope}.")?;
        write!(out, "Are you sure you want to continue? [y/N] ")?;
        out.flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("y") && !answer.trim().eq_ignore_ascii_case("yes") {
            return Ok(());
        }
    }

    let (untagged, removed, reclaimed) = prune_images(store, options.all, &filters)?;
    if !removed.is_empty() {
        writeln!(out, "Deleted Images:")?;
        for tag in untagged {
            writeln!(out, "untagged: {tag}")?;
        }
        for id in removed {
            writeln!(out, "deleted: {id}")?;
        }
        writeln!(out)?;
    }
    writeln!(out, "Total reclaimed space: {}", size_text(reclaimed, true))?;
    Ok(())
}

/// Removes unused images: dangling ones, or with `all` every image no
/// container uses, that the filters match. Returns the tags removed, the
/// image IDs removed and the bytes reclaimed.
pub(crate) fn prune_images(
    store: &Store,
    all: bool,
    filters: &Filters,
) -> Result<(Vec<String>, BTreeSet<String>, u64)> {
    let _lock = store.lock()?;
    let mut index = store.index()?;
    let used: BTreeSet<_> = store
        .container_records()?
        .into_iter()
        .map(|record| record.image_id)
        .collect();
    let wanted = |image: &Image| !used.contains(&image.id) && filters.matches(image);
    // A name keeps or loses all platforms of its image together.
    let mut kept: BTreeSet<&str> = BTreeSet::new();
    for (tag, id) in &index.tags {
        let whole = index.tagged(tag).map(|(_, whole)| index.images_of(whole));
        let image = index.images.get(id);
        let platforms = whole.unwrap_or_else(|| image.into_iter().collect());
        let unused = platforms.iter().all(|image| !used.contains(&image.id));
        if !(all && unused && image.is_some_and(wanted)) {
            kept.extend(platforms.iter().map(|image| image.id.as_str()));
        }
    }
    let named: BTreeSet<&str> = index
        .members()
        .into_iter()
        .chain(index.tags.values().map(String::as_str))
        .collect();
    let removed: BTreeSet<_> = index
        .images
        .values()
        .filter(|image| {
            let id = image.id.as_str();
            !kept.contains(id) && (named.contains(id) || wanted(image))
        })
        .map(|image| image.id.clone())
        .collect();

    let mut untagged = Vec::new();
    index.tags.retain(|tag, id| {
        if removed.contains(id) {
            untagged.push(tag.clone());
            false
        } else {
            true
        }
    });
    index.images.retain(|id, _| !removed.contains(id));
    let reclaimed = store.save_after_image_removal(&index)?;
    Ok((untagged, removed, reclaimed))
}

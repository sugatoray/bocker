//! `bocker search`: find repositories in Docker Hub or another registry.

use std::io::{self, Write};

use anyhow::{Result, bail, ensure};
use serde::Serialize;

use crate::{
    events::format::RowFormat,
    registry::{self, Found},
    store::Store,
};

const COLUMNS: &str = "{{.Name}}\t{{.Description}}\t{{.StarCount}}\t{{.IsOfficial}}";
const DESCRIPTION_WIDTH: usize = 45;

#[derive(clap::Args)]
pub struct Search {
    /// Maximum number of results, from 1 to 100
    #[arg(long, default_value_t = 25)]
    limit: u32,
    /// Filter results: stars=N or is-official=true|false
    #[arg(short, long)]
    filter: Vec<String>,
    /// Format output with a Go template, or table TEMPLATE for columns
    #[arg(long)]
    format: Option<String>,
    /// Show full descriptions
    #[arg(long)]
    no_trunc: bool,
    /// Allow plain HTTP for a loopback registry
    #[arg(long)]
    insecure_registry: bool,
    /// Search term, optionally prefixed by a registry host
    term: String,
}

#[derive(Default)]
struct Filters {
    stars: u64,
    official: Option<bool>,
}

impl Filters {
    fn parse(filters: &[String]) -> Result<Self> {
        let mut parsed = Self::default();
        for filter in filters {
            match filter.split_once('=') {
                Some(("stars", value)) if value.parse::<u64>().is_ok() => {
                    parsed.stars = value.parse()?;
                }
                Some(("is-official", value)) if value.parse::<bool>().is_ok() => {
                    parsed.official = Some(value.parse()?);
                }
                _ => bail!("invalid filter {filter:?}; use stars=N or is-official=true|false"),
            }
        }
        Ok(parsed)
    }

    fn keep(&self, found: &Found) -> bool {
        found.star_count >= self.stars
            && self
                .official
                .is_none_or(|official| official == found.is_official)
    }
}

/// Splits `host/term` into a registry and a query, as the Docker CLI does:
/// the prefix names a registry only when it looks like a host.
fn split_term(term: &str) -> (Option<&str>, &str) {
    match term.split_once('/') {
        Some((host, query)) if host.contains(['.', ':']) || host == "localhost" => {
            (Some(host), query)
        }
        _ => (None, term),
    }
}

fn ellipsis(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    description: String,
    is_automated: String,
    is_official: String,
    name: String,
    star_count: String,
}

fn row(found: &Found, truncate: bool, json: bool) -> Row {
    let description = found.description.replace(['\r', '\n'], " ");
    // As in Docker, only JSON spells the value out.
    let mark = |value: bool| match value {
        _ if json => value.to_string(),
        true => "[OK]".into(),
        false => String::new(),
    };
    Row {
        description: if truncate {
            ellipsis(&description, DESCRIPTION_WIDTH)
        } else {
            description
        },
        is_automated: mark(found.is_automated),
        is_official: mark(found.is_official),
        name: found.name.clone(),
        star_count: found.star_count.to_string(),
    }
}

pub fn search(store: &Store, options: Search) -> Result<()> {
    ensure!(
        (1..=100).contains(&options.limit),
        "limit {} is outside the range of [1, 100]",
        options.limit
    );
    let filters = Filters::parse(&options.filter)?;
    let format = options.format.as_deref().unwrap_or_default();
    let format = RowFormat::parse("search", format, COLUMNS)?;
    let (registry, query) = split_term(&options.term);
    ensure!(!query.is_empty(), "search term is empty");
    let results = registry::search(
        store,
        registry,
        options.insecure_registry,
        query,
        options.limit,
    )?;
    let header = Row {
        description: "DESCRIPTION".into(),
        is_automated: "AUTOMATED".into(),
        is_official: "OFFICIAL".into(),
        name: "NAME".into(),
        star_count: "STARS".into(),
    };
    let rows: Vec<_> = results
        .iter()
        .filter(|found| filters.keep(found))
        .map(|found| row(found, !options.no_trunc, format.is_json()))
        .collect();
    format.write(io::stdout().lock(), &header, &rows)?;
    io::stdout().flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_name_a_registry_only_with_a_host_prefix() {
        assert_eq!(split_term("alpine"), (None, "alpine"));
        assert_eq!(split_term("library/alpine"), (None, "library/alpine"));
        assert_eq!(
            split_term("registry.example.com/team"),
            (Some("registry.example.com"), "team")
        );
        assert_eq!(
            split_term("localhost:5000/team"),
            (Some("localhost:5000"), "team")
        );
        assert_eq!(split_term("localhost/team"), (Some("localhost"), "team"));
    }

    #[test]
    fn ellipsis_keeps_the_width_in_characters() {
        assert_eq!(ellipsis("short", 45), "short");
        assert_eq!(ellipsis("abcdef", 4), "abc…");
        assert_eq!(ellipsis("ééééé", 4), "ééé…");
    }
}

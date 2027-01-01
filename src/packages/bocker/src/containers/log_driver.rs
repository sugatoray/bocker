//! `--log-driver` and `--log-opt`: how much of a container's output is kept.
//! All drivers use the same files, which `execution/streams.rs` writes.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

const DEFAULT: &str = "json-file";
const MEGABYTE: u64 = 1_000_000;
/// Options of Docker's drivers that Bocker has no use for yet.
const OTHERS: [&str; 7] = [
    "env",
    "env-regex",
    "labels",
    "labels-regex",
    "max-buffer-size",
    "mode",
    "tag",
];

#[derive(clap::Args, Clone, Default)]
pub struct LogOptions {
    /// How to keep the output: json-file, local (at most 100 MB) or none
    #[arg(long, value_name = "DRIVER")]
    pub log_driver: Option<String>,
    /// Limit the output that is kept: max-size=SIZE and max-file=COUNT
    #[arg(long = "log-opt", value_name = "NAME=VALUE")]
    pub log_opts: Vec<String>,
}

/// Docker's `HostConfig.LogConfig`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct LogConfig {
    #[serde(rename = "Type")]
    driver: String,
    #[serde(rename = "Config")]
    options: BTreeMap<String, String>,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            driver: DEFAULT.into(),
            options: BTreeMap::new(),
        }
    }
}

/// What the files of the output may take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Limits {
    /// The size of a file, after which another one begins.
    pub size: Option<u64>,
    pub files: usize,
    /// Whether the output stays after a run. It always goes through a file,
    /// where `attach` reads it.
    pub keep: bool,
}

/// A size in Docker's decimal units: `10k` is 10000 bytes.
fn size(text: &str) -> Result<u64> {
    let lower = text.to_ascii_lowercase();
    let end = lower
        .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
        .unwrap_or(lower.len());
    let (number, unit) = lower.split_at(end);
    let unit = unit.trim_start();
    let factor: f64 = match unit.trim_end_matches('b').trim_end_matches('i') {
        "" if matches!(unit, "" | "b") => 1.0,
        "k" => 1e3,
        "m" => 1e6,
        "g" => 1e9,
        "t" => 1e12,
        _ => bail!("invalid max-size {text:?}: use a number with k, m or g"),
    };
    let bytes = number
        .parse::<f64>()
        .ok()
        .with_context(|| format!("invalid max-size {text:?}: use a number with k, m or g"))?
        * factor;
    ensure!(bytes >= 1.0, "max-size must be a positive number");
    Ok(bytes as u64)
}

fn files(text: &str) -> Result<usize> {
    let count = text
        .parse()
        .with_context(|| format!("invalid max-file {text:?}: use a whole number"))?;
    ensure!(count >= 1, "max-file cannot be less than 1");
    Ok(count)
}

impl LogOptions {
    pub(super) fn config(&self) -> Result<LogConfig> {
        let driver = self
            .log_driver
            .as_deref()
            .filter(|driver| !driver.is_empty())
            .unwrap_or(DEFAULT);
        ensure!(
            matches!(driver, "json-file" | "local" | "none"),
            "unsupported log driver {driver:?}: use json-file, local or none"
        );
        ensure!(
            driver != "none" || self.log_opts.is_empty(),
            "invalid logging opts for driver none"
        );
        let mut options = BTreeMap::new();
        for text in &self.log_opts {
            let (name, value) = text.split_once('=').unwrap_or((text, ""));
            ensure!(
                !OTHERS.contains(&name),
                "log opt '{name}' is not supported: use max-size, max-file or compress"
            );
            ensure!(
                matches!(name, "max-size" | "max-file" | "compress"),
                "unknown log opt '{name}' for {driver} log driver"
            );
            options.insert(name.to_owned(), value.to_owned());
        }
        let config = LogConfig {
            driver: driver.to_owned(),
            options,
        };
        let limits = config.read()?;
        // Bocker compresses nothing, so only Docker's rules for it matter.
        match config.options.get("compress").map(String::as_str) {
            None | Some("false") => {}
            Some("true") => ensure!(
                limits.size.is_some() && limits.files > 1,
                "compress cannot be true when max-file is less than 2 or max-size is not set"
            ),
            Some(other) => bail!("invalid compress {other:?}: use true or false"),
        }
        Ok(config)
    }
}

impl LogConfig {
    fn read(&self) -> Result<Limits> {
        let option = |name: &str| self.options.get(name);
        let (default_size, default_files) = match self.driver.as_str() {
            "local" => (Some(20 * MEGABYTE), 5),
            "none" => (Some(MEGABYTE), 2),
            _ => (None, 1),
        };
        let given = option("max-size").map(|text| size(text)).transpose()?;
        let count = option("max-file").map(|text| files(text)).transpose()?;
        Ok(Limits {
            size: given.or(default_size),
            files: count.unwrap_or(default_files),
            keep: self.driver != "none",
        })
    }

    /// The options were checked when the container was made.
    pub(super) fn limits(&self) -> Limits {
        self.read().unwrap_or(Limits {
            size: None,
            files: 1,
            keep: true,
        })
    }

    /// Fails as Docker does if the output is not kept.
    pub(crate) fn check_readable(&self) -> Result<()> {
        ensure!(
            self.driver != "none",
            "configured logging driver does not support reading"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_have_dockers_decimal_units() {
        for (text, bytes) in [
            ("100", 100),
            ("10k", 10_000),
            ("10KB", 10_000),
            ("1KiB", 1_000),
            ("1.5m", 1_500_000),
            ("2g", 2_000_000_000),
        ] {
            assert_eq!(size(text).unwrap(), bytes, "{text}");
        }
        for wrong in ["", "x", "-1", "0", "k", "1x", "1ib", "1.2.3"] {
            assert!(size(wrong).is_err(), "{wrong}");
        }
    }
}

//! `logs`: the stored output of a container.

use std::time::SystemTime;

use anyhow::{Context, Result};
use clap::Args;

use crate::{
    containers::logs::{LogQuery, limit, tail},
    events::parse_time,
    store::Store,
};

#[derive(Args)]
pub struct LogsOptions {
    /// Show a space before each line, where Docker has the details of its log
    /// driver
    #[arg(long)]
    details: bool,
    /// Stream new output until the container stops
    #[arg(short, long)]
    follow: bool,
    /// Show output since this time: a Unix timestamp, an RFC 3339 time, or a
    /// duration such as 10m
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    since: Option<String>,
    /// Show only this many of the last lines
    #[arg(
        short = 'n',
        long,
        value_name = "LINES",
        default_value = "all",
        allow_hyphen_values = true
    )]
    tail: String,
    /// Show the time of each line
    #[arg(short, long)]
    timestamps: bool,
    /// Show output until this time, in the same forms as --since
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    until: Option<String>,
    name: String,
}

impl LogsOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        let now = SystemTime::now();
        let time = |option: &str, text: Option<String>| {
            text.filter(|text| !text.is_empty())
                .map(|text| parse_time(&text, now))
                .transpose()
                .with_context(|| format!("--{option}"))
        };
        let query = LogQuery {
            follow: self.follow,
            tail: tail(&self.tail),
            since: limit(time("since", self.since)?),
            until: limit(time("until", self.until)?),
            timestamps: self.timestamps,
            details: self.details,
        };
        store.logs(&self.name, &query)
    }
}

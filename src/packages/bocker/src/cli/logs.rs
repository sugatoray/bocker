//! `logs`: the stored output of a container.

use anyhow::Result;
use clap::Args;

use crate::store::Store;

#[derive(Args)]
pub struct LogsOptions {
    /// Stream new output until the container stops
    #[arg(short, long)]
    follow: bool,
    name: String,
}

impl LogsOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        store.logs(&self.name, self.follow)
    }
}

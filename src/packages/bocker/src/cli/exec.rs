//! `exec`: a command in a running container.

use anyhow::Result;
use clap::Args;

use super::status_code;
use crate::store::Store;

#[derive(Args)]
pub struct ExecOptions {
    #[arg(short, long)]
    interactive: bool,
    #[arg(short, long)]
    tty: bool,
    /// Run as USER[:GROUP] within the container's ID mapping
    #[arg(short, long, value_name = "USER[:GROUP]")]
    user: Option<String>,
    name: String,
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

impl ExecOptions {
    pub fn execute(self, store: &Store) -> Result<i32> {
        Ok(status_code(store.exec(
            &self.name,
            &self.command,
            self.interactive,
            self.tty,
            self.user.as_deref(),
        )?))
    }
}

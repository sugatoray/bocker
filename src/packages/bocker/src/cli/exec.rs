//! `exec`: a command in a running container.

use std::path::PathBuf;

use anyhow::Result;
use clap::Args;

use crate::{
    containers::{self, ExecSession, ExecSpec},
    store::Store,
};

#[derive(Args)]
pub struct ExecOptions {
    /// Run the command in the background, and don't show its output
    #[arg(short, long)]
    detach: bool,
    /// Comma-separated keys for disconnecting from a terminal
    #[arg(long, default_value = containers::DEFAULT_DETACH_KEYS)]
    detach_keys: String,
    /// Set an environment variable, or pass on the caller's with only KEY
    #[arg(short, long, value_name = "KEY[=VALUE]")]
    env: Vec<String>,
    /// Read environment variables from a file, before explicit -e overrides
    #[arg(long = "env-file", value_name = "FILE")]
    env_files: Vec<PathBuf>,
    /// Pass input on to the command
    #[arg(short, long)]
    interactive: bool,
    /// Give the command every capability
    #[arg(long)]
    privileged: bool,
    /// Give the command a terminal
    #[arg(short, long)]
    tty: bool,
    /// Run as USER[:GROUP] within the container's ID mapping
    #[arg(short, long, value_name = "USER[:GROUP]")]
    user: Option<String>,
    /// Run the command in this directory of the container
    #[arg(short, long)]
    workdir: Option<String>,
    name: String,
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

impl ExecOptions {
    pub fn execute(self, store: &Store) -> Result<i32> {
        let detach = self.detach;
        let result = self.start(store);
        // In the background, Docker has no status of its own for a missing
        // program.
        if detach {
            result
        } else {
            containers::exit_status(result)
        }
    }

    fn start(self, store: &Store) -> Result<i32> {
        let keys = containers::detach_keys(&self.detach_keys)?;
        let spec = ExecSpec {
            args: self.command,
            tty: self.tty,
            user: self.user,
            env: containers::exec_variables(&self.env_files, &self.env)?,
            workdir: self.workdir,
            privileged: self.privileged,
        };
        if self.detach {
            store.exec_detached(&self.name, &spec)?;
            return Ok(0);
        }
        if self.tty && self.interactive {
            if !containers::has_terminal_input() {
                return Ok(1);
            }
            return Ok(match store.exec_session(&self.name, &spec, keys)? {
                ExecSession::Exited(code) => code,
                ExecSession::Detached => {
                    eprintln!("read escape sequence");
                    1
                }
            });
        }
        store.exec(&self.name, &spec, self.interactive)
    }
}

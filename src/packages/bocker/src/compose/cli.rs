//! The command line of `bocker compose`. Each command has its own module.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};

use super::{
    build, config, down, lifecycle::stop_or_restart, logs, project::load_project, ps, run, up,
};
use crate::store::Store;

#[derive(Args)]
pub struct Compose {
    /// Read the project from FILE; repeat it to merge later files over it
    #[arg(short, long, global = true)]
    pub(super) file: Vec<PathBuf>,
    #[arg(short = 'p', long, global = true)]
    pub(super) project_name: Option<String>,
    /// Read variables from FILE instead of the project's .env file
    #[arg(long = "env-file", value_name = "FILE", global = true)]
    pub(super) env_files: Vec<PathBuf>,
    /// Turn on the services of a profile, or of all of them with *
    #[arg(long = "profile", value_name = "NAME", global = true)]
    pub(super) profiles: Vec<String>,
    #[command(subcommand)]
    pub(super) command: Action,
}

#[derive(Subcommand)]
pub enum Action {
    /// Validate and print the project configuration
    Config,
    /// Build the images of the services, or of the ones you name
    Build(build::Options),
    /// Pull the project's service images
    Pull,
    /// Create and start the services, and show their output
    Up(up::Up),
    /// Run a one-off command in a new container of a service
    Run(Box<run::Run>),
    /// Run a command in a service's running container
    Exec(run::Exec),
    /// Stop the services without removing their containers
    Stop {
        #[command(flatten)]
        timeout: Timeout,
        services: Vec<String>,
    },
    /// Stop the services' containers and start them again
    Restart {
        #[command(flatten)]
        timeout: Timeout,
        services: Vec<String>,
    },
    /// Stop and remove the project's containers
    Down {
        #[arg(short = 'v', long)]
        volumes: bool,
    },
    /// List the project's containers
    Ps,
    /// Display service output
    Logs { services: Vec<String> },
}

#[derive(Args)]
pub struct Timeout {
    /// Seconds before SIGKILL. Use -1 for an indefinite wait
    #[arg(short = 't', long, allow_negative_numbers = true)]
    timeout: Option<i64>,
}

impl Action {
    /// Whether it is about the containers there are, whatever profiles they
    /// were started with.
    pub fn sees_all_services(&self) -> bool {
        matches!(
            self,
            Self::Down { .. } | Self::Ps | Self::Stop { .. } | Self::Restart { .. } | Self::Exec(_)
        )
    }
}

/// Runs the command on its project.
pub fn execute(store: &Store, options: Compose) -> Result<i32> {
    let loaded = load_project(&options)?;
    match options.command {
        Action::Config => config::run(loaded)?,
        Action::Build(options) => build::run(store, loaded, &options)?,
        Action::Pull => build::pull(store, &loaded)?,
        Action::Up(options) => return up::run(store, loaded, options),
        Action::Run(options) => return run::run(store, loaded, *options),
        Action::Exec(options) => return run::exec(store, &loaded, options),
        Action::Stop { timeout, services } => {
            stop_or_restart(store, &loaded, &services, timeout.timeout, false)?;
        }
        Action::Restart { timeout, services } => {
            stop_or_restart(store, &loaded, &services, timeout.timeout, true)?;
        }
        Action::Down { volumes } => down::run(store, &loaded, volumes)?,
        Action::Ps => ps::run(store, &loaded)?,
        Action::Logs { services } => logs::run(store, loaded, services)?,
    }
    Ok(0)
}

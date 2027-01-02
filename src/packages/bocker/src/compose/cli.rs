//! The command line of `bocker compose`. Each command has its own module.

use std::{path::PathBuf, sync::atomic::Ordering::Relaxed};

use anyhow::Result;
use clap::{Args, Subcommand, ValueEnum};

use super::{
    build, config, create, down, files,
    lifecycle::{self, stop_or_restart},
    logs,
    project::{find_project, load_project},
    ps, pull, report, rm, run, scale, stats, up, watch,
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
    /// Use DIRECTORY for relative paths instead of the folder of the first file
    #[arg(long, value_name = "DIRECTORY", global = true)]
    pub(super) project_directory: Option<PathBuf>,
    /// Say what the command would do without doing it
    #[arg(long, global = true)]
    dry_run: bool,
    /// How to show progress: auto, tty and plain print a line for each step,
    /// and quiet prints none
    #[arg(
        long,
        value_name = "TYPE",
        global = true,
        default_value = "auto",
        value_parser = ["auto", "tty", "plain", "quiet"],
        hide_possible_values = true
    )]
    progress: String,
    /// When to print colors
    #[arg(
        long,
        value_enum,
        value_name = "WHEN",
        global = true,
        default_value = "auto"
    )]
    ansi: Ansi,
    /// Accepted as in Docker. Bocker works on one service after the other
    #[arg(
        long = "parallel",
        value_name = "NUMBER",
        global = true,
        default_value_t = -1,
        allow_negative_numbers = true,
        value_parser = clap::value_parser!(i64).range(-1..),
        hide_default_value = true
    )]
    _parallel: i64,
    #[command(subcommand)]
    pub(super) command: Action,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Ansi {
    Never,
    Always,
    /// On a terminal
    Auto,
}

#[derive(Subcommand)]
pub enum Action {
    /// Validate and print the project configuration
    Config(Box<config::Config>),
    /// Build the images of the services, or of the ones you name
    Build(build::Options),
    /// Pull the project's service images
    Pull(pull::Pull),
    /// Create and start the services, and show their output
    Up(up::Up),
    /// Create the containers of the services without starting them
    Create(create::CreateServices),
    /// Change how many containers services have
    Scale(scale::Scale),
    /// Start the containers of the services, and of what they depend on
    Start(lifecycle::Start),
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
    /// Pause the running containers of the services
    Pause { services: Vec<String> },
    /// Let the paused containers of the services go on
    Unpause { services: Vec<String> },
    /// Send a signal to the containers of the services
    Kill(lifecycle::Kill),
    /// Remove the stopped containers of the services
    Rm(rm::Rm),
    /// Stop and remove the project's containers
    Down(down::Down),
    /// List the project's containers
    Ps(ps::Ps),
    /// Display service output
    Logs(logs::Logs),
    /// List the images of the project's containers
    Images(report::Images),
    /// List the projects that have containers
    Ls(report::Ls),
    /// Print where the ports of a service are published
    Port(report::Port),
    /// Show the running processes of the services
    Top { services: Vec<String> },
    /// Show live resource usage of the project's containers
    Stats(stats::Stats),
    /// Stream the events of the project's containers
    Events(report::Events),
    /// Show the version of Bocker Compose
    Version(report::Version),
    /// List the project's volumes
    Volumes(report::Volumes),
    /// Wait for the containers of services to stop
    Wait(report::Wait),
    /// Copy files between a service's container and the host
    Cp(files::Cp),
    /// Export the filesystem of a service's container as a tar archive
    Export(files::Export),
    /// Create an image from a service's container
    Commit(files::Commit),
    /// Connect to a service's running container
    Attach(files::Attach),
    /// Push the images that the project builds
    Push(files::Push),
    /// Copy files into the containers, or build or restart services, when
    /// files change
    Watch(watch::Watch),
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
            Self::Down(_)
                | Self::Start(_)
                | Self::Stop { .. }
                | Self::Restart { .. }
                | Self::Pause { .. }
                | Self::Unpause { .. }
                | Self::Kill(_)
                | Self::Rm(_)
                | Self::Exec(_)
        ) || self.reports()
    }

    /// Whether it only looks at the containers there are, so that the name of
    /// the project is enough.
    fn reports(&self) -> bool {
        matches!(
            self,
            Self::Ps(_)
                | Self::Logs(_)
                | Self::Images(_)
                | Self::Port(_)
                | Self::Top { .. }
                | Self::Stats(_)
                | Self::Events(_)
                | Self::Volumes(_)
                | Self::Wait(_)
                | Self::Cp(_)
                | Self::Export(_)
                | Self::Commit(_)
                | Self::Attach(_)
        )
    }

    /// Whether the settings of the services must fit together.
    pub fn checks_consistency(&self) -> bool {
        !matches!(self, Self::Config(config) if config.no_consistency)
    }
}

/// Runs the command on its project.
pub fn execute(store: &Store, options: Compose) -> Result<i32> {
    if options.progress == "quiet" {
        super::be_quiet();
    }
    super::DRY_RUN.store(options.dry_run, Relaxed);
    match options.command {
        Action::Ls(options) => return report::ls(store, &options).map(|()| 0),
        Action::Version(options) => {
            report::version(&options);
            return Ok(0);
        }
        Action::Stats(options) if options.all_projects => {
            return options.run(store, None).map(|()| 0);
        }
        Action::Config(ref config) => return config::run(store, &options, config).map(|()| 0),
        _ => {}
    }
    let loaded = if options.command.reports() {
        find_project(&options)?
    } else {
        load_project(&options)?
    };
    let ansi = options.ansi;
    match options.command {
        Action::Config(_) => unreachable!("it loads the project itself"),
        Action::Build(options) => build::run(store, loaded, &options)?,
        Action::Pull(options) => pull::run(store, loaded, &options)?,
        Action::Up(options) => return up::run(store, loaded, options),
        Action::Watch(options) => return watch::run(store, loaded, &options),
        Action::Create(options) => create::run(store, loaded, &options)?,
        Action::Scale(options) => scale::run(store, loaded, &options)?,
        Action::Start(options) => lifecycle::start(store, &loaded, &options)?,
        Action::Run(options) => return run::run(store, loaded, *options),
        Action::Exec(options) => return run::exec(store, &loaded, options),
        Action::Stop { timeout, services } => {
            stop_or_restart(store, &loaded, &services, timeout.timeout, false)?;
        }
        Action::Restart { timeout, services } => {
            stop_or_restart(store, &loaded, &services, timeout.timeout, true)?;
        }
        Action::Pause { services } => lifecycle::set_paused(store, &loaded, &services, true)?,
        Action::Unpause { services } => lifecycle::set_paused(store, &loaded, &services, false)?,
        Action::Kill(options) => lifecycle::kill(store, &loaded, &options)?,
        Action::Rm(options) => rm::run(store, &loaded, &options)?,
        Action::Down(options) => down::run(store, &loaded, &options)?,
        Action::Ps(options) => options.run(store, &loaded)?,
        Action::Logs(options) => options.run(store, &loaded, ansi)?,
        Action::Images(options) => report::images(store, &loaded, &options)?,
        Action::Port(options) => report::port(store, &loaded, &options)?,
        Action::Top { services } => report::top(store, &loaded, &services)?,
        Action::Stats(options) => options.run(store, Some(&loaded))?,
        Action::Events(options) => report::events(store, &loaded, &options)?,
        Action::Volumes(options) => report::volumes(store, &loaded, &options)?,
        Action::Wait(options) => return report::wait(store, &loaded, &options),
        Action::Cp(options) => files::cp(store, &loaded, options)?,
        Action::Export(options) => files::export(store, &loaded, options)?,
        Action::Commit(options) => files::commit(store, &loaded, options)?,
        Action::Attach(options) => return files::attach(store, &loaded, options),
        Action::Push(options) => files::push(store, loaded, options)?,
        Action::Ls(_) | Action::Version(_) => unreachable!("they need no project"),
    }
    Ok(0)
}

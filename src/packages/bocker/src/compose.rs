//! `bocker compose`. `cli.rs` has the command line, `project.rs` reads the
//! files into the types of `model.rs`, and `service.rs` turns a service into a
//! container. Each command has its own module.

mod attached;
mod build;
mod cli;
mod config;
mod dependencies;
mod dotenv;
mod down;
mod extensions;
mod interpolate;
mod lifecycle;
mod logs;
mod merge;
mod model;
mod profiles;
mod project;
mod ps;
mod resources;
mod run;
mod service;
mod settings;
mod up;
mod variables;

use anyhow::Result;

pub use cli::Compose;

use crate::store::Store;

/// Runs a Compose command and returns its exit status.
pub fn run(store: &Store, options: Compose) -> Result<i32> {
    match cli::execute(store, options) {
        // As in Docker, where 1 also says that the project itself failed.
        Err(error) if error.is::<dependencies::Failed>() => {
            eprintln!("bocker: {error:#}");
            Ok(1)
        }
        result => result,
    }
}

//! `bocker compose`. `cli.rs` has the command line, `project.rs` reads the
//! files into the types of `model.rs`, and `service.rs` turns a service into a
//! container. Each command has its own module.

mod attached;
mod build;
mod cli;
mod config;
mod create;
mod dependencies;
mod dotenv;
mod down;
mod extensions;
mod files;
mod include;
mod interpolate;
mod lifecycle;
mod logs;
mod members;
mod merge;
mod model;
mod owned;
mod profiles;
mod project;
mod ps;
mod pull;
mod report;
mod resources;
mod rm;
mod run;
mod service;
mod settings;
mod stats;
mod up;
mod variables;

use std::{
    fmt::Arguments,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

use anyhow::Result;

pub use cli::Compose;

use crate::store::Store;

static QUIET: AtomicBool = AtomicBool::new(false);

/// Says what the command does, unless it was asked to be quiet.
fn say(message: Arguments) {
    if !QUIET.load(Relaxed) {
        eprintln!("{message}");
    }
}

/// Leaves out what `say` says from now on.
fn be_quiet() {
    QUIET.store(true, Relaxed);
}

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

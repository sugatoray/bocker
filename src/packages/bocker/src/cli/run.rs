//! `create`, `run` and `workspace`: new containers.

use std::io::IsTerminal;

use anyhow::{Context, Result, ensure};
use clap::Args;

use super::status_code;
use crate::{
    containers::{self, Create, Workspace},
    registry,
    store::Store,
};

#[derive(Args)]
pub struct CreateOptions {
    /// Mount the container's root filesystem read-only
    #[arg(long)]
    read_only: bool,
    #[command(flatten)]
    create: Create,
}

impl CreateOptions {
    pub fn execute(mut self, store: &Store) -> Result<()> {
        self.create.runtime.read_only = self.read_only;
        prepare_image(store, &self.create)?;
        println!("{}", store.create(&self.create, None)?);
        Ok(())
    }
}

#[derive(Args)]
pub struct RunOptions {
    /// Remove the container when it exits
    #[arg(long, conflicts_with = "detach")]
    rm: bool,
    /// Run in the background and print the container's name
    #[arg(short, long)]
    detach: bool,
    /// Mount the container's root filesystem read-only
    #[arg(long)]
    read_only: bool,
    #[command(flatten)]
    client: ClientOptions,
    #[command(flatten)]
    create: Create,
}

impl RunOptions {
    pub fn execute(mut self, store: &Store) -> Result<i32> {
        self.create.runtime.read_only = self.read_only;
        ensure!(
            !(self.rm && self.create.restarts()),
            "conflicting options: --restart and --rm"
        );
        create_and_run(store, self.create, None, self.detach, self.rm, self.client)
    }
}

#[derive(Args)]
pub struct WorkspaceOptions {
    /// Mount the current directory read-only
    #[arg(long)]
    read_only: bool,
    /// Keep the container after it exits
    #[arg(long)]
    keep: bool,
    /// Don't give the container a terminal
    #[arg(long, conflicts_with = "tty")]
    no_tty: bool,
    #[command(flatten)]
    create: Create,
}

impl WorkspaceOptions {
    pub fn execute(mut self, store: &Store) -> Result<i32> {
        self.create.interactive = true;
        self.create.tty |=
            !self.no_tty && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        create_and_run(
            store,
            self.create,
            Some(Workspace {
                read_only: self.read_only,
            }),
            false,
            !self.keep,
            ClientOptions::default(),
        )
    }
}

#[derive(Args)]
struct ClientOptions {
    /// Comma-separated keys for disconnecting from a terminal
    #[arg(long, default_value = containers::DEFAULT_DETACH_KEYS)]
    detach_keys: String,
    /// Forward received signals to the workload
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    sig_proxy: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            detach_keys: containers::DEFAULT_DETACH_KEYS.to_owned(),
            sig_proxy: true,
        }
    }
}

fn create_and_run(
    store: &Store,
    create: Create,
    workspace: Option<Workspace>,
    detach: bool,
    rm: bool,
    client: ClientOptions,
) -> Result<i32> {
    prepare_image(store, &create)?;
    let record = store.create_record(&create, workspace)?;
    let name = record.name;
    if !detach {
        let client = containers::Client {
            detach_keys: client.detach_keys,
            sig_proxy: client.sig_proxy,
            auto_remove: rm,
        };
        return run_attached(store, &record.id, create.interactive, client);
    }
    let status = store.start(&record.id, true, create.interactive)?;
    if status.success() {
        println!("{name}");
    }
    Ok(status_code(status))
}

/// Starts a new container in the foreground, and with `auto_remove` removes
/// it after its end. Returns its exit status.
pub(crate) fn run_attached(
    store: &Store,
    id: &str,
    interactive: bool,
    client: containers::Client,
) -> Result<i32> {
    let result = match store.start_attached(id, interactive, &client) {
        // The workload keeps running and removes itself on exit.
        Ok(containers::Launched::Detached) => return Ok(0),
        result => result.map(containers::Launched::status),
    };
    if client.auto_remove {
        store
            .remove_container(id, false, true)
            .context("remove temporary container")?;
    }
    Ok(status_code(result?))
}

fn prepare_image(store: &Store, create: &Create) -> Result<()> {
    create.validate()?;
    registry::ensure_image(
        store,
        &create.image,
        create.pull,
        create.insecure_registry,
        create.platform.as_deref(),
    )
}

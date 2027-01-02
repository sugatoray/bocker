//! `create`, `run` and `workspace`: new containers.

use std::{
    fs::{self, File},
    io::{ErrorKind, IsTerminal, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;

use super::status_code;
use crate::{
    containers::{self, Container, Create, Failure, Workspace},
    registry,
    store::Store,
};

/// What only `run` and `create` have.
#[derive(Args, Default)]
struct NewOptions {
    /// Remove the container when it exits
    #[arg(long)]
    rm: bool,
    /// Write the container's ID to this new file
    #[arg(long, value_name = "FILE")]
    cidfile: Option<String>,
    /// Don't tell about a pulled image
    #[arg(short, long)]
    quiet: bool,
}

impl NewOptions {
    /// Checks what needs no store.
    fn validate(&self, create: &Create) -> Result<()> {
        ensure!(
            !(self.rm && create.restarts()),
            "conflicting options: --restart and --rm"
        );
        create.validate()
    }

    /// Makes the container, with its ID in the file that was asked for.
    fn create(
        &self,
        store: &Store,
        create: &mut Create,
        workspace: Option<Workspace>,
    ) -> Result<Container> {
        if let Some(name) = &create.name {
            containers::validate_name(name)?;
        }
        create.read_network().map_err(Failure::usage)?;
        self.validate(create).map_err(Failure::usage)?;
        // Before the image: a pull can take long.
        let file = self.cidfile.as_ref().filter(|path| !path.is_empty());
        let file = file.map(|path| IdFile::new(path.into())).transpose()?;
        registry::ensure_image(
            store,
            &create.image,
            create.pull,
            create.insecure_registry,
            create.platform.as_deref(),
            self.quiet,
        )?;
        let record = store.create_record(create, workspace)?;
        if let Some(file) = file {
            file.write(&record.id)?;
        }
        Ok(record)
    }
}

/// The file of `--cidfile`. It goes away if no container was made.
struct IdFile {
    path: PathBuf,
    file: File,
    written: bool,
}

impl IdFile {
    fn new(path: PathBuf) -> Result<Self> {
        let file = match File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(
                "container ID file found, make sure the other container isn't running or delete {}",
                path.display()
            ),
            file => {
                file.with_context(|| format!("create the container ID file {}", path.display()))?
            }
        };
        Ok(Self {
            path,
            file,
            written: false,
        })
    }

    fn write(mut self, id: &str) -> Result<()> {
        self.written = true;
        self.file
            .write_all(id.as_bytes())
            .with_context(|| format!("write the container ID file {}", self.path.display()))
    }
}

impl Drop for IdFile {
    fn drop(&mut self) {
        if !self.written {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Args)]
pub struct CreateOptions {
    /// Mount the container's root filesystem read-only
    #[arg(long)]
    read_only: bool,
    #[command(flatten)]
    new: NewOptions,
    #[command(flatten)]
    create: Create,
}

impl CreateOptions {
    pub fn execute(self, store: &Store) -> Result<i32> {
        containers::exit_status(self.make(store))
    }

    fn make(mut self, store: &Store) -> Result<i32> {
        self.create.runtime.read_only = self.read_only;
        self.create.connect();
        let record = self.new.create(store, &mut self.create, None)?;
        if self.new.rm {
            store.set_remove_on_exit(&record.key, &record.id)?;
        }
        println!("{}", record.id);
        Ok(0)
    }
}

#[derive(Args)]
pub struct RunOptions {
    /// Run in the background and print the container's ID
    #[arg(short, long)]
    detach: bool,
    /// Mount the container's root filesystem read-only
    #[arg(long)]
    read_only: bool,
    #[command(flatten)]
    client: ClientOptions,
    #[command(flatten)]
    new: NewOptions,
    #[command(flatten)]
    create: Create,
}

impl RunOptions {
    pub fn execute(self, store: &Store) -> Result<i32> {
        containers::exit_status(self.start(store))
    }

    fn start(mut self, store: &Store) -> Result<i32> {
        self.create.runtime.read_only = self.read_only;
        if self.detach && !self.create.attach.is_empty() {
            eprintln!("bocker: conflicting options: cannot specify both --attach and --detach");
            return Ok(1);
        }
        if self.create.tty
            && self.create.interactive
            && !self.detach
            && !containers::has_terminal_input()
        {
            return Ok(1);
        }
        let shown = if self.detach {
            containers::Shown::default()
        } else {
            self.create.connect()
        };
        let record = self.new.create(store, &mut self.create, None)?;
        let interactive = self.create.interactive;
        if self.detach {
            let status = store.start_detached(&record, interactive, self.new.rm)?;
            if status.success() {
                println!("{}", record.id);
            }
            return Ok(status_code(status));
        }
        let client = containers::Client {
            detach_keys: self.client.detach_keys,
            sig_proxy: self.client.sig_proxy,
            auto_remove: self.new.rm,
            shown,
        };
        run_attached(store, &record.id, interactive, client)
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
    pub fn execute(self, store: &Store) -> Result<i32> {
        containers::exit_status(self.start(store))
    }

    fn start(mut self, store: &Store) -> Result<i32> {
        self.create.interactive = true;
        self.create.tty |=
            !self.no_tty && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        let shown = self.create.connect();
        let new = NewOptions {
            rm: !self.keep,
            ..Default::default()
        };
        let workspace = Workspace {
            read_only: self.read_only,
        };
        let record = new.create(store, &mut self.create, Some(workspace))?;
        let client = containers::Client {
            auto_remove: new.rm,
            shown,
            ..Default::default()
        };
        run_attached(store, &record.id, true, client)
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

/// Connects to a running container. Returns its exit status, or 1 after the
/// detach keys.
pub(crate) fn attach(store: &Store, options: containers::Attach) -> Result<i32> {
    Ok(store.attach(options)?.unwrap_or_else(|| {
        eprintln!("read escape sequence");
        1
    }))
}

/// Starts a new container in the foreground, and with `auto_remove` removes
/// it after its end. Returns its exit status.
pub(crate) fn run_attached(
    store: &Store,
    id: &str,
    interactive: bool,
    client: containers::Client,
) -> Result<i32> {
    if client.auto_remove {
        // So that the container also goes when this client is gone before it.
        let record = store.resolve_container(id)?;
        store.set_remove_on_exit(&record.key, &record.id)?;
    }
    let result = match store.start_attached(id, interactive, &client) {
        // The workload keeps running and removes itself on exit.
        Ok(containers::Launched::Detached) => return Ok(0),
        result => result.map(containers::Launched::status),
    };
    if client.auto_remove {
        store
            .remove_exited(id)
            .context("remove temporary container")?;
    }
    Ok(status_code(result?))
}

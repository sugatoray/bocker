//! `bocker ui`: a browser interface for this computer's containers, served on
//! 127.0.0.1. Whoever can use Bocker can read the user's files through a
//! container, so every request must carry a key that only the page `bocker
//! ui` opened has. Design and threats: `meta/notes/bocker-ui/PROPOSAL.md`.
//!
//! Builds without the engine: on macOS and Windows the client serves the page
//! and asks the Engine API in the Bocker VM.

use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

mod api;
mod container_shell;
mod create;
mod diagnostics;
mod folders;
pub(crate) mod fonts;
mod server;
mod shell;
pub(crate) use shell::too_old;
mod terminal;
mod upstream;
mod usage;

use server::{Server, Session};
use upstream::Upstream;

#[derive(clap::Args)]
pub struct Options {
    /// Port on 127.0.0.1 (0 picks a free one)
    #[arg(long, env = "BOCKER_UI_PORT", default_value_t = 7070)]
    port: u16,
    /// Print the address instead of opening the browser
    #[arg(long)]
    no_open: bool,
    /// Print one line of JSON for a program instead, and don't open the browser
    #[arg(long)]
    json: bool,
    /// Stop when standard input closes, as it does when the program that started this ends
    #[arg(long)]
    exit_with_stdin: bool,
    /// Show the containers of the Engine API at unix:///PATH instead
    #[arg(long, value_name = "ADDRESS")]
    forward: Option<String>,
}

/// What a later `bocker ui` needs to ask this one for another page. Private
/// to the user, like the store.
#[derive(Serialize, Deserialize)]
struct Record {
    port: u16,
    key: String,
}

const RECORD: &str = "ui.json";

/// Bocker's data folder.
fn home() -> Result<PathBuf> {
    let machine = crate::machine::home()?;
    Ok(machine
        .parent()
        .context("Bocker's data folder")?
        .to_path_buf())
}

/// `BOCKER_HOST` sends commands to an agent, which the page can't ask for
/// containers. It may name the VM here, which the page shows anyway. For any
/// other, the page would list other containers than `bocker ps`, so refuse.
fn settle_host() -> Result<()> {
    let Some(host) = std::env::var_os("BOCKER_HOST") else {
        return Ok(());
    };
    let host = host.to_string_lossy();
    let here = host.is_empty()
        || match crate::machine::automatic() {
            Some(driver) => crate::machine::is_at(driver?, &host)?,
            None => false,
        };
    // `--forward` needs a Unix socket.
    let forward = if cfg!(unix) {
        ". To show another Engine API, use --forward unix:///PATH"
    } else {
        ""
    };
    ensure!(
        here,
        "bocker ui shows the containers of this computer, but BOCKER_HOST is set to {host:?}, which is another Bocker. Run `unset BOCKER_HOST`, or remove it from your shell's startup file, and try again{forward}"
    );
    // The commands that the page runs then find the VM as usual.
    // SAFETY: no other thread runs yet.
    unsafe { std::env::remove_var("BOCKER_HOST") };
    Ok(())
}

pub fn run(options: &Options) -> Result<i32> {
    if options.forward.is_none() {
        settle_host()?;
    }
    let upstream = Upstream::new(options.forward.as_deref())?;
    let home = home()?;
    crate::machine::create_private(&home).with_context(|| format!("create {}", home.display()))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("ui.lock"))?;
    // The lock says whether the server in the record still runs, so a key
    // never goes to another program that took its port.
    let first = fs2::FileExt::try_lock_exclusive(&lock).is_ok();
    if !first
        && let Some(record) = fs::read(home.join(RECORD))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
        && record.port == options.port
    {
        let code = server::another_code(record.port, &record.key)
            .context("ask the running bocker ui for a new page")?;
        return announce(&home, record.port, &code, options, true).map(|()| 0);
    }
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)) {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => bail!(
            "port {} is in use; choose another with --port or BOCKER_UI_PORT",
            options.port
        ),
        Err(error) => {
            return Err(error).with_context(|| format!("listen on 127.0.0.1:{}", options.port));
        }
    };
    let port = listener.local_addr()?.port();
    let session = Session::new()?;
    if first {
        let record = Record {
            port,
            key: session.key().to_owned(),
        };
        write_private(&home, RECORD, &serde_json::to_vec(&record)?)?;
    }
    let code = session.code()?;
    announce(&home, port, &code, options, false)?;
    if options.exit_with_stdin {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            // The VM and its containers go on; an open shell ends with its
            // connection.
            std::process::exit(0);
        });
    }
    let terminal = terminal::Terminal::new(&home)?;
    Server::new(port, session, upstream, terminal).run(&listener);
    drop(lock);
    Ok(0)
}

/// Prints the page's address and opens it. The address has a one-time code,
/// so the browser gets it from a private file: other users can read a
/// command line.
///
/// `reused` says that another `bocker ui` serves the page and this one ends.
fn announce(home: &Path, port: u16, code: &str, options: &Options, reused: bool) -> Result<()> {
    let address = format!("http://127.0.0.1:{port}/#{code}");
    let mut out = std::io::stdout();
    if options.json {
        // Programs read this line: add fields, but don't change these.
        writeln!(
            out,
            "{}",
            serde_json::json!({ "url": address, "reused": reused })
        )?;
        return Ok(out.flush()?);
    }
    writeln!(
        out,
        "bocker: the browser interface is at {address}\nbocker: this address works once, for five minutes; run `bocker ui` again for another"
    )?;
    out.flush()?;
    if options.no_open {
        return Ok(());
    }
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\"><title>Bocker</title><meta http-equiv=\"refresh\" content=\"0; url={address}\"><a href=\"{address}\">Open Bocker</a>\n"
    );
    let file = write_private(home, "ui-open.html", page.as_bytes())?;
    if let Err(error) = open(&file) {
        eprintln!("bocker: can't open the browser ({error}); open the address above");
    }
    Ok(())
}

/// Writes a file only this user can read.
fn write_private(directory: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    // tempfile creates it with mode 0600.
    let mut file = tempfile::Builder::new()
        .prefix(&format!(".{name}."))
        .tempfile_in(directory)?;
    file.write_all(bytes)?;
    let path = directory.join(name);
    file.persist(&path)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

fn open(file: &Path) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/open")
    } else if cfg!(windows) {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    let mut child = command
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // xdg-open can stay as long as the browser it starts.
    std::thread::spawn(move || child.wait());
    Ok(())
}

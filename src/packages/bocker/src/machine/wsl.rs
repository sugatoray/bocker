//! The Windows driver: WSL2. The guest's root filesystem is imported once as
//! the distribution `bocker`. Each command runs the guest's `wsl-agent`
//! through wsl.exe, which sets up cgroups if WSL restarted and serves the
//! command on its standard input and output (`bocker guest-agent --stdio`).

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use super::{Driver, fetch, home};
use crate::bridge::client::{self, Address};

/// The distribution Bocker imports.
pub const DISTRO: &str = "bocker";
/// Runs one command's agent on standard input and output (root; drops to bocker).
pub const AGENT: &str = "/usr/local/lib/bocker-guest/wsl-agent";
/// Sets up what WSL's own /init doesn't (root).
pub const SETUP: &str = "/usr/local/lib/bocker-guest/wsl-setup";
/// Relays one connection to a guest service (`wsl-relay PORT SHARES`).
pub const RELAY: &str = "/usr/local/lib/bocker-guest/wsl-relay";

/// `BOCKER_WSL_PATH`, else `wsl.exe` on `PATH` or in System32.
pub fn program() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("BOCKER_WSL_PATH") {
        return Ok(PathBuf::from(path));
    }
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|dir| dir.join("wsl.exe"));
    let system = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("wsl.exe"));
    on_path.chain(system).find(|path| path.is_file()).context(
        "wsl.exe not found; turn on WSL (wsl --install, as an administrator) and try again, or set BOCKER_WSL_PATH",
    )
}

/// wsl.exe writes its own messages and lists in UTF-16LE; commands in the
/// distribution write UTF-8.
fn decode(bytes: &[u8]) -> String {
    if bytes.len() >= 2
        && bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count() * 2 >= bytes.len() / 2
    {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn wsl(args: &[&str]) -> Result<Output> {
    let program = program()?;
    Command::new(&program)
        .args(args)
        .output()
        .with_context(|| format!("run {}", program.display()))
}

fn checked(args: &[&str], what: &str) -> Result<()> {
    let output = wsl(args)?;
    ensure!(
        output.status.success(),
        "{what} failed: {}",
        decode(&output.stderr).trim()
    );
    Ok(())
}

fn list(running: bool) -> Result<Vec<String>> {
    let args: &[&str] = if running {
        &["--list", "--running", "--quiet"]
    } else {
        &["--list", "--quiet"]
    };
    let output = wsl(args)?;
    // With no distributions at all, wsl.exe exits non-zero and says so.
    if !output.status.success() {
        return Ok(Vec::new());
    }
    Ok(decode(&output.stdout)
        .lines()
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect())
}

fn exists() -> Result<bool> {
    Ok(list(false)?.iter().any(|name| name == DISTRO))
}

fn running() -> Result<bool> {
    Ok(list(true)?.iter().any(|name| name == DISTRO))
}

pub fn start(cpus: Option<u32>, memory: Option<u64>, disk: Option<u64>) -> Result<()> {
    if cpus.is_some() || memory.is_some() || disk.is_some() {
        bail!(
            "WSL sets CPUs, memory and disk size for all its distributions in %UserProfile%\\.wslconfig; leave out --cpus, --memory and --disk-size"
        );
    }
    program()?;
    let _lock = super::start_lock(&home()?)?;
    boot()?;
    println!("Bocker VM is running");
    Ok(())
}

/// Imports the distribution if it isn't there, sets it up, and waits until
/// a command runs.
fn boot() -> Result<()> {
    if !exists()? {
        let images = fetch(Driver::Wsl, false)?;
        let directory = home()?.join("wsl");
        super::create_private(&directory)?;
        checked(
            &[
                "--import",
                DISTRO,
                &directory.to_string_lossy(),
                &images.join("rootfs.tar.gz").to_string_lossy(),
                "--version",
                "2",
            ],
            "importing the bocker WSL distribution",
        )?;
    }
    checked(
        &["-d", DISTRO, "-u", "root", "--", SETUP],
        "setting up the bocker WSL distribution",
    )?;
    let address = Address::Wsl {
        distro: DISTRO.to_owned(),
    };
    ensure!(
        client::answers(&address, Duration::from_secs(60)),
        "the bocker WSL distribution doesn't run Bocker commands; try `wsl -d bocker -u root -- {AGENT}` to see why"
    );
    Ok(())
}

/// The distribution, imported first if it isn't there. WSL starts it on the
/// first command, and `wsl-agent` sets it up each time, so nothing else is
/// needed here.
pub fn ensure() -> Result<super::Target> {
    let directory = home()?;
    let _lock = super::start_lock(&directory)?;
    if !exists()? {
        eprintln!("Starting the Bocker VM...");
        boot()?;
    }
    Ok(super::Target {
        host: format!("wsl://{DISTRO}"),
        shares: shares(),
    })
}

/// The guest service on `port` (2375 the Engine API, 2376 BuildKit), with
/// the distribution imported first if it isn't there. Each connection runs
/// the guest's relay through wsl.exe, so no socket crosses the WSL boundary.
pub fn forward(port: u32) -> Result<Address> {
    ensure()?;
    Ok(relayed(port))
}

fn relayed(port: u32) -> Address {
    Address::WslService {
        distro: DISTRO.to_owned(),
        port,
    }
}

/// `forward`, or nothing while the distribution isn't running.
pub fn service(port: u32) -> Result<Option<Address>> {
    Ok(running()?.then(|| relayed(port)))
}

/// The agent, or nothing while the distribution isn't running.
pub fn running_agent() -> Result<Option<Address>> {
    Ok(running()?.then(|| Address::Wsl {
        distro: DISTRO.to_owned(),
    }))
}

/// Each Windows drive, where WSL mounts it.
pub fn shares() -> Option<String> {
    drive_shares(&present_drives())
}

/// The drive letters this Windows system has.
fn present_drives() -> Vec<char> {
    if !cfg!(windows) {
        return Vec::new();
    }
    ('A'..='Z')
        .filter(|letter| std::path::Path::new(&format!("{letter}:\\")).exists())
        .collect()
}

/// WSL shows drive `C:` at `/mnt/c`: `C:\=/mnt/c;D:\=/mnt/d`.
fn drive_shares(drives: &[char]) -> Option<String> {
    if drives.is_empty() {
        return None;
    }
    Some(
        drives
            .iter()
            .map(|letter| format!("{letter}:\\=/mnt/{}", letter.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

pub fn stop() -> Result<()> {
    if !running()? {
        println!("Bocker VM is not running");
        return Ok(());
    }
    checked(
        &["--terminate", DISTRO],
        "stopping the bocker WSL distribution",
    )?;
    println!("Bocker VM stopped");
    Ok(())
}

pub fn current() -> Result<super::Status> {
    let state = if !exists()? {
        "not created"
    } else if running()? {
        "running"
    } else {
        "stopped"
    };
    Ok(super::Status {
        state,
        settings: None,
        ports: Vec::new(),
    })
}

pub fn status() -> Result<()> {
    let state = current()?.state;
    println!("State: {state}\nDriver: wsl\nDistribution: {DISTRO}\nAgent: wsl://{DISTRO}");
    Ok(())
}

pub fn remove(force: bool) -> Result<()> {
    if running()? {
        if !force {
            bail!("the Bocker VM is running; stop it first (bocker machine stop) or use --force");
        }
        stop()?;
    }
    if exists()? {
        checked(
            &["--unregister", DISTRO],
            "removing the bocker WSL distribution",
        )?;
    }
    let directory = home()?;
    let _ = std::fs::remove_dir_all(directory.join("wsl"));
    println!(
        "Bocker VM removed; the downloaded VM image stays in {}",
        directory.join("guest").display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_drive_is_shared_where_wsl_mounts_it() {
        assert_eq!(drive_shares(&[]), None);
        assert_eq!(
            drive_shares(&['C', 'D']).as_deref(),
            Some("C:\\=/mnt/c;D:\\=/mnt/d")
        );
    }

    #[test]
    fn lists_from_wsl_exe_are_utf16() {
        let utf16: Vec<u8> = "bocker\r\nUbuntu\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode(&utf16), "bocker\r\nUbuntu\r\n");
        assert_eq!(decode(b"plain"), "plain");
    }
}

//! Optional HTTPS for the local registry, without a certificate from
//! elsewhere: `bocker registry https` makes one for this computer alone, and
//! adds it to the trusted ones after the user agrees.
//!
//! It runs where the browsers are. On macOS and Windows the registry runs in
//! the VM, which gets a copy of the certificate when it serves.

mod certificate;
mod trust;

use std::{
    io::{self, BufRead, IsTerminal, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;

pub use certificate::Local;

use crate::machine::{self, Driver};

/// Replace a certificate that has fewer days left.
const RENEW_DAYS: i64 = 30;
const SETUP: &str = "bocker registry https setup";

#[derive(Subcommand)]
pub enum Action {
    /// Make a certificate for this computer, and trust it after you agree
    Setup {
        /// Trust the certificate without asking
        #[arg(long)]
        yes: bool,
        /// Make the certificate, and leave the trusted ones as they are
        #[arg(long, conflicts_with = "yes")]
        no_trust: bool,
    },
    /// Show the certificate, and what on this computer trusts it
    Status,
    /// Stop trusting the certificate, and delete it
    Remove,
    /// Keep the certificate that the Bocker outside the VM sends
    #[command(hide = true)]
    InternalInstall,
    /// Delete the copy of the certificate in the VM
    #[command(hide = true)]
    InternalRemove,
}

/// Whether `args` are about the certificate itself, which stays on this side
/// of the VM. The `internal-` ones are this side's own requests to the guest.
pub fn is_local(args: &[String]) -> bool {
    matches!(args, [registry, https, rest @ ..]
        if registry == "registry" && https == "https"
            && !rest.first().is_some_and(|action| action.starts_with("internal-")))
}

pub fn run(action: &Action) -> Result<()> {
    let folder = folder()?;
    match action {
        Action::Setup { yes, no_trust } => setup(&folder, *yes, *no_trust),
        Action::Status => status(&folder),
        Action::Remove => remove(&folder),
        Action::InternalInstall => {
            let mut bundle = String::new();
            io::stdin().read_to_string(&mut bundle)?;
            Local::install(&folder, &bundle)
        }
        Action::InternalRemove => Local::delete(&folder),
    }
}

/// `https` in the registry's folder, also where there is no engine.
fn folder() -> Result<PathBuf> {
    #[cfg(engine)]
    let data = crate::store::Store::open()?.root;
    #[cfg(not(engine))]
    let data = machine::home()?
        .parent()
        .context("Bocker's data folder")?
        .to_path_buf();
    Ok(data.join("registry").join("https"))
}

/// The certificate to serve with.
pub fn load() -> Result<Local> {
    let local = Local::load(&folder()?)?.with_context(|| {
        format!("there is no certificate for HTTPS yet; make one with `{SETUP}`")
    })?;
    ensure!(
        local.days_left() > 0,
        "the certificate for HTTPS has expired; replace it with `{SETUP}`"
    );
    Ok(local)
}

/// What signed the certificate, for Bocker's own connections to the local
/// registry.
pub fn authority() -> Option<ureq::tls::Certificate<'static>> {
    let local = Local::load(&folder().ok()?).ok()??;
    let certificate = ureq::tls::Certificate::from_pem(local.authority.as_bytes()).ok()?;
    Some(certificate.to_owned())
}

fn setup(folder: &std::path::Path, yes: bool, no_trust: bool) -> Result<()> {
    let existing = Local::load(folder)?;
    let local = match existing {
        Some(local) if local.days_left() > RENEW_DAYS => {
            println!(
                "Your certificate is valid for {} more days.",
                local.days_left()
            );
            local
        }
        old => {
            if let Some(old) = old {
                println!("Your certificate expires soon or has expired, so Bocker replaces it.");
                trust::remove(&old)?;
            }
            let local = Local::create(folder)?;
            println!(
                "Made a certificate for localhost, 127.0.0.1 and ::1, valid for {} days.\n\
                 Bocker used a new signing key for it once and did not keep it, so nobody can \
                 sign another certificate with it.",
                local.days_left()
            );
            local
        }
    };
    let places = trust::places();
    let missing: Vec<_> = places
        .iter()
        .filter(|place| !place.trusts(&local))
        .collect();
    if missing.is_empty() {
        println!("This computer trusts it already.");
    } else if no_trust {
        println!("Bocker trusts it. Your browser shows a warning until you run `{SETUP}`.");
    } else {
        println!("\nBrowsers show a warning until this computer trusts it. Bocker can add it to:");
        for place in &missing {
            println!("  - {place}{}", place.asks());
        }
        println!("`bocker registry https remove` undoes this.");
        if yes || agreed()? {
            trust::add(&local, &missing)?;
            println!("This computer trusts it now. Restart browsers that are open.");
        }
    }
    println!("\nStart the registry with `bocker registry serve --https`.");
    Ok(())
}

fn agreed() -> Result<bool> {
    if !io::stdin().is_terminal() {
        println!("Nothing changed, because nobody can answer here. Add --yes to agree.");
        return Ok(false);
    }
    print!("Trust this certificate? [y/N] ");
    io::stdout().flush()?;
    let yes = is_yes(io::stdin().lock())?;
    if !yes {
        println!("Nothing changed.");
    }
    Ok(yes)
}

fn is_yes(mut input: impl BufRead) -> Result<bool> {
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn status(folder: &std::path::Path) -> Result<()> {
    let Some(local) = Local::load(folder)? else {
        println!("There is no certificate for HTTPS. Make one with `{SETUP}`.");
        return Ok(());
    };
    match local.days_left() {
        days if days > 0 => println!("Certificate: valid for {days} more days"),
        _ => println!("Certificate: expired; replace it with `{SETUP}`"),
    }
    println!("Names: localhost, 127.0.0.1, ::1");
    println!("File to trust: {}", local.authority_path().display());
    for place in trust::places() {
        let state = if place.trusts(&local) {
            "trusted"
        } else {
            "not trusted"
        };
        println!("{state}: {place}");
    }
    Ok(())
}

fn remove(folder: &std::path::Path) -> Result<()> {
    forget_in_guest()?;
    if let Some(local) = Local::load(folder)? {
        trust::remove(&local)?;
    }
    Local::delete(folder)?;
    println!("This computer has no certificate from Bocker any more.");
    Ok(())
}

/// Sends the certificate to the guest before `registry serve --https` runs
/// there. Each time, because a new VM has none.
pub fn prepare(args: &[String]) -> Result<()> {
    let serves = matches!(args, [registry, serve, rest @ ..]
        if registry == "registry" && serve == "serve" && rest.iter().any(|arg| arg == "--https"));
    if serves {
        in_guest("internal-install", &load()?.bundle()?)?;
    }
    Ok(())
}

fn forget_in_guest() -> Result<()> {
    if std::env::var_os("BOCKER_HOST").is_none() {
        let Some(driver) = machine::automatic().transpose()? else {
            return Ok(());
        };
        // Without a VM there is no copy, and no reason to make a VM.
        if machine::current(driver)?.state == "not created" {
            return Ok(());
        }
    }
    match in_guest("internal-remove", "") {
        // That Bocker never had one.
        Err(error) if error.is::<TooOld>() => Ok(()),
        done => done,
    }
}

/// The guest's Bocker is from before `registry https`.
#[derive(Debug)]
struct TooOld(Option<Driver>);

impl std::error::Error for TooOld {}

impl std::fmt::Display for TooOld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lack = "can't serve the registry over HTTPS";
        match self.0 {
            Some(driver) => f.write_str(&crate::desktop::ui::too_old(driver, lack)),
            None => write!(
                f,
                "the Bocker at BOCKER_HOST is older than this one and {lack}"
            ),
        }
    }
}

/// Runs this program again, which sends the command to the guest.
fn in_guest(action: &str, input: &str) -> Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .args(["registry", "https", action])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    // A command that refuses may end before it reads this.
    let _ = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output()?;
    if output.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    if error.contains("unrecognized subcommand") {
        let driver = match std::env::var_os("BOCKER_HOST") {
            Some(_) => None,
            None => machine::automatic().transpose()?,
        };
        return Err(TooOld(driver).into());
    }
    let error = error.trim();
    bail!("{}", error.strip_prefix("bocker: ").unwrap_or(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_yes_agrees() {
        for (answer, agrees) in [
            ("y\n", true),
            ("YES\r\n", true),
            ("\n", false),
            ("", false),
            ("n\n", false),
            ("yesterday\n", false),
        ] {
            assert_eq!(is_yes(answer.as_bytes()).unwrap(), agrees, "{answer:?}");
        }
    }
}

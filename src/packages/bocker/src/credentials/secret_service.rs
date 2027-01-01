//! The Secret Service of a Linux desktop (GNOME Keyring, KWallet, KeePassXC),
//! through libsecret's `secret-tool`. Bocker is linked statically, so it can't
//! load libsecret itself.

use std::io::{self, Write};
use std::process::{Command, Output, Stdio};

use super::Problem;

const PROGRAM: &str = "secret-tool";

fn run(action: &[&str], registry: &str, input: &str) -> Result<Output, Problem> {
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => Problem::Unavailable(format!(
            "{PROGRAM} isn't installed (package libsecret-tools or libsecret)"
        )),
        _ => Problem::Failed(format!("{PROGRAM}: {error}")),
    };
    let mut child = Command::new(PROGRAM)
        .args(action)
        .args(["service", "bocker", "registry", registry])
        // `problem` reads its messages.
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    // The secret goes in here, because other users can read arguments. A
    // program that stops early says why itself.
    let written = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().map_err(failed)?;
    if output.status.success() {
        written.map_err(failed)?;
    }
    Ok(output)
}

/// The problem that a failed `secret-tool` reports, or nothing when it only
/// found no entry.
fn problem(stderr: &[u8]) -> Option<Problem> {
    let message = String::from_utf8_lossy(stderr).trim().to_owned();
    if message.is_empty() {
        return None;
    }
    // No session bus, no service on it, or no keyring that could be opened
    // without a desktop.
    let absent = [
        "D-Bus",
        "Could not connect",
        "was not provided by any .service files",
        "Object does not exist at path",
    ];
    Some(if absent.iter().any(|part| message.contains(part)) {
        Problem::Unavailable(message)
    } else {
        Problem::Failed(message)
    })
}

pub fn save(registry: &str, login: &str) -> Result<(), Problem> {
    let label = format!("--label=Bocker login for {registry}");
    let output = run(&["store", &label], registry, login)?;
    if output.status.success() {
        return Ok(());
    }
    Err(problem(&output.stderr)
        .unwrap_or_else(|| Problem::Failed(format!("{PROGRAM} didn't save the login"))))
}

pub fn load(registry: &str) -> Result<Option<String>, Problem> {
    let output = run(&["lookup"], registry, "")?;
    if output.status.success() {
        return String::from_utf8(output.stdout)
            .map(Some)
            .map_err(|_| Problem::Failed(format!("{PROGRAM} gave a login that isn't text")));
    }
    problem(&output.stderr).map_or(Ok(None), Err)
}

pub fn forget(registry: &str) -> Result<(), Problem> {
    let output = run(&["clear"], registry, "")?;
    if output.status.success() {
        return Ok(());
    }
    problem(&output.stderr).map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_an_absent_service_from_one_that_refuses() {
        assert_eq!(problem(b"\n"), None);
        for absent in [
            "secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY",
            "secret-tool: Could not connect: No such file or directory",
            "secret-tool: The name org.freedesktop.secrets was not provided by any .service files",
            "secret-tool: Object does not exist at path “/org/freedesktop/secrets/collection/login”",
        ] {
            assert!(
                matches!(problem(absent.as_bytes()), Some(Problem::Unavailable(_))),
                "{absent}"
            );
        }
        let locked = b"secret-tool: Cannot create an item in a locked collection";
        assert!(matches!(problem(locked), Some(Problem::Failed(_))));
    }
}

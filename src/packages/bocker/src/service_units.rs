//! `bocker system service --install` and `--uninstall`: systemd user units
//! that start the Engine API on demand. `bocker.socket` listens on the
//! default socket (`%t/bocker/docker.sock`, `%t` being `XDG_RUNTIME_DIR`),
//! and the first connection starts `bocker.service`, which serves on the
//! socket systemd passes and exits after `--idle-timeout` (10 minutes by
//! default) with no open connection. Design: docs/design/engine-api.md.

use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SOCKET: &str = "bocker.socket";
const SERVICE: &str = "bocker.service";
const DEFAULT_IDLE: &str = "10m";
/// Settings the service needs from the installing shell, if set there.
const CARRIED: [&str; 4] = [
    "BOCKER_HOME",
    "BOCKER_BUILDKIT_PACKAGE",
    "BOCKER_BUILDKITD",
    "BOCKER_ROOTLESSKIT",
];

fn unit_dir() -> Result<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("set XDG_CONFIG_HOME or HOME")?;
    Ok(config.join("systemd/user"))
}

/// A word for an `ExecStart=` or `Environment=` line, quoted when needed.
fn quoted(word: &str) -> String {
    if word
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\\')
    {
        format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        word.to_string()
    }
}

fn systemctl(args: &[&str]) -> Result<()> {
    let output = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("run systemctl")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

pub fn install(host: Option<&str>, idle: Option<&str>) -> Result<i32> {
    ensure!(
        host.is_none(),
        "--install serves the default socket; leave out -H"
    );
    let idle = idle.unwrap_or(DEFAULT_IDLE);
    crate::engine_api::idle_timeout(idle)?;
    let exe = std::env::current_exe().context("find the bocker executable")?;
    let exe = exe.to_str().context("the bocker path is not UTF-8")?;
    let environment: String = CARRIED
        .iter()
        .filter_map(|name| {
            let value = std::env::var(name).ok()?;
            Some(format!(
                "Environment={}\n",
                quoted(&format!("{name}={value}"))
            ))
        })
        .collect();
    let socket = "[Unit]\n\
         Description=Bocker Docker Engine API socket\n\
         \n\
         [Socket]\n\
         ListenStream=%t/bocker/docker.sock\n\
         SocketMode=0600\n\
         DirectoryMode=0700\n\
         \n\
         [Install]\n\
         WantedBy=sockets.target\n"
        .to_string();
    let service = format!(
        "[Unit]\n\
         Description=Bocker Docker Engine API, started on demand\n\
         Requires={SOCKET}\n\
         After={SOCKET}\n\
         \n\
         [Service]\n\
         ExecStart={} system service --idle-timeout {idle}\n\
         {environment}",
        quoted(exe)
    );
    let dir = unit_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    for (name, text) in [(SOCKET, socket), (SERVICE, service)] {
        let path = dir.join(name);
        fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    }
    println!("Wrote {} and {SERVICE}", dir.join(SOCKET).display());
    if let Err(error) =
        systemctl(&["daemon-reload"]).and_then(|()| systemctl(&["enable", "--now", SOCKET]))
    {
        bail!(
            "{error:#}\nWrote the units, but systemctl --user failed. Once systemd runs for you: \
             systemctl --user daemon-reload && systemctl --user enable --now {SOCKET}"
        );
    }
    let socket = crate::engine_api::socket_path(None, &crate::store::Store::open()?)?;
    println!(
        "Enabled {SOCKET}: Docker clients on unix://{} start Bocker on demand, and it exits after {idle} with no connections.",
        socket.display()
    );
    Ok(0)
}

pub fn uninstall() -> Result<i32> {
    let dir = unit_dir()?;
    let paths = [dir.join(SOCKET), dir.join(SERVICE)];
    if !paths.iter().any(|path| path.exists()) {
        println!("Bocker's systemd user units are not installed");
        return Ok(0);
    }
    // Without a working systemctl the files still go.
    let stopped = systemctl(&["disable", "--now", SOCKET, SERVICE]);
    for path in &paths {
        if path.exists() {
            fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
        }
    }
    let _ = systemctl(&["daemon-reload"]);
    println!("Removed Bocker's systemd user units from {}", dir.display());
    if let Err(error) = stopped {
        eprintln!("bocker: note: systemctl --user disable failed: {error:#}");
    }
    Ok(0)
}

//! `bocker system service --install` and `--uninstall`: systemd user units
//! that start the Engine API on demand. `bocker.socket` listens on the
//! default socket (`%t/bocker/docker.sock`, `%t` being `XDG_RUNTIME_DIR`),
//! and the first connection starts `bocker.service`, which serves on the
//! socket systemd passes and exits after `--idle-timeout` (10 minutes by
//! default) with no open connection. With BuildKit installed it also
//! writes `bocker-buildkit.socket` on BuildKit's socket and
//! `bocker-buildkit.service` (`bocker buildkit serve`), and registers the
//! buildx builder, so `docker build` starts BuildKit on demand too.
//! Design: docs/design/engine-api.md and docs/design/buildkit.md.

use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SOCKET: &str = "bocker.socket";
const SERVICE: &str = "bocker.service";
pub(crate) const BUILDKIT_SOCKET: &str = "bocker-buildkit.socket";
const BUILDKIT_SERVICE: &str = "bocker-buildkit.service";
const DEFAULT_IDLE: &str = "10m";
/// Settings the service needs from the installing shell, if set there.
const CARRIED: [&str; 4] = [
    "BOCKER_HOME",
    "BOCKER_BUILDKIT_PACKAGE_PATH",
    "BOCKER_BUILDKITD_PATH",
    "BOCKER_ROOTLESSKIT_PATH",
];

pub(crate) fn unit_dir() -> Result<PathBuf> {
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
    let buildkit = crate::buildkit::locate().is_ok();
    let mut units = vec![
        (
            SOCKET,
            socket_unit("Bocker Docker Engine API socket", "docker.sock"),
        ),
        (
            SERVICE,
            service_unit(
                "Bocker Docker Engine API, started on demand",
                SOCKET,
                &format!("{} system service --idle-timeout {idle}", quoted(exe)),
                &environment,
            ),
        ),
    ];
    if buildkit {
        units.push((
            BUILDKIT_SOCKET,
            socket_unit("Bocker BuildKit socket", "buildkitd.sock"),
        ));
        units.push((
            BUILDKIT_SERVICE,
            service_unit(
                "Bocker BuildKit, started on demand",
                BUILDKIT_SOCKET,
                &format!("{} buildkit serve --idle-timeout {idle}", quoted(exe)),
                &environment,
            ),
        ));
    }
    let dir = unit_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    for (name, text) in &units {
        let path = dir.join(name);
        fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    }
    let names: Vec<&str> = units.iter().map(|(name, _)| *name).collect();
    println!("Wrote {} in {}", names.join(", "), dir.display());
    let sockets: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| name.ends_with(".socket"))
        .collect();
    let mut enable = vec!["enable", "--now"];
    enable.extend(&sockets);
    if let Err(error) = systemctl(&["daemon-reload"]).and_then(|()| systemctl(&enable)) {
        bail!(
            "{error:#}\nWrote the units, but systemctl --user failed. Once systemd runs for you: \
             systemctl --user daemon-reload && systemctl --user enable --now {}",
            sockets.join(" ")
        );
    }
    let socket = crate::engine_api::socket_path(None, &crate::store::Store::open()?)?;
    println!(
        "Enabled {SOCKET}: Docker clients on unix://{} start Bocker on demand, and it exits after {idle} with no connections.",
        socket.display()
    );
    if buildkit {
        let socket = crate::buildkit::Place::open()?.socket;
        println!(
            "Enabled {BUILDKIT_SOCKET}: docker build starts BuildKit on demand at unix://{}, and it stops after {idle} with no builds.",
            socket.display()
        );
        if let Err(error) = crate::buildkit::register(&socket) {
            eprintln!("bocker: note: {error:#}");
        }
    } else {
        println!(
            "BuildKit isn't installed, so docker build doesn't start it on demand. After npm install --global @bocker/buildkit, run bocker system service --install again."
        );
    }
    Ok(0)
}

/// A socket unit on `name` in Bocker's runtime directory.
fn socket_unit(description: &str, name: &str) -> String {
    format!(
        "[Unit]\n\
         Description={description}\n\
         \n\
         [Socket]\n\
         ListenStream=%t/bocker/{name}\n\
         SocketMode=0600\n\
         DirectoryMode=0700\n\
         \n\
         [Install]\n\
         WantedBy=sockets.target\n"
    )
}

/// A service unit started by `socket`.
fn service_unit(description: &str, socket: &str, command: &str, environment: &str) -> String {
    format!(
        "[Unit]\n\
         Description={description}\n\
         Requires={socket}\n\
         After={socket}\n\
         \n\
         [Service]\n\
         ExecStart={command}\n\
         {environment}"
    )
}

pub fn uninstall() -> Result<i32> {
    let dir = unit_dir()?;
    let installed: Vec<&str> = [SOCKET, SERVICE, BUILDKIT_SOCKET, BUILDKIT_SERVICE]
        .into_iter()
        .filter(|name| dir.join(name).exists())
        .collect();
    let paths: Vec<PathBuf> = installed.iter().map(|name| dir.join(name)).collect();
    if paths.is_empty() {
        println!("Bocker's systemd user units are not installed");
        return Ok(0);
    }
    // Without a working systemctl the files still go.
    let mut disable = vec!["disable", "--now"];
    disable.extend(&installed);
    let stopped = systemctl(&disable);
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

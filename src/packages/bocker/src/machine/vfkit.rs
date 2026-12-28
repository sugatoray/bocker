//! The macOS driver: Virtualization.framework through vfkit. vfkit boots the
//! guest's kernel and initramfs, shares the home folder with virtiofs, and
//! exposes the guest's vsock ports as Unix sockets in the machine folder:
//! 1024 (the agent), 2375 (Engine API) and 2376 (BuildKit).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::{Driver, Settings, fetch, home};
use crate::bridge::client::{self, Address};

const SOCKETS: [(u32, &str); 3] = [
    (1024, "agent.sock"),
    (2375, "docker.sock"),
    (2376, "buildkit.sock"),
];

fn seconds(name: &str, default: u64) -> Duration {
    Duration::from_secs(
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default),
    )
}

/// `BOCKER_VFKIT_PATH`, else `vfkit` beside this executable (as the macOS npm
/// packages install it), else on `PATH`.
fn vfkit() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("BOCKER_VFKIT_PATH") {
        return Ok(PathBuf::from(path));
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("vfkit")));
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|dir| dir.join("vfkit"));
    beside
        .into_iter()
        .chain(on_path)
        .find(|path| path.is_file())
        .context(
            "vfkit not found beside bocker or on PATH; reinstall @sugatoray-ai/bocker without --omit=optional, or set BOCKER_VFKIT_PATH",
        )
}

pub(super) fn alive(pid: i32) -> bool {
    if pid <= 1 || unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    // A zombie no one has reaped yet has stopped all the same.
    !fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|stat| {
            stat.rsplit_once(')')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
        })
        .unwrap_or(false)
}

pub(super) fn running_pid(directory: &Path) -> Option<i32> {
    fs::read_to_string(directory.join("vfkit.pid"))
        .ok()
        .and_then(|pid| pid.trim().parse().ok())
        .filter(|&pid| alive(pid))
}

pub(super) fn agent(directory: &Path) -> Address {
    Address::Unix(directory.join("agent.sock").to_string_lossy().into_owned())
}

/// Sends `{"state": STATE}` to vfkit's REST socket.
fn request_state(directory: &Path, state: &str) -> Result<()> {
    let mut stream = UnixStream::connect(directory.join("vfkit.sock"))
        .context("connect to vfkit's control socket")?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let body = format!("{{\"state\":\"{state}\"}}");
    // One write, so the request arrives whole.
    let request = format!(
        "POST /vm/state HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    let status = reply.split(' ').nth(1).unwrap_or("");
    if !status.starts_with('2') {
        bail!(
            "vfkit refused the {state} request: {}",
            reply.lines().next().unwrap_or("")
        );
    }
    Ok(())
}

fn wait_gone(pid: i32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while alive(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Stops vfkit: `state` first, then a hard stop, then SIGKILL.
fn halt(directory: &Path, pid: i32, state: &str, timeout: Duration) {
    if request_state(directory, state).is_ok() && wait_gone(pid, timeout) {
        return;
    }
    if state != "HardStop"
        && request_state(directory, "HardStop").is_ok()
        && wait_gone(pid, Duration::from_secs(5))
    {
        return;
    }
    unsafe { libc::kill(pid, libc::SIGKILL) };
    wait_gone(pid, Duration::from_secs(5));
}

fn clean_up(directory: &Path) {
    super::ports::stop(directory);
    let _ = fs::remove_file(directory.join("vfkit.pid"));
    let _ = fs::remove_file(directory.join("vfkit.sock"));
    for (_, name) in SOCKETS {
        let _ = fs::remove_file(directory.join(name));
    }
}

/// The home folder vfkit shares at the same path in the guest.
fn shared_home() -> Result<String> {
    let user_home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("set HOME, the folder the Bocker VM shares")?;
    let shown = user_home.to_string_lossy().into_owned();
    if shown.contains([' ', ',', '"']) {
        bail!(
            "the Bocker VM can't share {shown} yet: its path has a space or comma, which vfkit's flags and the kernel command line can't carry"
        );
    }
    Ok(shown)
}

/// The running VM, started first if it isn't: where commands go and the
/// folders it shares. Progress goes to standard error, so a command's own
/// output stays clean.
pub fn ensure() -> Result<super::Target> {
    let directory = home()?;
    let _lock = super::start_lock(&directory)?;
    if running_pid(&directory).is_none() {
        eprintln!("Starting the Bocker VM...");
        let settings = Settings::resolve(&directory, None, None, None)?;
        boot(&directory, &settings)?;
    } else {
        ensure_ready(&directory)?;
    }
    Ok(super::Target {
        host: agent(&directory).to_string(),
        shares: Some(shares()?),
    })
}

/// vfkit shares the home folder at the same path: `HOME=HOME`.
pub fn shares() -> Result<String> {
    let home = shared_home()?;
    Ok(format!("{home}={home}"))
}

/// The guest's Engine API (port 2375) or BuildKit (2376) socket, starting the
/// VM first if it isn't running.
pub fn forward(port: u32) -> Result<Address> {
    ensure()?;
    let name = SOCKETS
        .iter()
        .find(|(p, _)| *p == port)
        .map(|(_, name)| *name)
        .context("no such guest port")?;
    Ok(Address::Unix(
        home()?.join(name).to_string_lossy().into_owned(),
    ))
}

// A working Engine API may still be serving containers while the agent
// is down. Leave recovery of an existing VM to the user.
fn ensure_ready(directory: &Path) -> Result<()> {
    let address = agent(directory);
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        if client::answers(&address, Duration::from_secs(2)) {
            return super::ports::ensure(directory);
        }
    }
    bail!(
        "vfkit is running but the guest agent at {address} did not respond. Containers may still be running. When ready, run `bocker machine stop` then `bocker machine start`"
    )
}

pub fn start(cpus: Option<u32>, memory: Option<u64>, disk: Option<u64>) -> Result<()> {
    let directory = home()?;
    super::create_private(&directory)?;
    let _lock = super::start_lock(&directory)?;
    let settings = Settings::resolve(&directory, cpus, memory, disk)?;
    if running_pid(&directory).is_some() {
        ensure_ready(&directory)?;
        let changed = Settings::load(&directory)?.is_some_and(|recorded| recorded != settings);
        settings.save(&directory)?;
        println!("Bocker VM is already running");
        if changed {
            println!("The new settings apply after `bocker machine stop` and the next start");
        }
        return Ok(());
    }
    boot(&directory, &settings)?;
    println!("Bocker VM is running");
    Ok(())
}

/// Launches vfkit and waits until the agent answers.
fn boot(directory: &Path, settings: &Settings) -> Result<()> {
    let directory = directory.to_path_buf();
    let shown = shared_home()?;
    let vfkit = vfkit()?;
    let images = fetch(Driver::Vfkit, false)?;
    let kernel = images.join(super::Guest::current()?.kernel);

    let data = directory.join("data.img");
    if !data.exists() {
        let file = fs::File::create(&data).context("create the Bocker VM's disk")?;
        file.set_len(settings.disk << 30)?;
    }
    settings.save(&directory)?;
    clean_up(&directory);

    let console = directory.join("console.log");
    let log = directory.join("vfkit.log");
    let mut command = Command::new(&vfkit);
    command
        .args(["--cpus", &settings.cpus.to_string()])
        .args(["--memory", &settings.memory.to_string()])
        .arg("--bootloader")
        .arg(format!(
            "linux,kernel={},initrd={},cmdline=\"console=hvc0 quiet panic=-1 bocker.share=home:{shown}\"",
            kernel.display(),
            images.join("initramfs.gz").display()
        ))
        .args(["--device", &format!("virtio-blk,path={}", data.display())])
        .args([
            "--device",
            &format!("virtio-fs,sharedDir={shown},mountTag=home"),
        ])
        .args(["--device", "virtio-net,nat", "--device", "virtio-rng"])
        .args([
            "--device",
            &format!("virtio-serial,logFilePath={}", console.display()),
        ]);
    // The Mac opens each Unix socket and vfkit connects to a guest listener.
    // vfkit's "listen" mode expects the guest to initiate the connection.
    for (port, name) in SOCKETS {
        command.args([
            "--device",
            &format!(
                "virtio-vsock,port={port},socketURL={},connect",
                directory.join(name).display()
            ),
        ]);
    }
    command
        .arg("--restful-uri")
        .arg(format!("unix://{}", directory.join("vfkit.sock").display()))
        .stdin(Stdio::null())
        .stdout(fs::File::create(&log)?)
        .stderr(fs::File::create(&log)?.try_clone()?)
        .process_group(0);
    let mut child = command
        .spawn()
        .with_context(|| format!("run {}", vfkit.display()))?;
    let pid = child.id() as i32;
    fs::write(directory.join("vfkit.pid"), format!("{pid}\n"))?;

    let timeout = seconds("BOCKER_MACHINE_START_TIMEOUT", 120);
    let deadline = Instant::now() + timeout;
    let address = agent(&directory);
    loop {
        if let Some(status) = child.try_wait()? {
            clean_up(&directory);
            let output = fs::read_to_string(&log).unwrap_or_default();
            let tail: Vec<&str> = output.trim().lines().rev().take(5).collect();
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            bail!(
                "vfkit exited with {}: {}",
                match status.code() {
                    Some(code) => format!("status {code}"),
                    None => "a signal".to_owned(),
                },
                tail.join("\n")
            );
        }
        if client::answers(&address, Duration::from_secs(5)) {
            return super::ports::ensure(&directory);
        }
        if Instant::now() >= deadline {
            halt(&directory, pid, "HardStop", Duration::from_secs(5));
            let _ = child.try_wait();
            clean_up(&directory);
            bail!(
                "the Bocker VM didn't answer within {}s; its console log is {}",
                timeout.as_secs(),
                console.display()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn stop() -> Result<()> {
    let directory = home()?;
    let _lock = super::start_lock(&directory)?;
    let Some(pid) = running_pid(&directory) else {
        clean_up(&directory);
        println!("Bocker VM is not running");
        return Ok(());
    };
    halt(
        &directory,
        pid,
        "Stop",
        seconds("BOCKER_MACHINE_STOP_TIMEOUT", 30),
    );
    clean_up(&directory);
    println!("Bocker VM stopped");
    Ok(())
}

pub fn status() -> Result<()> {
    let directory = home()?;
    let Some(settings) = Settings::load(&directory)? else {
        println!("State: not created\nDriver: vfkit");
        return Ok(());
    };
    let state = match running_pid(&directory) {
        Some(_) if client::answers(&agent(&directory), Duration::from_secs(5)) => "running",
        Some(_) => "starting",
        None => "stopped",
    };
    println!(
        "State: {state}\nDriver: vfkit\nCPUs: {}\nMemory: {} MiB\nDisk: {} GiB\nAgent: {}\nEngine API: unix://{}\nBuildKit: unix://{}",
        settings.cpus,
        settings.memory,
        settings.disk,
        agent(&directory),
        directory.join("docker.sock").display(),
        directory.join("buildkit.sock").display(),
    );
    let ports: Vec<String> = super::ports::forwarded(&directory)
        .iter()
        .map(ToString::to_string)
        .collect();
    if !ports.is_empty() {
        println!("Forwarded ports: {}", ports.join(", "));
    }
    Ok(())
}

pub fn remove(force: bool) -> Result<()> {
    let directory = home()?;
    if running_pid(&directory).is_some() {
        if !force {
            bail!("the Bocker VM is running; stop it first (bocker machine stop) or use --force");
        }
        stop()?;
    }
    for name in ["data.img", "machine.json", "console.log", "vfkit.log"] {
        match fs::remove_file(directory.join(name)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("remove {name}")),
        }
    }
    clean_up(&directory);
    println!(
        "Bocker VM removed; the downloaded VM image stays in {}",
        directory.join("guest").display()
    );
    Ok(())
}

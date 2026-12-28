//! Rootless BuildKit for `docker build`: finding `buildkitd` and
//! `rootlesskit`, shown by `bocker buildkit info`. Design:
//! docs/design/buildkit.md in the Bocker repository.
//!
//! Each binary comes from the first of: its override (`BOCKER_BUILDKITD_PATH`,
//! `BOCKER_ROOTLESSKIT_PATH`); the optional npm package the launcher found
//! (`BOCKER_BUILDKIT_PACKAGE_PATH`, which must match Bocker's version); a
//! checkout's `native/buildkit-linux-<arch>/` beside `native/linux-<arch>/`;
//! then `PATH`, as in the VM image.
//!
//! `bocker buildkit start` runs `buildkitd --rootless` under RootlessKit,
//! detached, one per store, with Bocker's youki as its OCI worker. Its
//! socket is `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` (else in the store),
//! and `buildkit/` in the store holds its root, log and `buildkitd.json`
//! (PID, socket, RootlessKit path), which `info` and `stop` read.
//!
//! `start` also registers `buildkitd` with the user's `docker buildx` as
//! the remote builder `bocker` (`default-load=true`, so images load into
//! the Engine API's store), and makes it the builder of a Docker context
//! named `bocker` when one exists (`docker build` there uses the builder of
//! the same name). It never becomes the builder of other contexts, so the
//! user's own `docker build` stays theirs.
//!
//! `bocker system service` on its default socket creates that Docker
//! context (`link_context`), so after `docker context use bocker` plain
//! `docker` commands, `docker build` included, reach Bocker. It never
//! switches the user's current context.
//!
//! `bocker buildkit serve` (src/buildkit/serve.rs) starts BuildKit on demand
//! behind the same socket, through `launch`.

use crate::store::Store;
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) mod serve;

/// The versions Bocker is tested with, from the same file that pins the
/// npm packages and the VM image.
const PINS: &str = include_str!("../scripts/buildkit.pins");
const INSTALL: &str = "npm install --global @bocker/buildkit";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Subcommand)]
pub enum BuildkitAction {
    /// Show which buildkitd and rootlesskit Bocker uses, and their versions
    Info,
    /// Start rootless buildkitd in the background
    Start,
    /// Stop the buildkitd that start began
    Stop,
    /// Listen on BuildKit's socket and start buildkitd on the first
    /// connection (also under systemd socket activation)
    Serve {
        /// Stop buildkitd and exit after this long with no open connections
        /// (such as 10m)
        #[arg(long, value_name = "DURATION")]
        idle_timeout: Option<String>,
        /// Serve on unix:///PATH or, in the Bocker VM, vsock://:PORT instead
        /// of BuildKit's socket (no buildx builder is registered)
        #[arg(short = 'H', long)]
        host: Option<String>,
        /// Relay each connection to BuildKit at unix:///PATH or
        /// vsock://CID:PORT, such as the Bocker VM's (default with
        /// BOCKER_HOST=vsock://CID:PORT: vsock://CID:2376)
        #[arg(long, value_name = "ADDRESS")]
        forward: Option<String>,
    },
}

pub struct Binary {
    pub path: PathBuf,
    pub source: String,
}

pub struct Binaries {
    pub buildkitd: Binary,
    pub rootlesskit: Binary,
}

struct Package {
    dir: PathBuf,
    label: String,
}

fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "linux-arm64",
        _ => "linux-x64",
    }
}

fn executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn pin(key: &str) -> &'static str {
    PINS.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
}

/// The package the launcher named, checked against this Bocker.
fn package() -> Result<Option<Package>> {
    let Some(dir) = std::env::var_os("BOCKER_BUILDKIT_PACKAGE_PATH") else {
        return Ok(None);
    };
    let dir = PathBuf::from(dir);
    let manifest = dir.join("package.json");
    let text = fs::read_to_string(&manifest).with_context(|| {
        format!(
            "read {} (from BOCKER_BUILDKIT_PACKAGE_PATH)",
            manifest.display()
        )
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parse {}", manifest.display()))?;
    let name = json["name"].as_str().unwrap_or_default();
    let version = json["version"].as_str().unwrap_or_default();
    let expected = format!("@bocker/buildkit-{}", platform());
    ensure!(
        name == expected,
        "{} names {name:?}, not {expected} for this machine.\nReinstall it: {INSTALL}",
        manifest.display()
    );
    ensure!(
        version == VERSION,
        "{name} is version {version}, but Bocker is {VERSION}.\nInstall the matching version: {INSTALL}@{VERSION}"
    );
    Ok(Some(Package {
        dir,
        label: format!("{name} {version}"),
    }))
}

/// `native/buildkit-linux-<arch>/` when Bocker runs from `native/linux-<arch>/`.
fn checkout() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    (dir.file_name()? == platform()).then(|| {
        dir.parent()
            .map(|native| native.join(format!("buildkit-{}", platform())))
    })?
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| executable(file))
}

fn find(
    name: &str,
    variable: &str,
    package: &Option<Package>,
    checkout: &Option<PathBuf>,
) -> Result<Option<Binary>> {
    if let Some(path) = std::env::var_os(variable) {
        let path = PathBuf::from(path);
        ensure!(
            executable(&path),
            "{variable} names {}, which is not an executable file",
            path.display()
        );
        return Ok(Some(Binary {
            path,
            source: variable.to_string(),
        }));
    }
    if let Some(package) = package {
        let path = package.dir.join(name);
        ensure!(
            executable(&path),
            "{} has no {name}.\nReinstall it: {INSTALL}",
            package.label.split(' ').next().unwrap_or_default()
        );
        return Ok(Some(Binary {
            path,
            source: package.label.clone(),
        }));
    }
    if let Some(dir) = checkout {
        let path = dir.join(name);
        if executable(&path) {
            return Ok(Some(Binary {
                path,
                source: format!("native/buildkit-{}", platform()),
            }));
        }
    }
    Ok(on_path(name).map(|path| Binary {
        path,
        source: "PATH".to_string(),
    }))
}

/// Find `buildkitd` and `rootlesskit`, or explain how to install them.
pub fn locate() -> Result<Binaries> {
    let package = package()?;
    let checkout = checkout();
    let buildkitd = find("buildkitd", "BOCKER_BUILDKITD_PATH", &package, &checkout)?;
    let rootlesskit = find(
        "rootlesskit",
        "BOCKER_ROOTLESSKIT_PATH",
        &package,
        &checkout,
    )?;
    match (buildkitd, rootlesskit) {
        (Some(buildkitd), Some(rootlesskit)) => Ok(Binaries {
            buildkitd,
            rootlesskit,
        }),
        (buildkitd, _) => {
            let missing = if buildkitd.is_none() {
                "buildkitd"
            } else {
                "rootlesskit"
            };
            bail!(
                "BuildKit is not installed: no {missing} found.\nInstall it with: {INSTALL}\n\
                 or set BOCKER_BUILDKITD_PATH and BOCKER_ROOTLESSKIT_PATH to the binaries."
            )
        }
    }
}

/// The version a binary reports with `--version`.
fn version(path: &Path) -> Result<String> {
    let output = Command::new(path)
        .arg("--version")
        .output()
        .with_context(|| format!("run {} --version", path.display()))?;
    ensure!(
        output.status.success(),
        "{} --version failed",
        path.display()
    );
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .find(|word| {
            let digits = word.strip_prefix('v').unwrap_or(word);
            digits.starts_with(|c: char| c.is_ascii_digit()) && digits.contains('.')
        })
        .map(str::to_string)
        .with_context(|| {
            format!(
                "{} --version printed no version: {}",
                path.display(),
                text.trim()
            )
        })
}

pub fn run(action: BuildkitAction) -> Result<()> {
    match action {
        BuildkitAction::Info => info(),
        BuildkitAction::Start => start(),
        BuildkitAction::Stop => stop(),
        BuildkitAction::Serve {
            idle_timeout,
            host,
            forward,
        } => serve::serve(idle_timeout.as_deref(), host.as_deref(), forward.as_deref()),
    }
}

/// Where a running `buildkitd` is recorded, and what it serves on.
pub(crate) struct Place {
    pub(crate) dir: PathBuf,
    pub(crate) socket: PathBuf,
}

impl Place {
    pub(crate) fn open() -> Result<Self> {
        let store = Store::open()?;
        let dir = store.root.join("buildkit");
        let socket = match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(runtime) => PathBuf::from(runtime).join("bocker/buildkitd.sock"),
            None => dir.join("buildkitd.sock"),
        };
        Ok(Place { dir, socket })
    }

    fn record(&self) -> PathBuf {
        self.dir.join("buildkitd.json")
    }

    /// Where `bocker buildkit serve` records itself.
    pub(crate) fn front_record(&self) -> PathBuf {
        self.dir.join("serve.json")
    }

    /// The `bocker buildkit serve` that answers on its socket, if any.
    pub(crate) fn front(&self) -> Option<Running> {
        let text = fs::read_to_string(self.front_record()).ok()?;
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        let front = Running {
            pid: i32::try_from(json["pid"].as_i64()?).ok()?,
            socket: PathBuf::from(json["socket"].as_str()?),
        };
        (alive(front.pid, "serve") && UnixStream::connect(&front.socket).is_ok()).then_some(front)
    }

    fn log(&self) -> PathBuf {
        self.dir.join("buildkitd.log")
    }

    /// The recorded `buildkitd`, if its RootlessKit is still running.
    pub(crate) fn running(&self) -> Option<Running> {
        let text = fs::read_to_string(self.record()).ok()?;
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        let running = Running {
            pid: i32::try_from(json["pid"].as_i64()?).ok()?,
            socket: PathBuf::from(json["socket"].as_str()?),
        };
        let rootlesskit = json["rootlesskit"].as_str()?;
        alive(running.pid, rootlesskit).then_some(running)
    }

    /// Forget a `buildkitd` that is gone.
    pub(crate) fn clear(&self, socket: &Path) {
        let _ = fs::remove_file(self.record());
        if socket.exists() && UnixStream::connect(socket).is_err() {
            let _ = fs::remove_file(socket);
        }
    }
}

pub(crate) struct Running {
    pub(crate) pid: i32,
    pub(crate) socket: PathBuf,
}

/// Whether `pid` is a live process started from `program`, so a PID the
/// kernel has given to something else since doesn't count.
fn alive(pid: i32, program: &str) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let state = stat.rsplit(')').next().unwrap_or_default().trim_start();
    if state.starts_with('Z') {
        return false;
    }
    fs::read(format!("/proc/{pid}/cmdline"))
        .map(|line| line.split(|b| *b == 0).any(|arg| arg == program.as_bytes()))
        .unwrap_or(false)
}

fn on_demand(front: &Running) -> String {
    format!(
        "BuildKit starts on demand at unix://{} (bocker buildkit serve, PID {})",
        front.socket.display(),
        front.pid
    )
}

fn start() -> Result<()> {
    let place = Place::open()?;
    if let Some(front) = place.front() {
        println!("{}", on_demand(&front));
        return register(&front.socket);
    }
    if let Some(running) = place.running() {
        println!(
            "BuildKit is already running (PID {}) at unix://{}",
            running.pid,
            running.socket.display()
        );
        return register(&running.socket);
    }
    // With bocker-buildkit.socket installed, systemd listens here and starts
    // serve on the first connection, so don't connect just to look.
    let unit = crate::engine_api::service_units::BUILDKIT_SOCKET;
    if place.socket.exists()
        && crate::engine_api::service_units::unit_dir().is_ok_and(|dir| dir.join(unit).exists())
    {
        println!(
            "BuildKit starts on demand at unix://{} ({unit})",
            place.socket.display()
        );
        return register(&place.socket);
    }
    place.clear(&place.socket);
    if place.socket.exists() {
        // Connecting may just have had systemd start serve: give it a moment
        // to record itself.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(front) = place.front() {
                println!("{}", on_demand(&front));
                return register(&front.socket);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!(
            "another process is already listening on {}",
            place.socket.display()
        );
    }
    let pid = launch(&place, &place.socket)?.id();
    println!(
        "BuildKit is running (PID {pid}) at unix://{}",
        place.socket.display()
    );
    register(&place.socket)
}

/// Says that builds can't run commands on a host without cgroup v2.
fn cgroup_note() -> Option<String> {
    crate::containers::cgroups::problem().map(|problem| format!("note: RUN steps {problem}"))
}

/// Runs rootless `buildkitd` serving on `socket`, recorded in `place`, and
/// waits until it answers there.
pub(crate) fn launch(place: &Place, socket: &Path) -> Result<std::process::Child> {
    ensure!(
        unsafe { libc::geteuid() } != 0,
        "run Bocker as a regular, non-root user"
    );
    let binaries = locate()?;
    if let Some(note) = cgroup_note() {
        eprintln!("bocker: {note}");
    }
    let youki = std::env::current_exe()?.with_file_name("youki");
    ensure!(
        executable(&youki),
        "bundled OCI runtime missing: {}",
        youki.display()
    );
    let parent = socket
        .parent()
        .context("the socket path has no directory")?;
    for dir in [parent, &place.dir] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("create {}", dir.display()))?;
    }
    let log = fs::File::create(place.log())
        .with_context(|| format!("create {}", place.log().display()))?;
    let state = place.dir.join("rootlesskit");
    let _ = fs::remove_dir_all(&state);
    let mut command = Command::new(&binaries.rootlesskit.path);
    command
        .arg(format!("--state-dir={}", state.display()))
        .args(["--net=host", "--copy-up=/etc", "--disable-host-loopback"])
        .arg(&binaries.buildkitd.path)
        .arg("--rootless")
        .arg("--addr")
        .arg(format!("unix://{}", socket.display()))
        .arg("--root")
        .arg(place.dir.join("root"))
        .arg("--oci-worker=true")
        .arg(format!("--oci-worker-binary={}", youki.display()))
        .args(["--oci-worker-net=host", "--containerd-worker=false"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // Its own session, so it outlives this command and the terminal, and
    // no signal blocked (`serve` blocks SIGTERM for its signal thread).
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("run {}", binaries.rootlesskit.path.display()))?;
    let pid = i32::try_from(child.id())?;
    fs::write(
        place.record(),
        serde_json::to_vec_pretty(&json!({
            "pid": pid,
            "socket": socket,
            "rootlesskit": binaries.rootlesskit.path,
        }))?,
    )?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            place.clear(socket);
            bail!(
                "buildkitd exited before serving ({status}). The end of {}:\n{}",
                place.log().display(),
                tail(&place.log())
            );
        }
        if UnixStream::connect(socket).is_ok() {
            return Ok(child);
        }
        if Instant::now() > deadline {
            terminate(pid);
            let _ = child.wait();
            place.clear(socket);
            bail!(
                "buildkitd did not serve unix://{} within a minute. The end of {}:\n{}",
                socket.display(),
                place.log().display(),
                tail(&place.log())
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The buildx remote builder's name, shared with the Docker context E6
/// creates.
/// The name of both the buildx remote builder and the Docker context.
/// `docker build` in a context uses the builder named after that context, so
/// they must match; buildx refuses to create a builder named like an
/// existing context, so the builder has to come first.
const NAME: &str = "bocker";

fn docker(args: &[&str]) -> Option<std::process::Output> {
    Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()
}

fn succeeds(args: &[&str]) -> bool {
    docker(args).is_some_and(|output| output.status.success())
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}

/// The `bocker` builder's endpoint, if it is Bocker's remote builder rather
/// than buildx's own builder for the `bocker` context.
fn builder_endpoint() -> Option<String> {
    let output = docker(&["buildx", "inspect", NAME]).filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .map(|value| value.trim().to_string())
    };
    (field("Driver:").as_deref() == Some("remote"))
        .then(|| field("Endpoint:"))
        .flatten()
}

/// The `bocker` context's Engine API endpoint, if the context exists.
fn context_host() -> Option<String> {
    let output = docker(&[
        "context",
        "inspect",
        NAME,
        "--format",
        "{{.Endpoints.docker.Host}}",
    ])
    .filter(|output| output.status.success())?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Create the Docker context `bocker` for the Engine API on `socket`, or
/// point it back there. Reports on standard error; a missing or failing
/// `docker` changes nothing for the service.
pub fn link_context(socket: &Path) {
    let host = format!("unix://{}", socket.display());
    if docker(&["--version"]).is_none() {
        return;
    }
    let target = format!("host={host}");
    let changed = match context_host() {
        None => docker(&[
            "context",
            "create",
            NAME,
            "--description",
            "Bocker",
            "--docker",
            &target,
        ]),
        Some(current) if current != host => {
            docker(&["context", "update", NAME, "--docker", &target])
        }
        Some(_) => None,
    };
    if let Some(output) = changed.filter(|output| !output.status.success()) {
        eprintln!(
            "bocker: note: could not set up the Docker context {NAME}: {}",
            stderr_of(&output)
        );
        return;
    }
    eprintln!(
        "bocker: the Docker context {NAME} points to {host}; select it with: docker context use {NAME}"
    );
    if builder_endpoint().is_some() {
        eprintln!("bocker: In the Docker context {NAME}, docker build uses Bocker's BuildKit.");
    }
}

/// Register `socket` as the buildx builder `bocker`, replacing one that
/// points elsewhere. An existing `bocker` context is set aside while the
/// builder is created, then put back as it was, current or not.
pub(crate) fn register(socket: &Path) -> Result<()> {
    let endpoint = format!("unix://{}", socket.display());
    let create = [
        "buildx",
        "create",
        "--name",
        NAME,
        "--driver",
        "remote",
        "--driver-opt",
        "default-load=true",
        &endpoint,
    ];
    if !succeeds(&["buildx", "version"]) {
        println!(
            "note: docker buildx was not found, so no builder was registered. To register it: docker {}",
            create.join(" ")
        );
        return Ok(());
    }
    let context = context_host();
    match builder_endpoint() {
        Some(current) if current == endpoint => {
            println!("The docker buildx builder {NAME} uses {endpoint}");
        }
        existing => {
            if existing.is_some() {
                docker(&["buildx", "rm", NAME]);
            }
            let current = context.as_ref().and_then(|_| {
                docker(&["context", "show"])
                    .map(|output| String::from_utf8_lossy(&output.stdout).trim() == NAME)
            });
            if context.is_some() {
                docker(&["context", "rm", "-f", NAME]);
            }
            let output = docker(&create).context("run docker buildx create");
            if let Some(host) = &context {
                let target = format!("host={host}");
                let restored = succeeds(&[
                    "context",
                    "create",
                    NAME,
                    "--description",
                    "Bocker",
                    "--docker",
                    &target,
                ]);
                ensure!(
                    restored,
                    "could not put back the Docker context {NAME} ({host}); recreate it with: docker context create {NAME} --docker {target}"
                );
                if current == Some(true) {
                    docker(&["context", "use", NAME]);
                }
            }
            let output = output?;
            ensure!(
                output.status.success(),
                "BuildKit is running, but registering the docker buildx builder {NAME} failed:\n{}",
                stderr_of(&output)
            );
            println!("Registered the docker buildx builder {NAME} at {endpoint}");
        }
    }
    if context.is_some() {
        println!("In the Docker context {NAME}, docker build uses it.");
    }
    println!("Build with: docker build --builder {NAME} ... (or set BUILDX_BUILDER={NAME})");
    Ok(())
}

fn tail(log: &Path) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(20)..].join("\n")
}

fn gone(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .unwrap_or_default()
            .trim_start()
            .starts_with('Z'),
        Err(_) => true,
    }
}

/// SIGTERM, which RootlessKit passes to `buildkitd`; SIGKILL after 15 s.
pub(crate) fn terminate(pid: i32) {
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(15);
    while !gone(pid) {
        if Instant::now() > deadline {
            unsafe { libc::kill(pid, libc::SIGKILL) };
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stop() -> Result<()> {
    let place = Place::open()?;
    let Some(running) = place.running() else {
        place.clear(&place.socket);
        println!("BuildKit is not running");
        return Ok(());
    };
    terminate(running.pid);
    // Leave a moment for buildkitd to remove its socket itself.
    let deadline = Instant::now() + Duration::from_secs(2);
    while running.socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    place.clear(&running.socket);
    println!("Stopped BuildKit (PID {})", running.pid);
    Ok(())
}

fn info() -> Result<()> {
    let binaries = locate()?;
    let mut notes = Vec::new();
    for (name, binary, tested) in [
        ("buildkitd", &binaries.buildkitd, pin("buildkit_version")),
        (
            "rootlesskit",
            &binaries.rootlesskit,
            pin("rootlesskit_version"),
        ),
    ] {
        let found = version(&binary.path)?;
        println!(
            "{name}: {} ({found}, from {})",
            binary.path.display(),
            binary.source
        );
        if found.trim_start_matches('v') != tested.trim_start_matches('v') {
            notes.push(format!(
                "note: {name} {found} differs from the tested {tested}"
            ));
        }
    }
    notes.extend(cgroup_note());
    for note in notes {
        println!("{note}");
    }
    let place = Place::open()?;
    if let Some(front) = place.front() {
        println!("{}", on_demand(&front));
    }
    match place.running() {
        Some(running) => println!(
            "buildkitd is running (PID {}) at unix://{}",
            running.pid,
            running.socket.display()
        ),
        None => println!("buildkitd is not running; start it with: bocker buildkit start"),
    }
    Ok(())
}

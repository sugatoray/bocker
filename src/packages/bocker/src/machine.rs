//! `bocker machine`: the managed Linux VM that Bocker on macOS and Windows
//! runs containers in (`docs/design/desktop-platforms.md`, phases 4 and 5).
//!
//! Prefer the installed VM package, otherwise use the matching release.
//! BOCKER_VM_IMAGE_SOURCE_TYPE can explicitly select either source.
//! This build pins the SHA-256 of the image's `manifest.json`, and the
//! manifest gives the size and SHA-256 of every other file, so each file is
//! checked before it is kept.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How the VM runs: Virtualization.framework through vfkit on macOS, WSL2 on
/// Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Vfkit,
    Wsl,
}

impl Driver {
    /// `BOCKER_MACHINE_DRIVER`, else the one this system uses.
    pub fn current() -> Result<Self> {
        match std::env::var("BOCKER_MACHINE_DRIVER") {
            Ok(name) => match name.as_str() {
                "vfkit" => Ok(Driver::Vfkit),
                "wsl" => Ok(Driver::Wsl),
                _ => bail!("unknown BOCKER_MACHINE_DRIVER {name:?}: use vfkit or wsl"),
            },
            Err(_) if cfg!(target_os = "macos") => Ok(Driver::Vfkit),
            Err(_) if cfg!(windows) => Ok(Driver::Wsl),
            Err(_) => bail!(
                "Bocker runs containers directly on Linux, so it has no machine to manage; `bocker machine` is for macOS and Windows"
            ),
        }
    }

    /// The VM image files this driver boots from.
    fn files(self, guest: &Guest) -> Vec<&'static str> {
        match self {
            Driver::Vfkit => vec![guest.kernel, "initramfs.gz"],
            Driver::Wsl => vec!["rootfs.tar.gz"],
        }
    }
}

/// The VM image for this machine's architecture.
pub struct Guest {
    pub arch: &'static str,
    pub platform: &'static str,
    pub kernel: &'static str,
    pin: Option<&'static str>,
}

impl Guest {
    pub fn current() -> Result<Self> {
        match std::env::consts::ARCH {
            "x86_64" => Ok(Guest {
                arch: "x64",
                platform: "linux/amd64",
                kernel: "vmlinuz",
                pin: option_env!("BOCKER_VM_IMAGE_SHA256_X64"),
            }),
            "aarch64" => Ok(Guest {
                arch: "arm64",
                platform: "linux/arm64",
                kernel: "Image",
                pin: option_env!("BOCKER_VM_IMAGE_SHA256_ARM64"),
            }),
            other => bail!("the Bocker VM needs an x86-64 or arm64 machine, not {other}"),
        }
    }

    /// The SHA-256 of the guest's `manifest.json` this Bocker accepts.
    fn pin(&self) -> Result<String> {
        match std::env::var("BOCKER_VM_IMAGE_SHA256") {
            Ok(pin) => Ok(pin.to_ascii_lowercase()),
            Err(_) => self.pin.map(str::to_owned).context(
                "this Bocker build has no pinned VM image; set BOCKER_VM_IMAGE_SHA256 to the SHA-256 of its manifest.json",
            ),
        }
    }

    fn asset(&self, file: &str) -> String {
        format!("bocker-vm-linux-{}-{file}", self.arch)
    }

    /// The npm package with this guest's files for `driver`'s host.
    fn package(&self, driver: Driver) -> String {
        let os = match driver {
            Driver::Vfkit => "darwin",
            Driver::Wsl => "win32",
        };
        format!("@bocker/vm-{os}-{}", self.arch)
    }
}

/// Where the VM image comes from: `BOCKER_VM_IMAGE_SOURCE_TYPE`.
enum Source {
    /// `default` or `download`: this base URL.
    Download(String),
    /// `npm`: the installed VM image package, which the launcher
    /// names in `BOCKER_VM_IMAGE_PACKAGE_PATH`.
    Npm(PathBuf),
}

/// A VM image file being read: its name for messages, what failed reading
/// it, and its bytes.
struct Opened {
    name: String,
    action: String,
    body: Box<dyn Read>,
}

impl Source {
    fn current(driver: Driver, guest: &Guest) -> Result<Self> {
        let installed = std::env::var_os("BOCKER_VM_IMAGE_PACKAGE_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        match std::env::var("BOCKER_VM_IMAGE_SOURCE_TYPE").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("") => Ok(installed
                .map(Source::Npm)
                .unwrap_or_else(|| Source::Download(base_url()))),
            Err(error) => bail!("{error}"),
            Ok("default" | "download") => Ok(Source::Download(base_url())),
            Ok("npm") => {
                let package = guest.package(driver);
                installed.filter(|directory| directory.join("manifest.json").is_file())
                    .map(Source::Npm)
                    .with_context(|| format!(
                        "BOCKER_VM_IMAGE_SOURCE_TYPE is npm, but {package} isn't installed. Install it beside Bocker: npm install --global {package}@{VERSION}"
                    ))
            }
            Ok(other) => {
                bail!("unknown BOCKER_VM_IMAGE_SOURCE_TYPE {other:?}: use default, download or npm")
            }
        }
    }

    fn open(&self, guest: &Guest, file: &str) -> Result<Opened> {
        match self {
            Source::Download(base) => {
                let url = format!("{base}{}", guest.asset(file));
                Ok(Opened {
                    name: guest.asset(file),
                    body: Box::new(get(&url)?),
                    action: format!("download {url}"),
                })
            }
            Source::Npm(directory) => {
                let path = directory.join(file);
                let body =
                    fs::File::open(&path).with_context(|| format!("read {}", path.display()))?;
                Ok(Opened {
                    name: path.display().to_string(),
                    action: format!("read {}", path.display()),
                    body: Box::new(body),
                })
            }
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    bocker: String,
    platform: String,
    files: std::collections::BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    sha256: String,
    size: u64,
}

/// Where the machine keeps its files: `$BOCKER_HOME/machine`, else Bocker's
/// data directory.
pub fn home() -> Result<PathBuf> {
    if let Some(home) = std::env::var_os("BOCKER_HOME") {
        return Ok(PathBuf::from(home).join("machine"));
    }
    if cfg!(windows)
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        return Ok(PathBuf::from(local).join("bocker").join("machine"));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("set BOCKER_HOME or HOME")?;
    Ok(data.join("bocker").join("machine"))
}

fn base_url() -> String {
    match std::env::var("BOCKER_VM_IMAGE_URL") {
        Ok(url) if url.ends_with('/') => url,
        Ok(url) => format!("{url}/"),
        Err(_) => {
            format!("https://github.com/sugatoray/bocker/releases/download/bocker-v{VERSION}/")
        }
    }
}

fn http_agent(url: &str) -> Agent {
    let mut config = Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(1800)))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        );
    if url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| host == "localhost" || host == "127.0.0.1" || host == "[::1]")
    {
        config = config.proxy(None);
    }
    config.build().into()
}

fn get(url: &str) -> Result<impl Read + 'static> {
    let response = http_agent(url)
        .get(url)
        .call()
        .with_context(|| format!("download {url}"))?;
    let status = response.status().as_u16();
    ensure!(status == 200, "download {url}: HTTP {status}");
    Ok(response.into_body().into_reader())
}

fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let size = std::io::copy(&mut file, &mut hasher)?;
    Ok((format!("{:x}", hasher.finalize()), size))
}

/// Downloads (or copies from the VM image package) and checks the VM
/// image files `driver` needs, keeping them in `machine/guest/VERSION-linux-ARCH`.
/// Reuse verified files unless forced to refresh. Returns that directory.
fn fetch(driver: Driver, force: bool) -> Result<PathBuf> {
    let guest = Guest::current()?;
    let pin = guest.pin()?;
    let source = Source::current(driver, &guest)?;
    let directory = home()?
        .join("guest")
        .join(format!("{VERSION}-linux-{}", guest.arch));
    create_private(&directory).with_context(|| format!("create {}", directory.display()))?;

    let cached = directory.join("manifest.json");
    // Check the installed package even on a cache hit so an incompatible
    // version fails locally before any files are replaced.
    let reuse_manifest = !force && matches!(source, Source::Download(_));
    let cached_manifest = reuse_manifest
        .then(|| fs::read(&cached).ok())
        .flatten()
        .filter(|bytes| format!("{:x}", Sha256::digest(bytes)) == pin);
    let manifest = if let Some(bytes) = cached_manifest {
        bytes
    } else {
        let opened = source.open(&guest, "manifest.json")?;
        let mut bytes = Vec::new();
        opened
            .body
            .take(1 << 20)
            .read_to_end(&mut bytes)
            .with_context(|| opened.action.clone())?;
        bytes
    };
    let parsed: Manifest =
        serde_json::from_slice(&manifest).context("read the VM image manifest")?;
    // An npm update of Bocker alone leaves the VM image package behind.
    let hint = match &source {
        Source::Npm(_) => {
            let package = guest.package(driver);
            format!(
                ". Update the package: npm install --global {package}@{VERSION}. Or set BOCKER_VM_IMAGE_SOURCE_TYPE=download to download the image instead"
            )
        }
        Source::Download(_) => String::new(),
    };
    ensure!(
        parsed.bocker == VERSION,
        "the VM image is for Bocker {}, not {VERSION}{hint}",
        parsed.bocker
    );
    ensure!(
        parsed.platform == guest.platform,
        "the VM image is for {}, not {}",
        parsed.platform,
        guest.platform
    );
    let digest = format!("{:x}", Sha256::digest(&manifest));
    ensure!(
        digest == pin,
        "the VM image manifest has SHA-256 {digest}, but this Bocker expects {pin}{hint}"
    );
    let mut replacements = Vec::new();

    for file in driver.files(&guest) {
        let entry = parsed
            .files
            .get(file)
            .with_context(|| format!("the VM image manifest doesn't list {file}"))?;
        let path = directory.join(file);
        if !force && path.is_file() && sha256_file(&path)? == (entry.sha256.clone(), entry.size) {
            continue;
        }
        let Opened {
            name: asset,
            action,
            body,
        } = source.open(&guest, file)?;
        let mut temporary = tempfile::Builder::new()
            .prefix(&format!(".{file}."))
            .tempfile_in(&directory)?;
        let mut hasher = Sha256::new();
        let mut body = body.take(entry.size + 1);
        let mut buffer = vec![0; 1 << 16];
        let mut size = 0u64;
        loop {
            let read = body.read(&mut buffer).with_context(|| action.clone())?;
            if read == 0 {
                break;
            }
            size += read as u64;
            ensure!(
                size <= entry.size,
                "{asset} is larger than the {} bytes the VM image manifest says",
                entry.size
            );
            hasher.update(&buffer[..read]);
            temporary.write_all(&buffer[..read])?;
        }
        ensure!(
            size == entry.size,
            "{asset} has {size} bytes, not {} as the VM image manifest says",
            entry.size
        );
        let digest = format!("{:x}", hasher.finalize());
        ensure!(
            digest == entry.sha256,
            "{asset} has SHA-256 {digest}, not {} as the VM image manifest says",
            entry.sha256
        );
        temporary.as_file().sync_all()?;
        replacements.push((temporary, path));
    }
    // All replacement files have passed verification. A failed transfer
    // leaves the previous boot files available.
    write_atomically(&directory, "manifest.json", &manifest)?;
    for (temporary, path) in replacements {
        temporary
            .persist(&path)
            .with_context(|| format!("keep {}", path.display()))?;
    }
    Ok(directory)
}

fn write_atomically(directory: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut temporary = tempfile::Builder::new()
        .prefix(&format!(".{name}."))
        .tempfile_in(directory)?;
    temporary.write_all(bytes)?;
    temporary.persist(directory.join(name))?;
    Ok(())
}

#[cfg(unix)]
pub mod ports;
#[cfg(unix)]
pub mod vfkit;

/// Where a command for the machine goes: a `BOCKER_HOST` value, and the
/// `BOCKER_SHARES` value for the folders it shares.
pub struct Target {
    pub host: String,
    pub shares: Option<String>,
}

/// `bocker machine`: the Bocker VM on macOS and Windows.
#[derive(clap::Subcommand)]
pub enum Action {
    /// Download (or copy from the npm VM image package) and check the VM image for this Bocker
    Fetch {
        /// Read every VM image file from the selected source again, bypassing the cache
        #[arg(long)]
        force: bool,
    },
    /// Start the Bocker VM, creating it on first use
    Start {
        /// Virtual CPUs (default: half of this machine's)
        #[arg(long)]
        cpus: Option<u32>,
        /// Memory in MiB (default 4096)
        #[arg(long)]
        memory: Option<u64>,
        /// Data disk size in GiB, when the disk is created (default 64)
        #[arg(long = "disk-size")]
        disk_size: Option<u64>,
    },
    /// Stop the Bocker VM
    Stop,
    /// Show the Bocker VM's state and settings
    Status,
    /// Remove the Bocker VM and its data disk (the downloaded image stays)
    Rm {
        /// Stop it first if it is running
        #[arg(short, long)]
        force: bool,
    },
}

/// Runs a `bocker machine` command.
pub fn run(command: &Action) -> Result<i32> {
    let driver = Driver::current()?;
    match command {
        Action::Fetch { force } => {
            let directory = fetch(driver, *force)?;
            println!(
                "VM image for Bocker {VERSION} is ready in {}",
                directory.display()
            );
        }
        Action::Start {
            cpus,
            memory,
            disk_size,
        } => start(driver, *cpus, *memory, *disk_size)?,
        Action::Stop => stop(driver)?,
        Action::Status => status(driver)?,
        Action::Rm { force } => remove(driver, *force)?,
    }
    Ok(0)
}

/// The machine ordinary commands run in: on macOS and Windows, or wherever
/// `BOCKER_MACHINE_DRIVER` names one. `None` on Linux, where Bocker runs
/// containers itself.
pub fn automatic() -> Option<Result<Driver>> {
    let wanted = std::env::var_os("BOCKER_MACHINE_DRIVER").is_some()
        || cfg!(target_os = "macos")
        || cfg!(windows);
    wanted.then(Driver::current)
}

/// The `BOCKER_SHARES` value for the folders the machine shares.
#[cfg_attr(not(engine), allow(dead_code))]
pub fn shares(driver: Driver) -> Result<Option<String>> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::shares().map(Some),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
        Driver::Wsl => Ok(wsl::shares()),
    }
}

/// The running machine, started first if it isn't.
pub fn ensure(driver: Driver) -> Result<Target> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::ensure(),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
        Driver::Wsl => wsl::ensure(),
    }
}

/// The machine's Engine API (2375) or BuildKit (2376) for `--forward`'s
/// default, starting the machine first if it isn't running.
pub fn forward(driver: Driver, port: u32) -> Result<crate::bridge::client::Address> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::forward(port),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS (not port {port})"),
        Driver::Wsl => wsl::forward(port),
    }
}

/// Creates `directory` and any missing parents for the current user only, so
/// the Bocker data folder it may make is as private as the store needs.
pub fn create_private(directory: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}

/// Holds the machine folder's start lock, so concurrent commands start one
/// machine.
fn start_lock(directory: &Path) -> Result<fs::File> {
    take_start_lock(open_start_lock(directory)?)
}

fn open_start_lock(directory: &Path) -> Result<fs::File> {
    create_private(directory)?;
    Ok(fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join("start.lock"))?)
}

fn take_start_lock(file: fs::File) -> Result<fs::File> {
    fs2::FileExt::lock_exclusive(&file).context("wait for another Bocker VM start")?;
    Ok(file)
}
pub mod wsl;

/// The machine's resources, kept in `machine/machine.json` so later starts
/// reuse them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[cfg_attr(not(unix), allow(dead_code))]
pub struct Settings {
    pub cpus: u32,
    /// MiB.
    pub memory: u64,
    /// GiB.
    pub disk: u64,
}

#[cfg_attr(not(unix), allow(dead_code))]
impl Settings {
    fn defaults() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(2);
        Settings {
            cpus: (cpus / 2).max(1),
            memory: 4096,
            disk: 64,
        }
    }

    pub fn load(directory: &Path) -> Result<Option<Self>> {
        match fs::read(directory.join("machine.json")) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).context("read machine.json")?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("read machine.json"),
        }
    }

    /// The recorded settings (or defaults) with the requested changes. The
    /// disk size can't change once the disk exists.
    pub fn resolve(
        directory: &Path,
        cpus: Option<u32>,
        memory: Option<u64>,
        disk: Option<u64>,
    ) -> Result<Self> {
        let recorded = Self::load(directory)?;
        let mut settings = recorded.clone().unwrap_or_else(Self::defaults);
        if let (Some(recorded), Some(disk)) = (&recorded, disk)
            && recorded.disk != disk
            && directory.join("data.img").exists()
        {
            bail!(
                "the Bocker VM's disk has {} GiB; remove the machine (bocker machine rm) to create it with {disk} GiB",
                recorded.disk
            );
        }
        if let Some(cpus) = cpus {
            ensure!(cpus > 0, "--cpus must be at least 1");
            settings.cpus = cpus;
        }
        if let Some(memory) = memory {
            ensure!(memory >= 512, "--memory must be at least 512 MiB");
            settings.memory = memory;
        }
        if let Some(disk) = disk {
            ensure!(disk >= 1, "--disk-size must be at least 1 GiB");
            settings.disk = disk;
        }
        Ok(settings)
    }

    pub fn save(&self, directory: &Path) -> Result<()> {
        write_atomically(directory, "machine.json", &serde_json::to_vec_pretty(self)?)
    }
}

/// `bocker machine start`.
pub fn start(
    driver: Driver,
    cpus: Option<u32>,
    memory: Option<u64>,
    disk: Option<u64>,
) -> Result<()> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::start(cpus, memory, disk),
        Driver::Wsl => wsl::start(cpus, memory, disk),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

/// `bocker machine stop`.
pub fn stop(driver: Driver) -> Result<()> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::stop(),
        Driver::Wsl => wsl::stop(),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

/// The machine as it is now, which looking at it doesn't change.
pub struct Status {
    /// `not created`, `stopped`, `starting` or `running`.
    pub state: &'static str,
    /// Under vfkit; WSL shares its own among all distributions.
    pub settings: Option<Settings>,
    /// Guest ports this computer forwards.
    pub ports: Vec<String>,
}

pub fn current(driver: Driver) -> Result<Status> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::current(),
        Driver::Wsl => wsl::current(),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

/// The guest's service on `port` if the machine runs, without starting it.
pub fn service(driver: Driver, port: u32) -> Result<Option<crate::bridge::client::Address>> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::service(port),
        Driver::Wsl => wsl::service(port),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS (not port {port})"),
    }
}

/// The guest's agent, which runs commands there, if the machine runs.
pub fn agent(driver: Driver) -> Result<Option<crate::bridge::client::Address>> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::running_agent(),
        Driver::Wsl => wsl::running_agent(),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

/// Whether `host`, a `BOCKER_HOST` value, names this machine, running or not.
pub fn is_at(driver: Driver, host: &str) -> Result<bool> {
    use crate::bridge::client::Address;
    Ok(match (driver, Address::parse(host)) {
        // Any of its sockets, also through a link to the folder.
        (Driver::Vfkit, Ok(Address::Unix(socket))) => {
            let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            let machine = home()?;
            Path::new(&socket)
                .parent()
                .is_some_and(|folder| real(folder) == real(&machine))
        }
        (Driver::Wsl, Ok(Address::Wsl { distro } | Address::WslService { distro, .. })) => {
            distro.eq_ignore_ascii_case(wsl::DISTRO)
        }
        _ => false,
    })
}

/// `bocker machine status`.
pub fn status(driver: Driver) -> Result<()> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::status(),
        Driver::Wsl => wsl::status(),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

/// `bocker machine rm`.
pub fn remove(driver: Driver, force: bool) -> Result<()> {
    match driver {
        #[cfg(unix)]
        Driver::Vfkit => vfkit::remove(force),
        Driver::Wsl => wsl::remove(force),
        #[cfg(not(unix))]
        Driver::Vfkit => bail!("the vfkit driver runs only on macOS"),
    }
}

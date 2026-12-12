use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Args;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    layers,
    ports::{self, Publish},
    store::{Store, read_json},
};

#[derive(Args, Default)]
pub struct Create {
    #[arg(long)]
    pub name: Option<String>,
    #[arg(short, long)]
    pub tty: bool,
    #[arg(short, long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
    #[arg(short = 'w', long)]
    pub workdir: Option<String>,
    #[arg(long)]
    pub entrypoint: Option<String>,
    #[arg(long, value_parser = ["none", "host"], default_value = "none")]
    pub network: String,
    #[arg(short = 'p', long, value_name = "[IP:][HOST:]CONTAINER[/tcp]")]
    pub publish: Vec<Publish>,
    #[arg(short = 'v', long = "volume", value_name = "SOURCE:TARGET[:ro]")]
    pub mounts: Vec<String>,
    /// Pull the image before starting or creating the container
    #[arg(long, value_enum, default_value_t)]
    pub pull: crate::registry::PullPolicy,
    /// Allow plain HTTP when pulling from a loopback registry
    #[arg(long)]
    pub insecure_registry: bool,
    #[arg(skip)]
    pub project: Option<String>,
    pub image: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Container {
    pub name: String,
    pub image: String,
    pub image_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

pub struct Workspace {
    pub read_only: bool,
}

impl Create {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.publish.is_empty() || self.network != "host",
            "port publishing requires an isolated container network"
        );
        if let Some(name) = &self.name {
            validate_name(name)?;
        }
        Ok(())
    }
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
        "invalid container name {name:?}"
    );
    Ok(())
}

pub fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    }
}

fn workspace_path(root: &Path, value: &str) -> Result<PathBuf> {
    let path = Path::new(value)
        .strip_prefix("/")
        .context("the container path must be absolute")?;
    let relative = layers::safe_relative(path)?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "the workspace cannot mount over /"
    );
    let target = layers::safe_parent(root, &relative, true)?;
    match fs::symlink_metadata(&target) {
        Ok(entry) => ensure!(entry.is_dir(), "workspace mount target must be a directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&target)?,
        Err(error) => return Err(error.into()),
    }
    Ok(target)
}

fn prepare_workdir(root: &Path, cwd: &str) -> Result<()> {
    let path = Path::new(cwd).strip_prefix("/")?;
    let Ok(relative) = layers::safe_relative(path) else {
        // Leave existing paths with parent components to the container runtime.
        return Ok(());
    };
    let mut target = root.to_owned();
    for part in &relative {
        target.push(part);
        match fs::symlink_metadata(&target) {
            Ok(entry) if entry.is_dir() => {}
            // A symlink in an image may have a container-relative target. Let the
            // runtime resolve it inside the root filesystem rather than following it here.
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&target).with_context(|| format!("prepare workdir {cwd}"))?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn environment(config: &Value, overrides: &[String]) -> Result<Vec<String>> {
    let defaults = [
        (
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        ),
        ("HOME", "/root"),
    ];
    let mut env = BTreeMap::from(defaults);
    let image_env = string_list(config, "Env")?;
    for variable in image_env.iter().chain(overrides) {
        let (key, value) = variable
            .split_once('=')
            .context("use KEY=VALUE for environment variables")?;
        ensure!(!key.is_empty(), "empty environment variable name");
        env.insert(key, value);
    }
    Ok(env
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect())
}

fn string_list(config: &Value, field: &str) -> Result<Vec<String>> {
    if config[field].is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(config[field].clone()).with_context(|| format!("invalid image {field}"))
}

pub fn make_spec(
    options: &Create,
    config: &Value,
    name: &str,
    root: &Path,
    workspace: Option<Workspace>,
) -> Result<Value> {
    ensure!(
        config["os"] == "linux" && config["architecture"] == platform(),
        "this host can run only linux/{} images",
        platform()
    );
    let config = &config["config"];
    let user = config["User"].as_str().unwrap_or_default();
    ensure!(
        matches!(user, "" | "root" | "0" | "0:0" | "root:root"),
        "image user {user:?} is outside Bocker's single-user mapping"
    );

    let mut entrypoint = match &options.entrypoint {
        Some(value) if value.is_empty() => Vec::new(),
        Some(value) => vec![value.clone()],
        None => string_list(config, "Entrypoint")?,
    };
    let command = if options.command.is_empty() && options.entrypoint.is_none() {
        string_list(config, "Cmd")?
    } else {
        options.command.clone()
    };
    entrypoint.extend(command);
    ensure!(
        !entrypoint.is_empty(),
        "image has no command; specify a command after the image"
    );

    let mut mounts = vec![
        json!({"destination": "/proc", "type": "proc", "source": "proc", "options": ["nosuid", "noexec", "nodev"]}),
        json!({"destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "mode=755", "size=65536k"]}),
        json!({"destination": "/dev/pts", "type": "devpts", "source": "devpts", "options": ["nosuid", "noexec", "newinstance", "ptmxmode=0666", "mode=0620"]}),
        json!({"destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=65536k"]}),
    ];
    let default_directory = config["WorkingDir"]
        .as_str()
        .filter(|path| !path.is_empty())
        .unwrap_or("/");
    let mut cwd = options.workdir.as_deref().unwrap_or(default_directory);
    if let Some(workspace) = workspace {
        cwd = options.workdir.as_deref().unwrap_or("/workspace");
        let target = workspace_path(root, cwd)?;
        let relative = target.strip_prefix(root)?;
        ensure!(
            !["proc", "dev", "sys"]
                .iter()
                .any(|path| relative.starts_with(path)),
            "workspace must mount outside /proc, /dev and /sys"
        );
        let source = std::env::current_dir()?;
        mounts.push(json!({"destination": cwd, "type": "bind", "source": source,
            "options": ["bind", "nosuid", "nodev", if workspace.read_only {"ro"} else {"rw"}]}));
    }
    for mount in &options.mounts {
        let (paths, mode) = mount
            .strip_suffix(":ro")
            .map_or((mount.as_str(), "rw"), |paths| (paths, "ro"));
        let paths = paths.strip_suffix(":rw").unwrap_or(paths);
        let (source, target) = paths
            .split_once(':')
            .context("bind mount must be SOURCE:TARGET[:ro]")?;
        let source = Path::new(source)
            .canonicalize()
            .with_context(|| format!("resolve bind source {source}"))?;
        ensure!(source.is_dir(), "bind source must be a directory");
        let directory = workspace_path(root, target)?;
        ensure!(
            !["proc", "dev", "sys"]
                .iter()
                .any(|path| directory.strip_prefix(root).unwrap().starts_with(path)),
            "bind mount must be outside /proc, /dev and /sys"
        );
        mounts.push(
            json!({"destination": target, "type": "bind", "source": source,
            "options": ["bind", "nosuid", "nodev", mode]}),
        );
    }
    ensure!(
        cwd.starts_with('/'),
        "the container working directory must be absolute"
    );
    prepare_workdir(root, cwd)?;

    let mut namespaces = vec![
        json!({"type": "pid"}),
        json!({"type": "ipc"}),
        json!({"type": "uts"}),
        json!({"type": "mount"}),
        json!({"type": "user"}),
    ];
    if options.network == "none" {
        namespaces.push(json!({"type": "network"}));
    }
    if options.network == "host" {
        if let Ok(source) = Path::new("/etc/resolv.conf").canonicalize() {
            mounts.push(
                json!({"destination": "/etc/resolv.conf", "type": "bind", "source": source,
                "options": ["bind", "ro", "nosuid", "noexec", "nodev"]}),
            );
        }
    }
    // These IDs refer to the calling user, never to the host root account.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    Ok(json!({
        "ociVersion": "1.1.0",
        "hostname": name,
        "root": {"path": "rootfs", "readonly": false},
        "mounts": mounts,
        "process": {
            "terminal": options.tty, "user": {"uid": 0, "gid": 0}, "args": entrypoint,
            "env": environment(config, &options.env)?, "cwd": cwd, "noNewPrivileges": true,
            "capabilities": {"bounding": [], "permitted": [], "effective": [], "inheritable": [], "ambient": []}
        },
        "linux": {
            "uidMappings": [{"containerID": 0, "hostID": uid, "size": 1}],
            "gidMappings": [{"containerID": 0, "hostID": gid, "size": 1}],
            "namespaces": namespaces, "rootfsPropagation": "private",
            "maskedPaths": ["/proc/kcore", "/proc/keys", "/proc/timer_list", "/proc/sched_debug"],
            "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"],
            "seccomp": {
                "defaultAction": "SCMP_ACT_ALLOW",
                "syscalls": [{
                    "names": ["mount", "umount2", "pivot_root", "setns", "unshare", "bpf", "keyctl",
                        "add_key", "request_key", "perf_event_open", "userfaultfd", "ptrace", "open_by_handle_at",
                        "io_uring_setup", "io_uring_enter", "io_uring_register"],
                    "action": "SCMP_ACT_ERRNO"
                }]
            }
        }
    }))
}

impl Store {
    fn bundle(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        Ok(self.root.join("containers").join(name))
    }

    pub fn create(&self, options: &Create, workspace: Option<Workspace>) -> Result<String> {
        options.validate()?;
        let _lock = self.lock()?;
        let index = self.index()?;
        let image = index.resolve(&options.image)?;
        let base = self.root.join("containers");
        let temp = tempfile::Builder::new()
            .prefix(".bocker-")
            .tempdir_in(&base)?;
        let name = match &options.name {
            Some(name) => name.clone(),
            None => format!(
                "container-{}",
                temp.path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .trim_start_matches(".bocker-")
            ),
        };
        let final_path = self.bundle(&name)?;
        ensure!(!final_path.exists(), "container {name} already exists");
        let root = temp.path().join("rootfs");
        fs::create_dir(&root)?;
        for digest in &image.layers {
            layers::apply(&self.layer(digest), &root)
                .with_context(|| format!("apply layer {digest}"))?;
        }
        let spec = make_spec(options, &image.config, &name, &root, workspace)?;
        let record = Container {
            name: name.clone(),
            image: options.image.clone(),
            image_id: image.id.clone(),
            project: options.project.clone(),
        };
        write_json(&temp.path().join("config.json"), &spec)?;
        write_json(&temp.path().join("container.json"), &record)?;
        if !options.publish.is_empty() {
            write_json(&temp.path().join("publish.json"), &options.publish)?;
        }
        fs::rename(temp.path(), final_path)?;
        Ok(name)
    }

    pub fn runtime(&self) -> Result<Command> {
        ensure!(
            unsafe { libc::geteuid() } != 0,
            "run Bocker as a regular, non-root user"
        );
        let executable = std::env::current_exe()?.with_file_name("youki");
        ensure!(
            executable.is_file(),
            "bundled OCI runtime missing: {}",
            executable.display()
        );
        let mut command = Command::new(executable);
        command.arg("--root").arg(self.root.join("runtime"));
        Ok(command)
    }

    fn state(&self, name: &str) -> Result<Value> {
        if !self.root.join("runtime").join(name).exists() {
            return Ok(json!({"status": "created"}));
        }
        let output = self.runtime()?.args(["state", name]).output()?;
        ensure!(
            output.status.success(),
            "read runtime state for {name}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    pub fn inspect(&self, name: &str) -> Result<Value> {
        let bundle = self.bundle(name)?;
        let container: Container = read_json(&bundle.join("container.json"))?;
        let config: Value = read_json(&bundle.join("config.json"))?;
        Ok(
            json!({"container": container, "state": self.state(name)?, "config": config, "ports": ports::bindings(&bundle)?}),
        )
    }

    pub fn published_ports(&self, name: &str) -> Result<Vec<ports::Binding>> {
        ensure!(
            self.state(name)?["status"] == "running",
            "container {name} is not running"
        );
        ports::bindings(&self.bundle(name)?)
    }

    pub fn container_records(&self) -> Result<Vec<Container>> {
        let mut records = Vec::new();
        for entry in self.root.join("containers").read_dir()? {
            let entry = entry?;
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            records.push(read_json(&entry.path().join("container.json"))?);
        }
        Ok(records)
    }

    pub fn project_containers(&self, project: &str) -> Result<Vec<Container>> {
        let mut records = self.container_records()?;
        records.retain(|record| record.project.as_deref() == Some(project));
        records.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(records)
    }

    pub fn ps(&self, all: bool) -> Result<()> {
        println!("NAME\tIMAGE\tSTATUS");
        for entry in self.root.join("containers").read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let container: Container = read_json(&entry.path().join("container.json"))?;
            let state = self.state(&container.name)?;
            let status = state["status"].as_str().context("missing runtime status")?;
            if all || status == "running" {
                println!("{}\t{}\t{status}", container.name, container.image);
            }
        }
        Ok(())
    }

    pub fn start(&self, name: &str, detach: bool, interactive: bool) -> Result<ExitStatus> {
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        FileExt::try_lock_exclusive(&lock)
            .context("another operation is in progress for this container")?;
        self.start_locked(name, &bundle, detach, interactive)
    }

    fn start_locked(
        &self,
        name: &str,
        bundle: &Path,
        detach: bool,
        interactive: bool,
    ) -> Result<ExitStatus> {
        if detach {
            ensure_detachable(bundle)?;
        }
        if self.root.join("runtime").join(name).exists() {
            ensure!(
                self.state(name)?["status"] == "stopped",
                "container {name} is already started"
            );
            self.delete_runtime(name)?;
        }
        let pid_file = bundle.join("init.pid");
        let relay = if bundle.join("publish.json").is_file() {
            for path in [&pid_file, &bundle.join("ports.json")] {
                if path.exists() {
                    fs::remove_file(path)?;
                }
            }
            let config_path = bundle.join("config.json");
            let mut config: Value = read_json(&config_path)?;
            let binary = std::env::current_exe()?;
            config["hooks"] = json!({"createContainer": [{
                "path": binary, "args": [binary.to_str().context("Bocker binary path must be UTF-8")?,
                    "internal-loopback"], "timeout": 10
            }]});
            let mut file = tempfile::NamedTempFile::new_in(bundle)?;
            serde_json::to_writer(file.as_file_mut(), &config)?;
            file.persist(config_path)?;
            Some(ports::Relay::reserve(bundle)?)
        } else {
            None
        };
        let mut command = self.runtime()?;
        command
            .args(["run", "--keep", "--no-new-keyring", "--bundle"])
            .arg(bundle);
        if detach {
            let log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(bundle.join("output.log"))?;
            command.arg("--detach").stdout(log.try_clone()?).stderr(log);
        }
        if detach || !interactive {
            command.stdin(Stdio::null());
        }
        let Some(relay) = relay else {
            return Ok(command.arg(name).status()?);
        };
        let mut runtime = command.arg("--pid-file").arg(&pid_file).arg(name).spawn()?;
        let start = Instant::now();
        let pid = loop {
            if let Ok(text) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.trim().parse::<i32>() {
                    break pid;
                }
            }
            if let Some(status) = runtime.try_wait()? {
                ensure!(
                    status.success(),
                    "container startup failed; see bocker logs {name}"
                );
                // The workload may have finished before publishing any ports.
                return Ok(status);
            }
            if start.elapsed() > Duration::from_secs(15) {
                let _ = runtime.kill();
                let _ = runtime.wait();
                bail!("container did not start publishing ports");
            }
            thread::sleep(Duration::from_millis(20));
        };
        if let Err(error) = relay.activate(pid) {
            let _ = self.stop(name, Duration::from_secs(1));
            let _ = runtime.wait();
            return Err(error);
        }
        Ok(runtime.wait()?)
    }

    pub fn stop(&self, name: &str, grace: Duration) -> Result<()> {
        self.stop_with_signal(name, "TERM", Some(grace))
    }

    pub fn restart(&self, name: &str, signal: &str, grace: Option<Duration>) -> Result<()> {
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        // Reject a detached start that would fail before interrupting the process.
        ensure_detachable(&bundle)?;
        let already_locked = match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                ensure!(
                    self.state(name)?["status"] == "running",
                    "another operation is in progress for this container"
                );
                false
            }
            Err(error) => return Err(error.into()),
        };
        self.stop_with_signal(name, signal, grace)?;
        if !already_locked {
            // An attached start holds this lock until its runtime process exits.
            let began = Instant::now();
            loop {
                match FileExt::try_lock_exclusive(&lock) {
                    Ok(()) => break,
                    Err(error)
                        if error.kind() == ErrorKind::WouldBlock
                            && began.elapsed() < Duration::from_secs(3) =>
                    {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(error) => {
                        return Err(error).context("wait for previous container operation");
                    }
                }
            }
        }
        let held = lock.metadata()?;
        let current = fs::metadata(bundle.join("operation.lock"))?;
        ensure!(
            (held.dev(), held.ino()) == (current.dev(), current.ino()),
            "container {name} was replaced during restart"
        );
        ensure!(
            self.start_locked(name, &bundle, true, false)?.success(),
            "container startup failed; see bocker logs {name}"
        );
        Ok(())
    }

    fn stop_with_signal(&self, name: &str, signal: &str, grace: Option<Duration>) -> Result<()> {
        ensure!(
            self.bundle(name)?.is_dir(),
            "container {name} does not exist"
        );
        if self.state(name)?["status"] != "running" {
            return Ok(());
        }
        self.signal(name, signal)?;
        if !self.wait_stopped(name, grace)? {
            self.signal(name, "KILL")?;
            ensure!(
                self.wait_stopped(name, Some(Duration::from_secs(3)))?,
                "container {name} did not stop"
            );
        }
        Ok(())
    }

    fn signal(&self, name: &str, signal: &str) -> Result<()> {
        ensure!(
            self.runtime()?
                .args(["kill", name, signal])
                .status()?
                .success()
                || self.state(name)?["status"] == "stopped",
            "could not send {signal} to container {name}"
        );
        Ok(())
    }

    pub fn kill(&self, name: &str, signal: &str) -> Result<()> {
        ensure!(
            self.bundle(name)?.is_dir(),
            "container {name} does not exist"
        );
        let state = self.state(name)?;
        ensure!(
            matches!(state["status"].as_str(), Some("running" | "paused")),
            "container {name} is not running"
        );
        self.signal(name, signal)?;
        if matches!(signal, "KILL" | "9") {
            ensure!(
                self.wait_stopped(name, Some(Duration::from_secs(3)))?,
                "container {name} did not stop"
            );
        }
        Ok(())
    }

    fn wait_stopped(&self, name: &str, timeout: Option<Duration>) -> Result<bool> {
        let start = Instant::now();
        loop {
            if self.state(name)?["status"] == "stopped" {
                return Ok(true);
            }
            let remaining = timeout
                .map(|timeout| timeout.saturating_sub(start.elapsed()))
                .unwrap_or(Duration::from_millis(100));
            if remaining.is_zero() {
                return Ok(false);
            }
            thread::sleep(remaining.min(Duration::from_millis(100)));
        }
    }

    pub fn exec(
        &self,
        name: &str,
        args: &[String],
        interactive: bool,
        tty: bool,
    ) -> Result<ExitStatus> {
        let bundle = self.bundle(name)?;
        ensure!(
            self.state(name)?["status"] == "running",
            "container {name} is not running"
        );
        let config: Value = read_json(&bundle.join("config.json"))?;
        let mut process = config["process"].clone();
        process["args"] = json!(args);
        process["terminal"] = json!(tty);
        let mut process_file = tempfile::NamedTempFile::new_in(bundle)?;
        serde_json::to_writer(process_file.as_file_mut(), &process)?;
        let mut command = self.runtime()?;
        if !interactive {
            command.stdin(Stdio::null());
        }
        Ok(command
            .args(["exec", "--process"])
            .arg(process_file.path())
            .arg(name)
            .status()?)
    }

    pub fn logs(&self, name: &str, follow: bool) -> Result<()> {
        let log = self.bundle(name)?.join("output.log");
        let mut file = File::open(log).context("only detached containers have stored output")?;
        let mut output = io::stdout().lock();
        io::copy(&mut file, &mut output)?;
        if follow {
            loop {
                output.flush()?;
                let state = self.state(name)?;
                if !matches!(
                    state["status"].as_str(),
                    Some("running" | "paused" | "pausing")
                ) {
                    // Output can arrive after the preceding read but before the state changes.
                    io::copy(&mut file, &mut output)?;
                    break;
                }
                thread::sleep(Duration::from_millis(100));
                io::copy(&mut file, &mut output)?;
            }
        }
        output.flush()?;
        Ok(())
    }

    fn delete_runtime(&self, name: &str) -> Result<()> {
        let output = self.runtime()?.args(["delete", name]).output()?;
        if !output.status.success() {
            bail!(
                "release runtime state for {name}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        let _store_lock = self.lock()?;
        let bundle = self.bundle(name)?;
        ensure!(bundle.is_dir(), "container {name} does not exist");
        let lock = open_operation_lock(&bundle)?;
        FileExt::try_lock_exclusive(&lock).map_err(|_| anyhow!("container {name} is busy"))?;
        if self.root.join("runtime").join(name).exists() {
            ensure!(
                self.state(name)?["status"] == "stopped",
                "stop container {name} before removing it"
            );
            self.delete_runtime(name)?;
        }
        fs::remove_dir_all(bundle)?;
        Ok(())
    }
}

fn open_operation_lock(bundle: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(bundle.join("operation.lock"))?)
}

fn ensure_detachable(bundle: &Path) -> Result<()> {
    let config: Value = read_json(&bundle.join("config.json"))?;
    ensure!(
        config["process"]["terminal"] != true,
        "start this TTY container with start -ai"
    );
    Ok(())
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(File::create(path)?, value)?;
    Ok(())
}

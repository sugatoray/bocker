//! `RUN` with BuildKit's `--mount` and `--network` options.
//!
//! Each mount becomes an OCI mount in the step's spec. Mount points the
//! runtime had to create in the root filesystem are removed afterwards, so
//! neither mounted content nor its stubs reach the image.
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Seek,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    Images, Stage, Stages, build_hosts,
    cache::give,
    container_path, context,
    layer_cache::{copy_modes, hash_tree, readable},
    parser::Instruction,
    patterns::Patterns,
    stage as open_stage,
};
use crate::{
    containers::{
        Create, RuntimeOptions, copy_tree, make_spec,
        user_namespace::{where_permitted, with_all_users},
    },
    image::{config::command, layers},
};

/// What `RUN` can reach besides the stage itself.
pub(super) struct Inputs<'a> {
    pub images: &'a Images<'a>,
    pub context: &'a Path,
    /// What the build can't see of the context.
    pub ignore: &'a Patterns,
    pub previous: &'a Stages,
    pub settings: &'a Settings,
    pub secrets: &'a BTreeMap<String, Vec<u8>>,
    pub ssh: &'a BTreeMap<String, PathBuf>,
}

/// What all `RUN` steps of a build get from its options.
pub struct Settings {
    /// `none` or `host`.
    pub network: String,
    /// `HOST:IP` for `/etc/hosts`.
    pub hosts: Vec<String>,
    pub shm_size: Option<String>,
    pub ulimits: Vec<String>,
    /// Show the output of a step only if it fails.
    pub quiet: bool,
}

impl Settings {
    pub fn runtime(&self) -> RuntimeOptions {
        RuntimeOptions {
            build_step: true,
            shm_size: self.shm_size.clone(),
            ulimits: self.ulimits.clone(),
            ..Default::default()
        }
    }
}

/// Reads `bocker build --secret` values: `id=ID` with `src=PATH` (a file)
/// or `env=VAR`; with neither, the environment variable named ID.
pub(super) fn parse_secrets(values: &[String]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut secrets = BTreeMap::new();
    for value in values {
        let fields = fields(value);
        let id = fields
            .get("id")
            .filter(|id| !id.is_empty())
            .with_context(|| format!("--secret requires id=: {value}"))?;
        let source = fields.get("src").or_else(|| fields.get("source"));
        let kind = fields.get("type").map(String::as_str);
        let content = match (kind, source, fields.get("env")) {
            (Some("env"), Some(name), _) | (_, None, Some(name)) => std::env::var_os(name)
                .with_context(|| format!("--secret {id}: {name} is not set"))?
                .into_encoded_bytes(),
            (_, Some(path), _) => {
                fs::read(path).with_context(|| format!("--secret {id}: read {path}"))?
            }
            (_, None, None) => std::env::var_os(id)
                .with_context(|| format!("--secret {id}: give src=PATH or env=VAR"))?
                .into_encoded_bytes(),
        };
        secrets.insert(id.clone(), content);
    }
    Ok(secrets)
}

/// Reads `bocker build --ssh` values: `ID` (the agent in `SSH_AUTH_SOCK`)
/// or `ID=SOCKET`.
pub(super) fn parse_ssh(values: &[String]) -> Result<BTreeMap<String, PathBuf>> {
    let mut agents = BTreeMap::new();
    for value in values {
        let (id, socket) = match value.split_once('=') {
            Some((id, sockets)) => (id, PathBuf::from(sockets.split(',').next().unwrap_or(""))),
            None => (
                value.as_str(),
                std::env::var_os("SSH_AUTH_SOCK")
                    .map(PathBuf::from)
                    .with_context(|| format!("--ssh {value}: SSH_AUTH_SOCK is not set"))?,
            ),
        };
        ensure!(!id.is_empty(), "invalid --ssh value {value:?}");
        agents.insert(id.to_owned(), socket);
    }
    Ok(agents)
}

/// `KEY=VALUE` fields separated by commas; a bare key is `KEY=true`.
fn fields(text: &str) -> BTreeMap<String, String> {
    text.split(',')
        .filter(|field| !field.is_empty())
        .map(|field| match field.split_once('=') {
            Some((key, value)) => (key.to_ascii_lowercase(), value.to_owned()),
            None => (field.to_ascii_lowercase(), "true".to_owned()),
        })
        .collect()
}

fn flag(fields: &BTreeMap<String, String>, keys: &[&str]) -> Result<bool> {
    for key in keys {
        if let Some(value) = fields.get(*key) {
            return match value.as_str() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => bail!("invalid value {value:?} for mount option {key}"),
            };
        }
    }
    Ok(false)
}

/// What a `RUN` needs alive while it runs: lock files, copies, secret files
/// and stages opened from images.
#[derive(Default)]
struct Held {
    caches: Vec<crate::builder::cache::Held>,
    temporary: Vec<layers::Staging>,
    stages: Vec<Stage>,
}

/// A `RUN` instruction's options and command.
struct Step {
    mounts: Vec<BTreeMap<String, String>>,
    network: String,
    command: Vec<String>,
    /// The name and content of a heredoc that is a program of its own.
    script: Option<(String, String)>,
}

/// Where a heredoc that starts with `#!` is while it runs, as in Docker.
const SCRIPTS: &str = "/dev/pipes";

/// The `from` of the mounts of a `RUN`.
pub(super) fn mounted(args: &str) -> Vec<String> {
    args.split_whitespace()
        .take_while(|word| word.starts_with("--"))
        .filter_map(|word| fields(word.strip_prefix("--mount=")?).remove("from"))
        .collect()
}

fn parse(instruction: &Instruction, shell: &[String], inputs: &Inputs) -> Result<Step> {
    let mut rest = instruction.args.as_str();
    let mut mounts = Vec::new();
    let mut network = inputs.settings.network.to_owned();
    while rest.starts_with("--") {
        let (option, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        match name {
            "--mount" => mounts.push(fields(value)),
            "--network" => {
                network = match value {
                    "default" => inputs.settings.network.to_owned(),
                    "none" => "none".to_owned(),
                    "host" => {
                        ensure!(
                            inputs.settings.network == "host",
                            "RUN --network=host needs bocker build --network host"
                        );
                        "host".to_owned()
                    }
                    other => bail!("unsupported RUN --network {other}"),
                }
            }
            "--security" => match value {
                "sandbox" => {}
                "insecure" => bail!("RUN --security=insecure is not supported"),
                other => bail!("unsupported RUN --security {other}"),
            },
            _ => bail!("unsupported RUN option {name}"),
        }
        rest = after.trim_start();
    }
    ensure!(!rest.is_empty(), "RUN requires a command");
    let in_shell = |text: String| shell.iter().cloned().chain([text]).collect();
    let mut script = None;
    let command = if let Some(heredoc) = instruction.script(rest) {
        let (name, content) = (&heredoc.name, heredoc.content());
        if content.starts_with("#!") {
            ensure!(
                !name.contains('/') && name != "..",
                "invalid heredoc name {name}"
            );
            script = Some((name.clone(), content));
            in_shell(format!("{SCRIPTS}/{name}"))
        } else {
            in_shell(content)
        }
    } else if instruction.heredocs.is_empty() {
        command(rest, shell)?
    } else {
        // The shell reads them.
        in_shell(instruction.with_heredocs(rest))
    };
    Ok(Step {
        mounts,
        network,
        command,
        script,
    })
}

/// What a `RUN` reads, for the layer cache. As in BuildKit, neither a
/// secret nor the content of a cache mount counts. `None` when it reads a
/// stage that isn't cached.
pub(super) fn cache_inputs(
    stage: &Stage,
    instruction: &Instruction,
    inputs: &Inputs,
) -> Result<Option<Value>> {
    let step = parse(instruction, &stage.shell, inputs)?;
    let mut read = Vec::new();
    for fields in &step.mounts {
        if fields.get("type").is_some_and(|kind| kind != "bind") {
            continue;
        }
        read.push(match fields.get("from") {
            Some(from) => match inputs.previous.get(from) {
                Some(stage) => match &stage.state {
                    Some(state) => state.clone(),
                    None => return Ok(None),
                },
                None => {
                    inputs.images.ensure(from)?;
                    inputs.images.store.index()?.resolve(from)?.id.clone()
                }
            },
            None => {
                let source = source_path(fields, inputs.context)?;
                let relative = source.strip_prefix(inputs.context)?;
                hash_tree(&source, relative, Some(inputs.ignore))?
            }
        });
    }
    let config = &stage.config["config"];
    let Settings {
        hosts,
        shm_size,
        ulimits,
        ..
    } = inputs.settings;
    let settings = json!([hosts, shm_size, ulimits]);
    let mut key = json!([
        "RUN",
        step.command,
        step.script,
        step.mounts,
        step.network,
        // What `make_spec` takes from the image.
        [&config["Env"], &config["User"], &config["WorkingDir"]],
        // Predefined proxy arguments don't count, as in Docker.
        stage.run_env(&BTreeMap::new()),
        read,
    ]);
    // Steps without them keep the key that they had.
    if settings != json!([[], null, []]) {
        key.as_array_mut()
            .expect("the key is a list")
            .push(settings);
    }
    Ok(Some(key))
}

pub(super) fn run(
    stage: &mut Stage,
    instruction: &Instruction,
    inputs: &Inputs,
    run_env: &[String],
) -> Result<()> {
    let Step {
        mounts,
        network,
        command,
        script,
    } = parse(instruction, &stage.shell, inputs)?;
    let root = stage.root()?;
    let mut held = Held::default();
    let mut specs = Vec::new();
    let mut env = run_env.to_vec();
    let mut agents = 0;
    // The host's network needs its resolver. The step gets a copy that it can
    // write to, and that isn't kept, as in Docker. It comes first, so that the
    // step's own mounts cover it.
    if network == "host"
        && let Ok(resolver) = fs::read("/etc/resolv.conf")
    {
        let directory = layers::Staging::new_in(&inputs.images.store.root)?;
        let file = directory.path().join("resolv.conf");
        fs::write(&file, resolver)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        held.temporary.push(directory);
        specs.push(bind("/etc/resolv.conf", &file, false));
    }
    if !inputs.settings.hosts.is_empty() {
        let directory = layers::Staging::new_in(&inputs.images.store.root)?;
        let file = directory.path().join("hosts");
        fs::write(&file, build_hosts(inputs.settings.hosts.clone())?)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        held.temporary.push(directory);
        specs.push(bind("/etc/hosts", &file, false));
    }
    if let Some((name, content)) = script {
        let directory = layers::Staging::new_in(&inputs.images.store.root)?;
        let scripts = directory.path().join("pipes");
        let file = scripts.join(name);
        fs::create_dir(&scripts)?;
        fs::write(&file, content)?;
        // The step's user can be another one than root.
        for path in [&scripts, &file] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
        held.temporary.push(directory);
        specs.push(bind(SCRIPTS, &scripts, true));
    }
    for fields in &mounts {
        let kind = fields.get("type").map(String::as_str).unwrap_or("bind");
        let target = fields
            .get("target")
            .or_else(|| fields.get("dst"))
            .or_else(|| fields.get("destination"))
            .map(String::as_str);
        let given = target;
        let readonly = flag(fields, &["ro", "readonly"])?;
        let writable = flag(fields, &["rw", "readwrite"])?;
        let required = flag(fields, &["required"])?;
        let target = |default: Option<String>| -> Result<String> {
            let target = given
                .map(str::to_owned)
                .or(default)
                .with_context(|| format!("{kind} mount requires a target"))?;
            Ok(format!(
                "/{}",
                container_path(stage.cwd(), &target)?.display()
            ))
        };
        match kind {
            "bind" => {
                let target = target(None)?;
                let (source, base) = bind_source(fields, inputs, &mut held)?;
                let source = if writable {
                    // Writes go to a copy and are thrown away.
                    let copy = layers::Staging::new_in(&inputs.images.store.root)?;
                    let path = copy.path().join("data");
                    with_all_users(|_| {
                        let files = match &base {
                            Some(root) => Some((root, readable(root)?)),
                            None => None,
                        };
                        if source.is_dir() {
                            fs::create_dir(&path)?;
                            // Files of the context belong to root.
                            copy_tree(&source, &path, base.is_some())?;
                        } else {
                            fs::copy(&source, &path)?;
                        }
                        if let Some((root, (files, _))) = &files {
                            copy_modes(files, root, &source, &path)?;
                        }
                        Ok(())
                    })?;
                    held.temporary.push(copy);
                    path
                } else {
                    source
                };
                specs.push(bind(&target, &source, !writable));
            }
            "cache" => {
                let target = target(None)?;
                ensure!(
                    !fields.contains_key("from"),
                    "cache mounts from= is not supported"
                );
                let id = fields.get("id").cloned().unwrap_or_else(|| target.clone());
                let mode = match fields.get("mode") {
                    Some(mode) => u32::from_str_radix(mode, 8)
                        .with_context(|| format!("invalid cache mode {mode}"))?,
                    None => 0o755,
                };
                let sharing = fields.get("sharing").map_or("shared", String::as_str);
                let cache = crate::builder::cache::open(
                    &inputs.images.store.root,
                    &id,
                    &target,
                    sharing,
                    mode,
                    owner(fields, "cache")?,
                )?;
                let directory = cache.directory.clone();
                held.caches.push(cache);
                specs.push(bind(&target, &directory, readonly));
            }
            "tmpfs" => {
                let target = target(None)?;
                let mut options = vec!["nosuid".to_owned(), "nodev".to_owned()];
                if let Some(size) = fields.get("size") {
                    options.push(format!("size={size}"));
                }
                specs.push(json!({
                    "destination": target, "type": "tmpfs", "source": "tmpfs",
                    "options": options,
                }));
            }
            "secret" => {
                let id = fields
                    .get("id")
                    .cloned()
                    .or_else(|| given.map(|t| t.rsplit('/').next().unwrap_or(t).to_owned()))
                    .context("secret mount requires an id")?;
                let Some(content) = inputs.secrets.get(&id) else {
                    ensure!(!required, "secret {id} is required but was not given");
                    continue;
                };
                if let Some(name) = fields.get("env") {
                    let value = String::from_utf8(content.clone())
                        .with_context(|| format!("secret {id} is not text"))?;
                    env.push(format!("{name}={value}"));
                    if given.is_none() {
                        continue;
                    }
                }
                let target = target(Some(format!("/run/secrets/{id}")))?;
                let directory = layers::Staging::new_in(&inputs.images.store.root)?;
                let file = directory.path().join("secret");
                fs::write(&file, content)?;
                let mode = match fields.get("mode") {
                    Some(mode) => u32::from_str_radix(mode, 8)
                        .with_context(|| format!("invalid secret mode {mode}"))?,
                    None => 0o400,
                };
                fs::set_permissions(&file, fs::Permissions::from_mode(mode))?;
                give(&file, owner(fields, "secret")?)?;
                held.temporary.push(directory);
                specs.push(bind(&target, &file, true));
            }
            "ssh" => {
                let id = fields
                    .get("id")
                    .cloned()
                    .unwrap_or_else(|| "default".into());
                let Some(socket) = inputs.ssh.get(&id) else {
                    ensure!(!required, "ssh agent {id} is required but was not given");
                    continue;
                };
                let target = target(Some(format!("/run/buildkit/ssh_agent.{agents}")))?;
                agents += 1;
                if id == "default" {
                    env.push(format!("SSH_AUTH_SOCK={target}"));
                }
                specs.push(bind(&target, socket, false));
            }
            other => bail!("unsupported mount type {other}"),
        }
    }

    // The first missing directory or file on the way to each mount point,
    // to remove after the step if it only holds mount stubs.
    let stubs: Vec<PathBuf> = with_all_users(|_| {
        let mut stubs = Vec::new();
        for spec in &specs {
            let destination = spec["destination"].as_str().unwrap_or("/");
            let mut path = root.clone();
            for part in Path::new(destination).components().skip(1) {
                path.push(part);
                if fs::symlink_metadata(&path).is_err() {
                    stubs.push(path);
                    break;
                }
            }
        }
        Ok(stubs)
    })?;

    let options = Create {
        command,
        entrypoint: Some(String::new()),
        network,
        runtime: inputs.settings.runtime(),
        ..Default::default()
    };
    let name = stage
        .directory
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .context("invalid build name")?
        .to_owned();
    // Build arguments reach RUN's environment, not the image's.
    let mut config = stage.config.clone();
    let mut image_env: Vec<Value> = config["config"]["Env"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    image_env.extend(env.iter().map(|entry| json!(entry)));
    config["config"]["Env"] = json!(image_env);
    let (mut spec, _) = make_spec(&options, &config, &name, &root, None)?;
    spec["mounts"]
        .as_array_mut()
        .context("spec without mounts")?
        .extend(specs);
    serde_json::to_writer(
        File::create(stage.directory.path().join("config.json"))?,
        &spec,
    )?;
    let mut runtime = inputs.images.store.runtime()?;
    runtime
        .args(["run", "--no-new-keyring", "--bundle"])
        .arg(stage.directory.path())
        .arg(&name);
    let output = match inputs.settings.quiet {
        true => {
            let output = tempfile::tempfile_in(stage.directory.path())?;
            runtime.stdout(output.try_clone()?);
            runtime.stderr(output.try_clone()?);
            Some(output)
        }
        false => None,
    };
    let status = runtime.status();
    if !stubs.is_empty() {
        with_all_users(|_| stubs.iter().rev().try_for_each(|stub| remove_stub(stub)))?;
    }
    drop(held);
    let status = status?;
    if let Some(mut output) = output.filter(|_| !status.success()) {
        output.rewind()?;
        std::io::copy(&mut output, &mut std::io::stderr())?;
    }
    ensure!(status.success(), "RUN failed with {status}");
    Ok(())
}

fn bind(target: &str, source: &Path, readonly: bool) -> Value {
    json!({
        "destination": target, "type": "bind", "source": source,
        "options": ["rbind", if readonly { "ro" } else { "rw" }],
    })
}

/// The `uid` and `gid` of a mount.
fn owner(fields: &BTreeMap<String, String>, kind: &str) -> Result<(u32, u32)> {
    let id = |key| match fields.get(key) {
        Some(value) => value
            .parse()
            .with_context(|| format!("invalid {kind} {key} {value}")),
        None => Ok(0),
    };
    Ok((id("uid")?, id("gid")?))
}

/// The host path a bind mount reads: in the build context, or with
/// `from=`, in a stage or an image, whose root filesystem comes with it.
fn bind_source(
    fields: &BTreeMap<String, String>,
    inputs: &Inputs,
    held: &mut Held,
) -> Result<(PathBuf, Option<PathBuf>)> {
    let base = match fields.get("from") {
        Some(from) => match inputs.previous.get(from) {
            Some(stage) => stage.root()?,
            None => {
                let stage = open_stage(inputs.images, from, inputs.previous)?;
                let root = stage.root()?;
                held.stages.push(stage);
                root
            }
        },
        None => {
            let source = source_path(fields, inputs.context)?;
            let relative = source.strip_prefix(inputs.context)?;
            let directory = layers::Staging::new_in(&inputs.images.store.root)?;
            let copy = directory.path().join("context");
            let source = match context::visible(&source, relative, inputs.ignore, &copy)
                .with_context(|| format!("mount source {}", relative.display()))?
            {
                Some(()) => {
                    held.temporary.push(directory);
                    copy
                }
                None => source,
            };
            return Ok((source, None));
        }
    };
    let source = where_permitted(|| source_path(fields, &base))?;
    Ok((source, Some(base)))
}

/// A bind mount's source under `base`, which it can't leave.
fn source_path(fields: &BTreeMap<String, String>, base: &Path) -> Result<PathBuf> {
    let source = fields
        .get("source")
        .or_else(|| fields.get("src"))
        .map(String::as_str)
        .unwrap_or("/");
    let base = base.canonicalize()?;
    let mut depth = 0i32;
    for part in Path::new(source).components() {
        match part {
            std::path::Component::ParentDir => depth -= 1,
            std::path::Component::Normal(_) => depth += 1,
            _ => {}
        }
        ensure!(
            depth >= 0,
            "mount source {source} is outside the build context"
        );
    }
    let path = base
        .join(source.trim_start_matches('/'))
        .canonicalize()
        .with_context(|| format!("mount source {source} not found"))?;
    ensure!(
        path.starts_with(&base),
        "mount source {source} is outside the build context"
    );
    Ok(path)
}

/// Removes a mount point the runtime created, and the directories it
/// created for it, unless the step put real content there.
fn remove_stub(path: &Path) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_stub(&entry?.path())?;
        }
        let _ = fs::remove_dir(path);
    } else if metadata.is_file() && metadata.len() == 0 {
        fs::remove_file(path)?;
    }
    Ok(())
}

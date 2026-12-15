use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{Value, json};

use crate::{
    containers::{Create, make_spec, platform},
    image_config::{add_env, command, instructions, timestamp},
    layers,
    reference::parse_tag,
    registry::{self, PullPolicy},
    store::{Store, digest},
};

#[derive(Args)]
pub struct Build {
    #[arg(short, long)]
    pub tag: String,
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long, default_value = "none", value_parser = ["none", "host"])]
    pub network: String,
    pub context: PathBuf,
}

struct Stage {
    directory: tempfile::TempDir,
    config: Value,
    shell: Vec<String>,
    history: Vec<Value>,
}

impl Stage {
    fn root(&self) -> PathBuf {
        self.directory.path().join("rootfs")
    }

    fn cwd(&self) -> &str {
        self.config["config"]["WorkingDir"]
            .as_str()
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or("/")
    }
}

fn stage(store: &Store, base: &str, previous: &BTreeMap<String, Stage>) -> Result<Stage> {
    let directory = tempfile::Builder::new()
        .prefix("build-")
        .tempdir_in(&store.root)?;
    let root = directory.path().join("rootfs");
    fs::create_dir(&root)?;
    if let Some(base) = previous.get(base) {
        let tar = snapshot(&base.root(), directory.path())?;
        layers::apply(tar.path(), &root)?;
        return Ok(Stage {
            directory,
            config: base.config.clone(),
            shell: base.shell.clone(),
            history: base.history.clone(),
        });
    }
    let config = if base.eq_ignore_ascii_case("scratch") {
        json!({"os":"linux","architecture":platform(),"config": {}})
    } else {
        registry::ensure_image(store, base, PullPolicy::Missing, false, None)?;
        let _lock = store.lock()?;
        let index = store.index()?;
        let image = index.resolve(base)?;
        for layer in &image.layers {
            layers::apply(&store.layer(layer), &root)?;
        }
        image.config.clone()
    };
    let history = config["history"].as_array().cloned().unwrap_or_default();
    Ok(Stage {
        directory,
        config,
        shell: vec!["/bin/sh".into(), "-c".into()],
        history,
    })
}

fn snapshot(root: &Path, temp: &Path) -> Result<tempfile::NamedTempFile> {
    let mut archive = tar::Builder::new(tempfile::NamedTempFile::new_in(temp)?);
    archive.follow_symlinks(false);
    archive.append_dir_all(".", root)?;
    Ok(archive.into_inner()?)
}

fn container_path(cwd: &str, path: &str) -> Result<PathBuf> {
    let joined = Path::new(cwd).join(path);
    layers::safe_relative(joined.strip_prefix("/")?)
}

fn context_filter(context: &Path) -> Result<Gitignore> {
    let mut filters = GitignoreBuilder::new(context);
    let ignore = context.join(".dockerignore");
    if ignore.is_file() {
        if let Some(error) = filters.add(ignore) {
            return Err(error.into());
        }
    }
    Ok(filters.build()?)
}

fn append_tree(
    archive: &mut tar::Builder<&File>,
    source: &Path,
    target: &Path,
    relative: &Path,
    ignore: Option<&Gitignore>,
) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        if !target.as_os_str().is_empty() {
            archive.append_dir(target, source)?;
        }
        let mut entries = source.read_dir()?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let child = relative.join(entry.file_name());
            if ignore.is_some_and(|rules| {
                rules
                    .matched_path_or_any_parents(
                        &child,
                        entry.file_type().is_ok_and(|kind| kind.is_dir()),
                    )
                    .is_ignore()
            }) {
                continue;
            }
            append_tree(
                archive,
                &entry.path(),
                &target.join(entry.file_name()),
                &child,
                ignore,
            )?;
        }
    } else {
        ensure!(
            metadata.is_file() || metadata.is_symlink(),
            "unsupported COPY source {}",
            source.display()
        );
        ensure!(!target.as_os_str().is_empty(), "cannot copy a file over /");
        archive.append_path_with_name(source, target)?;
    }
    Ok(())
}

fn copy(
    stage: &Stage,
    context: &Path,
    args: &str,
    ignore: &Gitignore,
    previous: &BTreeMap<String, Stage>,
) -> Result<()> {
    let (base, args, from_stage) = if let Some(rest) = args.strip_prefix("--from=") {
        let (name, args) = rest
            .split_once(char::is_whitespace)
            .context("COPY --from needs sources")?;
        let previous = previous
            .get(name)
            .with_context(|| format!("unknown build stage {name}"))?;
        (previous.root(), args.trim(), true)
    } else {
        (context.to_owned(), args, false)
    };
    ensure!(!args.starts_with("--"), "unsupported COPY option");
    let mut items: Vec<String> = if args.starts_with('[') {
        serde_json::from_str(args)?
    } else {
        shell_words::split(args)?
    };
    ensure!(items.len() >= 2, "COPY needs a source and destination");
    let dest = items.pop().unwrap();
    let relative = container_path(stage.cwd(), &dest)?;
    let root = stage.root();
    let directory = dest.ends_with('/')
        || dest == "."
        || fs::symlink_metadata(layers::safe_parent(&root, &relative, false)?)
            .is_ok_and(|entry| entry.is_dir());
    let file = tempfile::NamedTempFile::new_in(stage.directory.path())?;
    {
        let mut archive = tar::Builder::new(file.as_file());
        archive.follow_symlinks(false);
        for entry in &items {
            let rel = layers::safe_relative(Path::new(entry.trim_start_matches('/')))?;
            let source = layers::safe_parent(&base, &rel, false)?;
            let meta =
                fs::symlink_metadata(&source).with_context(|| format!("COPY source {entry}"))?;
            if !from_stage {
                ensure!(
                    !ignore
                        .matched_path_or_any_parents(&rel, meta.is_dir())
                        .is_ignore(),
                    "COPY source {entry} is excluded by .dockerignore"
                );
            }
            let target = if directory && !meta.is_dir() {
                relative.join(rel.file_name().context("invalid COPY source name")?)
            } else {
                ensure!(
                    items.len() == 1 || directory,
                    "COPY with multiple sources requires a directory destination"
                );
                relative.clone()
            };
            append_tree(
                &mut archive,
                &source,
                &target,
                &rel,
                (!from_stage).then_some(ignore),
            )?;
        }
        archive.finish()?;
    }
    layers::apply(file.path(), &root)
}

fn step(
    store: &Store,
    stage: &mut Stage,
    instruction: &str,
    args: &str,
    network: &str,
) -> Result<()> {
    match instruction {
        "RUN" => {
            let options = Create {
                command: command(args, &stage.shell)?,
                entrypoint: Some(String::new()),
                network: network.to_owned(),
                ..Default::default()
            };
            let name = stage
                .directory
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .context("invalid build name")?;
            let spec = make_spec(&options, &stage.config, name, &stage.root(), None)?;
            serde_json::to_writer(
                File::create(stage.directory.path().join("config.json"))?,
                &spec,
            )?;
            let status = store
                .runtime()?
                .args(["run", "--no-new-keyring", "--bundle"])
                .arg(stage.directory.path())
                .arg(name)
                .status()?;
            ensure!(status.success(), "RUN failed with {status}");
        }
        "WORKDIR" => {
            let relative = container_path(stage.cwd(), args)?;
            let root = stage.root();
            let destination = layers::safe_parent(&root, &relative, true)?;
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => ensure!(metadata.is_dir(), "WORKDIR is not a directory"),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(destination)?
                }
                Err(error) => return Err(error.into()),
            }
            stage.config["config"]["WorkingDir"] = json!(Path::new("/").join(relative));
        }
        "ENV" => add_env(&mut stage.config["config"], args)?,
        "STOPSIGNAL" => {
            crate::image_config::normalize_signal(args)?;
            stage.config["config"]["StopSignal"] = json!(args);
        }
        "HEALTHCHECK" => {
            stage.config["config"]["Healthcheck"] =
                crate::image_config::healthcheck(args, &stage.shell)?
        }
        "CMD" => stage.config["config"]["Cmd"] = json!(command(args, &stage.shell)?),
        "ENTRYPOINT" => stage.config["config"]["Entrypoint"] = json!(command(args, &stage.shell)?),
        "SHELL" => stage.shell = serde_json::from_str(args)?,
        "USER" => stage.config["config"]["User"] = json!(args),
        "EXPOSE" => crate::image_config::expose(&mut stage.config["config"], args)?,
        "VOLUME" => crate::image_config::add_volumes(&mut stage.config["config"], args)?,
        "LABEL" => {
            for label in shell_words::split(args)? {
                let (name, value) = label.split_once('=').context("LABEL requires KEY=VALUE")?;
                stage.config["config"]["Labels"][name] = json!(value);
            }
        }
        _ => bail!("unsupported Dockerfile instruction {instruction}"),
    }
    Ok(())
}

pub fn build(store: &Store, options: &Build) -> Result<String> {
    Ok(build_with(store, options, &mut |_| {})?.0)
}

/// Builds an image and returns its tag and ID. `step` gets Docker's
/// `Step N/M : INSTRUCTION args` line before each instruction runs.
pub fn build_with(
    store: &Store,
    options: &Build,
    step_line: &mut dyn FnMut(&str),
) -> Result<(String, String)> {
    let tag = parse_tag(&options.tag)?;
    ensure!(!tag.contains('@'), "build tag cannot be a digest");
    let context = options
        .context
        .canonicalize()
        .context("resolve build context")?;
    ensure!(context.is_dir(), "build context must be a directory");
    ensure!(
        !store.root.starts_with(&context),
        "move BOCKER_HOME outside the build context"
    );
    let file = options
        .file
        .clone()
        .unwrap_or_else(|| context.join("Dockerfile"));
    let source = fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
    let filter = context_filter(&context)?;
    let mut current = None;
    let mut previous = BTreeMap::new();
    let mut number = 0;
    let mut alias = None;
    let parsed = instructions(&source)?;
    let total = parsed.len();
    for (position, (line, instruction, args)) in parsed.into_iter().enumerate() {
        step_line(&format!(
            "Step {}/{total} : {instruction} {args}",
            position + 1
        ));
        let execute = || -> Result<()> {
            if instruction == "FROM" {
                if let Some(stage) = current.take() {
                    if let Some(alias) = alias.take() {
                        previous.insert(alias, stage);
                    } else {
                        previous.insert((number - 1).to_string(), stage);
                    }
                }
                let words = args.split_whitespace().collect::<Vec<_>>();
                ensure!(
                    words.len() == 1 || (words.len() == 3 && words[1].eq_ignore_ascii_case("AS")),
                    "expected FROM image [AS stage]"
                );
                alias = words.get(2).map(|name| name.to_string());
                current = Some(stage(store, words[0], &previous)?);
                number += 1;
            } else {
                let stage = current
                    .as_mut()
                    .context("Dockerfile must start with FROM")?;
                if instruction == "COPY" {
                    copy(stage, &context, &args, &filter, &previous)?;
                } else {
                    step(store, stage, &instruction, &args, &options.network)?;
                }
                stage.history.push(json!({
                    "created": timestamp(),
                    "created_by": format!("{instruction} {args}"),
                }));
            }
            Ok(())
        };
        let mut execute = execute;
        execute().with_context(|| format!("{}:{line}: {instruction}", file.display()))?;
    }
    let mut final_stage = current.context("Dockerfile has no FROM instruction")?;
    let layer = snapshot(&final_stage.root(), final_stage.directory.path())?;
    final_stage.config["rootfs"] =
        json!({"type":"layers","diff_ids":[format!("sha256:{}", digest(layer.reopen()?)?)]});
    // The builder publishes one flattened layer. Keep the step and base
    // history, but tie bytes only to the actual snapshot that is stored.
    final_stage.history.retain(Value::is_object);
    for entry in &mut final_stage.history {
        entry["empty_layer"] = json!(true);
    }
    let created = timestamp();
    final_stage.history.push(json!({
        "created": created,
        "created_by": "Bocker filesystem snapshot",
    }));
    final_stage.config["created"] = json!(created);
    final_stage.config["history"] = json!(final_stage.history);
    let config = serde_json::to_vec(&final_stage.config)?;
    let id = store.install_image(Some(&tag), &config, &[layer.path().to_owned()])?;
    Ok((tag, id))
}

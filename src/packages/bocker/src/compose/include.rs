//! What a Compose file takes from others: `include` adds whole files, and
//! `extends` the settings of one service.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_yaml_ng::{Mapping, Value};

use super::{
    canonical::clean,
    interpolate::key_text,
    merge::{self, Source},
    model::{Project, bind_source},
    variables::Variables,
};

/// The long form of an entry of `include`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Include {
    path: Value,
    #[serde(default)]
    env_file: Value,
    project_directory: Option<String>,
}

/// `extends` of a service.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extends {
    service: String,
    file: Option<String>,
}

/// The names in a field that takes one or a list.
fn names(value: &Value) -> Result<Vec<&str>> {
    let items = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Sequence(items) => items.iter().collect(),
        value => vec![value],
    };
    items
        .into_iter()
        .map(|item| item.as_str().filter(|name| !name.is_empty()))
        .collect::<Option<_>>()
        .context("expected a file or a list of files")
}

/// Reads files for a project.
#[derive(Default)]
pub struct Reader {
    /// The files that are being read, each included by the one before.
    open: Vec<PathBuf>,
    /// The variables of the secrets and configs of included files, by section
    /// and name.
    scopes: BTreeMap<(String, String), Rc<Variables>>,
}

impl Reader {
    /// Reads a file whose paths start from `directory`, with all that it
    /// takes from other files.
    pub fn read(&mut self, path: &Path, directory: &Path, variables: &Variables) -> Result<Source> {
        let mut source = Source::read(path)?;
        self.complete(&mut source, directory, variables)?;
        Ok(source)
    }

    /// Expands the variables of a file, and adds what it takes from others.
    pub fn complete(
        &mut self,
        source: &mut Source,
        directory: &Path,
        variables: &Variables,
    ) -> Result<()> {
        source.interpolate(variables)?;
        let place = source.path.display().to_string();
        if self.open.contains(&source.path) {
            let files: Vec<String> = self
                .open
                .iter()
                .chain([&source.path])
                .map(|file| file.display().to_string())
                .collect();
            bail!("include cycle: {}", files.join(" includes "));
        }
        self.open.push(source.path.clone());
        let included = self
            .include_all(&mut source.document, directory, variables)
            .context(place)?;
        if !included.is_null() {
            source.document = source.over(included)?;
        }
        self.open.pop();
        extend_all(source, directory, variables)
    }

    /// Takes `include` out of a document, and returns what it stands for.
    fn include_all(
        &mut self,
        document: &mut Value,
        directory: &Path,
        variables: &Variables,
    ) -> Result<Value> {
        let entries = document
            .as_mapping_mut()
            .and_then(|fields| fields.shift_remove("include"));
        let entries = match entries {
            None | Some(Value::Null) => return Ok(Value::Null),
            Some(Value::Sequence(entries)) => entries,
            Some(_) => bail!("include must be a list"),
        };
        let mut merged = Value::Null;
        for entry in entries {
            let entry = match entry {
                Value::Mapping(_) => serde_yaml_ng::from_value(entry).context("invalid include")?,
                path => Include {
                    path,
                    env_file: Value::Null,
                    project_directory: None,
                },
            };
            let included = self.include(&entry, directory, variables)?;
            merged = merge::documents(merged, included)?;
        }
        Ok(merged)
    }

    fn include(
        &mut self,
        entry: &Include,
        directory: &Path,
        variables: &Variables,
    ) -> Result<Value> {
        let files = names(&entry.path)
            .context("invalid include.path")?
            .into_iter()
            .map(|file| open(directory, file))
            .collect::<Result<Vec<_>>>()?;
        let first = files.first().context("include needs a path")?;
        let own = match &entry.project_directory {
            Some(own) => directory.join(own),
            None => parent(first),
        };
        let mut variables = variables.clone();
        let env_files = names(&entry.env_file).context("invalid include.env_file")?;
        if env_files.is_empty() {
            variables.add_default(&own)?;
        } else {
            let env_files: Vec<_> = env_files.iter().map(|file| directory.join(file)).collect();
            variables.add_below(&env_files)?;
        }
        let variables = Rc::new(variables);
        let mut document = Value::Null;
        for file in &files {
            let source = self.read(file, &own, &variables)?;
            document = source.over(document)?;
            if !variables.raw {
                check(&document).with_context(|| file.display().to_string())?;
            }
        }
        let Value::Mapping(fields) = &mut document else {
            return Ok(document);
        };
        // The project keeps its own.
        fields.shift_remove("name");
        fields.shift_remove("version");
        for section in ["services", "secrets", "configs"] {
            let Some(Value::Mapping(items)) = fields.get_mut(section) else {
                continue;
            };
            for (name, item) in items.iter_mut() {
                let Value::Mapping(item) = item else {
                    continue;
                };
                if section == "services" {
                    if !variables.raw {
                        fill_environment(item, &variables);
                    }
                    move_paths(item, &own);
                } else {
                    move_field(item, "file", &own);
                    self.scopes
                        .entry((section.to_owned(), key_text(name)))
                        .or_insert_with(|| variables.clone());
                }
            }
        }
        Ok(document)
    }

    /// Gives the secrets and configs of included files their variables.
    pub fn set_scopes(self, project: &mut Project) {
        for ((section, name), scope) in self.scopes {
            let place = match section.as_str() {
                "secrets" => project.secrets.get_mut(&name).map(|item| &mut item.scope),
                _ => project.configs.get_mut(&name).map(|item| &mut item.scope),
            };
            if let Some(place) = place {
                *place = Some(scope);
            }
        }
    }
}

/// Finds mistakes in an included file while its name is known.
fn check(document: &Value) -> Result<()> {
    let mut document = document.clone();
    if let Value::Mapping(fields) = &mut document {
        let services = fields.entry("services".into());
        let services = services.or_insert_with(|| Value::Mapping(Mapping::new()));
        if services.is_null() {
            *services = Value::Mapping(Mapping::new());
        }
    }
    super::project::deserialize(&document)
        .map(drop)
        .map_err(|error| anyhow::anyhow!(super::project::message(&error)))
}

/// Gives the variables that a service names without a value the ones of its
/// file. As in Docker, only `environment` gets them, and not `env_file`,
/// `label_file` or the arguments of the build.
fn fill_environment(service: &mut Mapping, variables: &Variables) {
    match service.get_mut("environment") {
        Some(Value::Mapping(entries)) => {
            for (name, value) in entries.iter_mut().filter(|(_, value)| value.is_null()) {
                if let Some(known) = variables.get(&key_text(name)) {
                    *value = known.into();
                }
            }
        }
        Some(Value::Sequence(entries)) => {
            for entry in entries {
                if let Value::String(name) = entry
                    && !name.contains('=')
                    && let Some(known) = variables.get(name)
                {
                    *name = format!("{name}={known}");
                }
            }
        }
        _ => {}
    }
}

fn parent(file: &Path) -> PathBuf {
    file.parent().unwrap_or(Path::new("/")).to_owned()
}

/// The full path of another Compose file.
fn open(directory: &Path, file: &str) -> Result<PathBuf> {
    ensure!(
        !file.contains("://") && !file.starts_with("git@"),
        "{file:?} is not a file: Bocker reads Compose files only from folders"
    );
    let path = directory.join(file);
    path.canonicalize()
        .with_context(|| format!("open {}", path.display()))
}

/// Puts the settings that services extend into them.
fn extend_all(source: &mut Source, directory: &Path, variables: &Variables) -> Result<()> {
    let Some(Value::Mapping(services)) = source.document.get("services") else {
        return Ok(());
    };
    let extending: Vec<Value> = services
        .iter()
        .filter(|(_, service)| service.get("extends").is_some())
        .map(|(name, _)| name.clone())
        .collect();
    let extended = extending
        .into_iter()
        .map(|name| {
            let service = extended(source, &name, directory, variables, &mut Vec::new())?;
            Ok((name, service))
        })
        .collect::<Result<Vec<_>>>()?;
    for (name, service) in extended {
        source.document["services"][&name] = service;
    }
    Ok(())
}

/// A service of `source` with the settings that it extends. `chain` has the
/// services that led to it.
fn extended(
    source: &Source,
    name: &Value,
    directory: &Path,
    variables: &Variables,
    chain: &mut Vec<(PathBuf, String)>,
) -> Result<Value> {
    let text = key_text(name);
    let place = || format!("service {text} in {}", source.path.display());
    let link = (source.path.clone(), text.clone());
    if chain.contains(&link) {
        let names = chain.iter().chain([&link]).map(|(_, name)| name.as_str());
        let names: Vec<&str> = names.collect();
        bail!("{}: extends itself: {}", place(), names.join(" extends "));
    }
    let mut service = source.document["services"][name].clone();
    let extends = service
        .as_mapping_mut()
        .and_then(|fields| fields.shift_remove("extends"));
    let extends = match extends {
        None | Some(Value::Null) => return Ok(service),
        Some(Value::String(service)) => Extends {
            service,
            file: None,
        },
        Some(extends) => serde_yaml_ng::from_value(extends)
            .with_context(|| format!("{}: invalid extends", place()))?,
    };
    chain.push(link);
    let base_name = Value::String(extends.service);
    let missing = |source: &Source| {
        format!(
            "{} extends {:?}, which is not a service in {}",
            place(),
            key_text(&base_name),
            source.path.display()
        )
    };
    let has = |source: &Source| {
        let services = source.document.get("services");
        services.is_some_and(|services| services.get(&base_name).is_some())
    };
    let base = match &extends.file {
        None => {
            ensure!(has(source), missing(source));
            extended(source, &base_name, directory, variables, chain)?
        }
        Some(file) => {
            let path = open(directory, file).with_context(place)?;
            let mut other = Source::read(&path)?;
            other.interpolate(variables)?;
            ensure!(has(&other), missing(&other));
            let own = parent(&path);
            let mut base = extended(&other, &base_name, &own, variables, chain)?;
            if own != directory
                && let Value::Mapping(base) = &mut base
            {
                move_paths(base, &own);
            }
            base
        }
    };
    chain.pop();
    source.over_service(name, base, service)
}

/// `directory/path` without `.` and `..`.
fn absolute(directory: &Path, path: &str) -> String {
    clean(&directory.join(path)).display().to_string()
}

/// Makes a path absolute, unless it is that already, or starts with the home
/// folder, or is a URL.
fn move_path(path: &mut Value, directory: &Path) {
    if let Value::String(text) = path
        && !text.starts_with(['/', '~'])
        && !text.contains("://")
    {
        *text = absolute(directory, text);
    }
}

fn move_field(fields: &mut Mapping, field: &str, directory: &Path) {
    if let Some(path) = fields.get_mut(field) {
        move_path(path, directory);
    }
}

/// Makes the paths of a service absolute that start from `directory`, which
/// isn't the folder of the project.
fn move_paths(service: &mut Mapping, directory: &Path) {
    for (field, value) in service.iter_mut() {
        match field.as_str() {
            Some("build") => match value {
                Value::Mapping(build) => {
                    build
                        .entry("context".into())
                        .or_insert_with(|| Value::from("."));
                    move_field(build, "context", directory);
                    move_sockets(build, directory);
                }
                context => move_path(context, directory),
            },
            Some("env_file" | "label_file") => match value {
                Value::Sequence(files) => {
                    for file in files {
                        match file {
                            Value::Mapping(file) => move_field(file, "path", directory),
                            file => move_path(file, directory),
                        }
                    }
                }
                file => move_path(file, directory),
            },
            Some("develop") => {
                let rules = value.get_mut("watch").and_then(Value::as_sequence_mut);
                for rule in rules.into_iter().flatten() {
                    if let Value::Mapping(rule) = rule {
                        move_field(rule, "path", directory);
                    }
                }
            }
            Some("volumes") => {
                for mount in value.as_sequence_mut().into_iter().flatten() {
                    move_mount(mount, directory);
                }
            }
            _ => {}
        }
    }
}

fn move_mount(mount: &mut Value, directory: &Path) {
    match mount {
        Value::String(text) => {
            if let Some((source, target)) = text.split_once(':')
                && bind_source(source)
                && source.starts_with('.')
            {
                *text = format!("{}:{target}", absolute(directory, source));
            }
        }
        Value::Mapping(mount) if mount.get("type").is_some_and(|kind| kind == "bind") => {
            move_field(mount, "source", directory);
        }
        _ => {}
    }
}

/// The sockets of `build.ssh`.
fn move_sockets(build: &mut Mapping, directory: &Path) {
    match build.get_mut("ssh") {
        Some(Value::Mapping(agents)) => {
            for (_, socket) in agents.iter_mut() {
                move_path(socket, directory);
            }
        }
        Some(Value::Sequence(agents)) => {
            for agent in agents {
                if let Value::String(text) = agent
                    && let Some((id, socket)) = text.split_once('=')
                    && !socket.starts_with(['/', '~'])
                {
                    *text = format!("{id}={}", absolute(directory, socket));
                }
            }
        }
        _ => {}
    }
}

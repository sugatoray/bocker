//! Finds, reads and checks the project of a command.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_yaml_ng::Value;

use super::{
    canonical::clean,
    cli::Compose,
    include::Reader,
    interpolate,
    merge::{self, Source},
    model::{Project, order, scalar},
    profiles,
    variables::Variables,
};
use crate::containers::RestartPolicy;

/// A project with its name, the folder its paths start from and the
/// variables it was read with.
pub struct Loaded {
    /// The files as one, with the variables replaced.
    pub document: Value,
    /// The Compose files. None are known of a project that is only a name.
    pub files: Vec<PathBuf>,
    pub directory: PathBuf,
    pub project: Project,
    /// The services whose profiles are on. `project` can have more.
    pub active: BTreeSet<String>,
    pub name: String,
    pub variables: Variables,
}

/// Finds the Compose files and the folder of the project, and reads the
/// variables that apply to them.
fn locate(options: &Compose) -> Result<(Vec<PathBuf>, PathBuf, Variables)> {
    let given = match &options.project_directory {
        Some(directory) => Some(clean(&std::path::absolute(directory)?)),
        None => None,
    };
    let mut variables = Variables::from_shell();
    variables.add_files(&options.env_files)?;
    let defaults = options.env_files.is_empty();
    let mut files = options.file.clone();
    if files.is_empty() {
        if defaults {
            variables.add_default(Path::new("."))?;
        }
        files = variables.compose_files()?;
    }
    if files.is_empty() {
        files = match &given {
            Some(directory) => merge::default_files(directory)?,
            None => merge::default_files(&std::env::current_dir()?)?,
        };
    }
    for file in &mut files {
        *file = file
            .canonicalize()
            .with_context(|| format!("open {}", file.display()))?;
    }
    let directory = match given {
        Some(directory) => directory,
        None => {
            let folder = files[0].parent();
            folder.context("Compose file has no directory")?.to_owned()
        }
    };
    if defaults {
        variables.add_default(&directory)?;
    }
    Ok((files, directory, variables))
}

/// The project's name: `-p`, then COMPOSE_PROJECT_NAME, then the last
/// `name` in the files, then the folder.
fn project_name(
    option: Option<&str>,
    sources: &[Source],
    directory: &Path,
    variables: &Variables,
) -> Result<String> {
    let mut name = option
        .map(str::to_owned)
        .or_else(|| variables.get("COMPOSE_PROJECT_NAME"))
        .filter(|name| option.is_some() || !name.is_empty());
    if name.is_none()
        && let Some(value) = sources
            .iter()
            .rev()
            .filter_map(|source| source.document.get("name"))
            .find(|value| !value.is_null() && value.as_str() != Some(""))
    {
        let mut value = value.clone();
        interpolate::tree(&mut value, &mut vec!["name".into()], variables)?;
        name = scalar(&Some(value), "name")?;
    }
    let name = name.unwrap_or_else(|| {
        directory
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
            .collect()
    });
    ensure!(
        !name.is_empty()
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name.bytes().all(|byte| byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || b"_-".contains(&byte)),
        "invalid Compose project name {name:?}"
    );
    Ok(name)
}

/// Reads the project out of an interpolated document.
pub fn deserialize(document: &Value) -> serde_yaml_ng::Result<Project> {
    // Text rather than the tree, because only the text form lets an unquoted
    // number fill a text field (`user: 1000`).
    serde_yaml_ng::from_str(&serde_yaml_ng::to_string(document)?)
}

/// An error without its line, which is one of the generated text.
pub fn message(error: &serde_yaml_ng::Error) -> String {
    let text = error.to_string();
    match text.rfind(" at line ") {
        Some(end) => text[..end].to_owned(),
        None => text,
    }
}

/// The project that the files make together. `stages` has each file with the
/// document after it was merged.
fn merged_project(stages: &[(&Source, Value)]) -> Result<Project> {
    let (_, document) = stages.last().context("no Compose file found")?;
    let error = match deserialize(document) {
        Ok(project) => return Ok(project),
        Err(error) => message(&error),
    };
    let source = stages
        .iter()
        .find(|(_, document)| deserialize(document).is_err_and(|other| message(&other) == error))
        .map_or(stages[0].0, |(source, _)| source);
    // Its line numbers belong to the generated text. Give the file's own
    // where the file has the same error.
    let error = match serde_yaml_ng::from_str::<Project>(&source.text) {
        Err(first) if message(&first) == error => first.into(),
        _ => anyhow::anyhow!(error),
    };
    Err(error.context(source.path.display().to_string()))
}

/// The project of a command that is only about the containers there are. As in
/// Docker, its name is enough where there is no Compose file, and with `-p`
/// only a file that was chosen is read.
pub fn find_project(options: &Compose) -> Result<Loaded> {
    let variables = Variables::from_shell();
    let set = |name: &str| variables.get(name).filter(|value| !value.is_empty());
    let given = options.project_name.clone().filter(|name| !name.is_empty());
    let chosen = !options.file.is_empty() || set("COMPOSE_FILE").is_some();
    let (name, error) = if given.is_some() && !chosen {
        (given, merge::NoFile.into())
    } else {
        match load_project(options) {
            Err(error) if error.is::<merge::NoFile>() => {
                (given.or_else(|| set("COMPOSE_PROJECT_NAME")), error)
            }
            result => return result,
        }
    };
    let Some(name) = name else {
        return Err(error);
    };
    Ok(Loaded {
        document: Value::Null,
        files: Vec::new(),
        directory: PathBuf::new(),
        project: serde_yaml_ng::from_str("services: {}")?,
        active: BTreeSet::new(),
        name,
        variables,
    })
}

/// Checks that the settings of the services fit together.
fn check(project: &Project) -> Result<()> {
    for (name, service) in &project.services {
        ensure!(
            service.network_mode.is_none() || service.networks.is_none(),
            "service {name} cannot set both network_mode and networks"
        );
        for network in service.network_names() {
            ensure!(
                network == "default" || project.networks.contains_key(network),
                "service {name} refers to undefined network {network:?}"
            );
        }
        service
            .attachments(project, name)
            .with_context(|| format!("service {name}"))?;
        service.check_replicas(name)?;
        if let Some(develop) = &service.develop {
            develop.check(name)?;
        }
        ensure!(
            service.image.is_some() || service.build.is_some(),
            "service {name} needs image or build"
        );
        RestartPolicy::canonical(service.restart.as_deref())
            .with_context(|| format!("service {name}"))?;
        service
            .health_options()
            .validate()
            .with_context(|| format!("service {name}"))?;
        service
            .runtime_options()
            .and_then(|options| options.validate())
            .with_context(|| format!("service {name}"))?;
        service
            .pull_policy()
            .with_context(|| format!("service {name}"))?;
        if let Some(user) = &service.user {
            crate::containers::users::validate(user).with_context(|| format!("service {name}"))?;
        }
        if let Some(build) = &service.build {
            build
                .check(name, project)
                .with_context(|| format!("build of service {name}"))?;
        }
        service
            .check_resources(project)
            .with_context(|| format!("service {name}"))?;
        for port in &service.ports {
            port.publish()
                .with_context(|| format!("invalid port in service {name}"))?;
        }
    }
    Ok(())
}

/// The files of a project as one document.
struct Read {
    files: Vec<PathBuf>,
    document: Value,
    directory: PathBuf,
    name: String,
    variables: Variables,
    /// None if the variables are still in the document.
    project: Option<Project>,
}

fn read(options: &Compose, raw: bool) -> Result<Read> {
    let (files, directory, mut variables) = locate(options)?;
    let mut sources = files
        .iter()
        .map(|file| Source::read(file))
        .collect::<Result<Vec<_>>>()?;
    let name = project_name(
        options.project_name.as_deref(),
        &sources,
        &directory,
        &variables,
    )?;
    variables.set("COMPOSE_PROJECT_NAME", &name);
    variables.raw = raw;
    let mut reader = Reader::default();
    let mut document = Value::Null;
    let mut stages = Vec::with_capacity(sources.len());
    for source in &mut sources {
        reader.complete(source, &directory, &variables)?;
        document = source.over(document)?;
        stages.push((&*source, document.clone()));
    }
    let project = if raw {
        None
    } else {
        let mut project = merged_project(&stages)?;
        reader.set_scopes(&mut project);
        project.name = Some(name.clone());
        Some(project)
    };
    Ok(Read {
        files,
        document,
        directory,
        name,
        variables,
        project,
    })
}

/// The project with its variables left in the document, and no services to
/// work with.
pub fn read_raw(options: &Compose) -> Result<Loaded> {
    let read = read(options, true)?;
    Ok(Loaded {
        document: read.document,
        files: read.files,
        active: BTreeSet::new(),
        directory: read.directory,
        project: serde_yaml_ng::from_str("services: {}")?,
        name: read.name,
        variables: read.variables,
    })
}

pub fn load_project(options: &Compose) -> Result<Loaded> {
    let Read {
        files,
        document,
        directory,
        name,
        variables,
        project,
    } = read(options, false)?;
    let mut project = project.context("the project was not read")?;
    ensure!(
        !project.services.is_empty(),
        "Compose requires at least one service"
    );
    project.settle_resources()?;
    for (name, service) in &mut project.services {
        service
            .settle(name, &variables, &directory)
            .with_context(|| format!("service {name}"))?;
        service
            .depends_on
            .check()
            .with_context(|| format!("service {name}"))?;
    }
    let check = options.command.checks_consistency();
    if check {
        self::check(&project)?;
    }
    project.select(&profiles::requested(&options.profiles, &variables));
    let active = project.services.keys().cloned().collect();
    if options.command.sees_all_services() {
        project.select(&[profiles::ALL.to_owned()]);
    } else if check {
        order(&project, &[])?;
    }
    if check {
        for (name, service) in &project.services {
            service
                .options(&|service| project.container(service))
                .and_then(|options| options.validate())
                .with_context(|| format!("service {name}"))?;
        }
    }
    Ok(Loaded {
        document,
        files,
        directory,
        project,
        active,
        name,
        variables,
    })
}

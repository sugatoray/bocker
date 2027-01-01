//! Finds, reads and checks the project of a command.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_yaml_ng::Value;

use super::{
    cli::Compose,
    interpolate,
    merge::{self, Source},
    model::{Project, bind_source, order, scalar, volume_mapping},
    profiles,
    variables::Variables,
};
use crate::containers::RestartPolicy;

/// A project with its name, the folder its paths start from and the
/// variables it was read with.
pub struct Loaded {
    pub directory: PathBuf,
    pub project: Project,
    pub name: String,
    pub variables: Variables,
}

/// Finds the Compose files, and reads the variables that apply to them.
fn locate(options: &Compose) -> Result<(Vec<PathBuf>, Variables)> {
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
        files = merge::default_files(&std::env::current_dir()?)?;
    }
    for file in &mut files {
        *file = file
            .canonicalize()
            .with_context(|| format!("open {}", file.display()))?;
    }
    if defaults {
        variables.add_default(files[0].parent().context("Compose file has no directory")?)?;
    }
    Ok((files, variables))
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
fn deserialize(document: &Value) -> serde_yaml_ng::Result<Project> {
    // Text rather than the tree, because only the text form lets an unquoted
    // number fill a text field (`user: 1000`).
    serde_yaml_ng::from_str(&serde_yaml_ng::to_string(document)?)
}

/// The project that the files make together. `stages` has each file with the
/// document after it was merged.
fn merged_project(stages: &[(&Source, Value)]) -> Result<Project> {
    let (_, document) = stages.last().context("no Compose file found")?;
    let message = |error: &serde_yaml_ng::Error| {
        let text = error.to_string();
        match text.rfind(" at line ") {
            Some(end) => text[..end].to_owned(),
            None => text,
        }
    };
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

pub fn load_project(options: &Compose) -> Result<Loaded> {
    let (files, mut variables) = locate(options)?;
    let directory = files[0]
        .parent()
        .context("Compose file has no directory")?
        .to_owned();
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
    let mut document = Value::Null;
    let mut stages = Vec::with_capacity(sources.len());
    for source in &mut sources {
        source.interpolate(&variables)?;
        document = source.over(document)?;
        stages.push((&*source, document.clone()));
    }
    let mut project = merged_project(&stages)?;
    project.name = Some(name.clone());
    ensure!(
        !project.services.is_empty(),
        "Compose requires at least one service"
    );
    for volume in project.volumes.keys() {
        ensure!(
            volume
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && volume
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
            "invalid Compose volume name {volume:?}"
        );
    }
    for (volume, config) in &project.volumes {
        if let Some(config) = config {
            config
                .options()
                .with_context(|| format!("volume {volume}"))?;
        }
    }
    for (network, options) in &project.networks {
        crate::networks::validate_name(network)
            .with_context(|| format!("Compose network {network}"))?;
        if let Some(driver) = options.as_ref().and_then(|o| o.driver.as_deref()) {
            crate::networks::check_driver(driver)
                .with_context(|| format!("Compose network {network}"))?;
        }
    }
    for (name, service) in &mut project.services {
        service
            .settle(name, &variables, &directory)
            .with_context(|| format!("service {name}"))?;
        service
            .depends_on
            .check()
            .with_context(|| format!("service {name}"))?;
    }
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
            .attachments("project", name)
            .with_context(|| format!("service {name}"))?;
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
        for mount in &service.volumes {
            let (source, _) = volume_mapping(mount)?;
            ensure!(
                bind_source(source) || project.volumes.contains_key(source),
                "service {name} refers to undefined volume {source:?}"
            );
        }
        for port in &service.ports {
            port.publish()
                .with_context(|| format!("invalid port in service {name}"))?;
        }
    }
    if options.command.sees_all_services() {
        project.select(&[profiles::ALL.to_owned()]);
    } else {
        project.select(&profiles::requested(&options.profiles, &variables));
        order(&project, &[])?;
    }
    for (name, service) in &project.services {
        service
            .options(&project)
            .and_then(|options| options.validate())
            .with_context(|| format!("service {name}"))?;
    }
    Ok(Loaded {
        directory,
        project,
        name,
        variables,
    })
}

//! `compose config`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use anyhow::{Context, Result};
use clap::Args;
use serde_yaml_ng::{Mapping, Value};

use super::{
    canonical::Form,
    cli::Compose,
    interpolate::{self, Variable, key_text},
    model::order,
    project::{Loaded, load_project, read_raw},
};
use crate::{image::reference::Reference, registry, store::Store};

const SECTIONS: [&str; 5] = ["services", "networks", "volumes", "secrets", "configs"];

#[derive(Args)]
pub struct Config {
    /// Print only these services and what they depend on
    services: Vec<String>,
    /// The format to print: yaml or json
    #[arg(long, default_value = "yaml", value_parser = ["yaml", "json"], hide_possible_values = true)]
    format: String,
    /// Only check the files
    #[arg(short, long)]
    quiet: bool,
    /// Write to FILE
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
    /// Print the names of the services
    #[arg(long = "services")]
    service_names: bool,
    /// Print the names of the volumes
    #[arg(long)]
    volumes: bool,
    /// Print the names of the networks
    #[arg(long)]
    networks: bool,
    /// Print the names of the models, which Bocker doesn't have
    #[arg(long)]
    models: bool,
    /// Print the images of the services
    #[arg(long)]
    images: bool,
    /// Print the config hash of the services, one per line: SERVICE[,SERVICE...]
    /// or "*" for all
    #[arg(long, value_name = "SERVICES")]
    hash: Option<String>,
    /// Print the names of the profiles
    #[arg(long = "profiles", id = "profile_names")]
    profiles: bool,
    /// Print the variables of the files and their defaults
    #[arg(long)]
    variables: bool,
    /// Print the variables that the files are read with
    #[arg(long)]
    environment: bool,
    /// Keep the variables in the files as they are
    #[arg(long)]
    no_interpolate: bool,
    /// Don't fill in names and defaults
    #[arg(long)]
    no_normalize: bool,
    /// Keep the paths as they are
    #[arg(long)]
    no_path_resolution: bool,
    /// Keep the env_file setting instead of its values
    #[arg(long)]
    no_env_resolution: bool,
    /// Don't check that the settings fit together
    #[arg(long)]
    pub(super) no_consistency: bool,
    /// Add the digests that the registry has to the images
    #[arg(long)]
    resolve_image_digests: bool,
    /// Print a file that only sets the images with their digests
    #[arg(long)]
    lock_image_digests: bool,
}

fn lines<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) {
    for item in items {
        println!("{item}");
    }
}

pub fn run(store: &Store, compose: &Compose, options: &Config) -> Result<()> {
    if options.variables {
        return print_variables(&read_raw(compose)?.document, options);
    }
    if options.no_interpolate {
        if !options.services.is_empty() {
            eprintln!("bocker: warning: --no-interpolate prints all services");
        }
        let loaded = read_raw(compose)?;
        let document = loaded.document.clone();
        return options.print_document(store, &loaded, document);
    }
    let mut loaded = load_project(compose)?;
    if options.profiles {
        let services = loaded.project.services.values();
        let services = services.chain(loaded.project.inactive.values());
        let names = services.flat_map(|service| service.profiles.clone());
        lines(names.collect::<BTreeSet<_>>());
        return Ok(());
    }
    if options.environment {
        lines(
            loaded
                .variables
                .all()
                .iter()
                .map(|(k, v)| format!("{k}={v}")),
        );
        return Ok(());
    }
    if let Some(names) = &options.hash {
        return print_hashes(&mut loaded, names);
    }
    // As in Docker, these are always of all services.
    let all = options.service_names || options.volumes || options.networks;
    let wanted: &[String] = if all { &[] } else { &options.services };
    loaded.project.activate(wanted);
    for service in wanted {
        loaded.project.container(service)?;
    }
    let selected: BTreeSet<String> = if options.no_consistency {
        let services = &loaded.project.services;
        let named = |name: &String| wanted.is_empty() || wanted.contains(name);
        services
            .keys()
            .filter(|name| named(name))
            .cloned()
            .collect()
    } else {
        let selected = order(&loaded.project, wanted)?;
        selected.into_iter().map(str::to_owned).collect()
    };
    let document = resolved(&mut loaded, options, &selected)?;
    options.print_document(store, &loaded, document)
}

/// Prints what `compose up` compares to find out whether a service changed.
fn print_hashes(loaded: &mut Loaded, names: &str) -> Result<()> {
    let names: BTreeSet<String> = if names == "*" {
        loaded.project.services.keys().cloned().collect()
    } else {
        names.split(',').map(str::to_owned).collect()
    };
    let named: Vec<String> = names.iter().cloned().collect();
    loaded.project.activate(&named);
    loaded.project.require(&named)?;
    for name in names {
        loaded.resolve_environment(&name)?;
        println!("{name} {}", loaded.config_hash(&name)?);
    }
    Ok(())
}

/// The document with what the rest of Compose found out about its services,
/// of which only the selected ones stay.
fn resolved(loaded: &mut Loaded, options: &Config, selected: &BTreeSet<String>) -> Result<Value> {
    let mut document = loaded.document.clone();
    let Some(Value::Mapping(services)) = document.get_mut("services") else {
        return Ok(document);
    };
    services.retain(|name, _| selected.contains(&key_text(name)));
    for (key, fields) in services.iter_mut() {
        let name = key_text(key);
        let service = loaded.project.services.get_mut(&name);
        let (Some(service), Value::Mapping(fields)) = (service, fields) else {
            continue;
        };
        let env_file = fields.get("env_file").cloned();
        if options.no_env_resolution {
            service.env_file = None;
        } else {
            fields.shift_remove("env_file");
        }
        service
            .resolve_environment(&loaded.variables, &loaded.directory)
            .with_context(|| format!("service {name}"))?;
        let mut set = |field: &str, value: Value| {
            fields.insert(field.into(), value);
        };
        set(
            "environment",
            serde_yaml_ng::to_value(&service.environment)?,
        );
        set("labels", serde_yaml_ng::to_value(&service.labels)?);
        if options.no_env_resolution
            && let Some(files) = env_file
        {
            set("env_file", files);
        }
        if !options.no_normalize {
            set("depends_on", serde_yaml_ng::to_value(&service.depends_on)?);
            set("restart", serde_yaml_ng::to_value(&service.restart)?);
            if let (Some(args), Some(Value::Mapping(build))) = (
                service.build.as_ref().and_then(|build| build.arguments()),
                fields.get_mut("build"),
            ) {
                build.insert("args".into(), serde_yaml_ng::to_value(args)?);
            }
        }
    }
    Ok(document)
}

/// The names that the services use in each of the other sections.
fn used(document: &Value) -> BTreeMap<&'static str, BTreeSet<String>> {
    let mut used: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let services = document.get("services").and_then(Value::as_mapping);
    for (_, service) in services.into_iter().flatten() {
        let sources = |value: Option<&Value>, kind: Option<&str>| -> Vec<String> {
            let items = value.and_then(Value::as_sequence).into_iter().flatten();
            items
                .filter(|item| kind.is_none() || item.get("type").and_then(Value::as_str) == kind)
                .filter_map(|item| item.get("source").map(key_text))
                .collect()
        };
        let mut add = |section, names: Vec<String>| {
            used.entry(section).or_default().extend(names);
        };
        add("volumes", sources(service.get("volumes"), Some("volume")));
        add("secrets", sources(service.get("secrets"), None));
        add("configs", sources(service.get("configs"), None));
        if let Some(build) = service.get("build") {
            add("secrets", sources(build.get("secrets"), None));
        }
        if let Some(Value::Mapping(networks)) = service.get("networks") {
            add("networks", networks.keys().map(key_text).collect());
        }
    }
    used
}

fn names(document: &Value, section: &str) -> Vec<String> {
    let section = document.get(section).and_then(Value::as_mapping);
    section
        .into_iter()
        .flat_map(Mapping::keys)
        .map(key_text)
        .collect()
}

/// Puts digests into the images. Returns the services that have one.
fn pin(store: &Store, document: &mut Value) -> Result<Mapping> {
    let mut pinned = Mapping::new();
    let services = document.get_mut("services").and_then(Value::as_mapping_mut);
    for (name, service) in services.into_iter().flatten() {
        let Some(Value::String(image)) = service.get_mut("image") else {
            continue;
        };
        if !image.contains('@') {
            let tagged = Reference::parse(image)?;
            let manifest = registry::fetch_manifest(store, image, false, false)
                .with_context(|| format!("failed to resolve the digest of {image}"))?;
            *image = format!(
                "{}/{}:{}@{}",
                tagged.registry, tagged.repository, tagged.selector, manifest.digest
            );
        }
        let image = Mapping::from_iter([("image".into(), image.as_str().into())]);
        pinned.insert(name.clone(), image.into());
    }
    Ok(pinned)
}

impl Config {
    fn print_document(&self, store: &Store, loaded: &Loaded, mut document: Value) -> Result<()> {
        let path = |path: &str| loaded.full_path(path);
        let form = Form {
            path: (!self.no_path_resolution).then_some(&path),
            normalize: !self.no_normalize,
            raw: self.no_interpolate,
        };
        let sections = document.as_mapping_mut().context("empty compose file")?;
        sections.retain(|name, _| SECTIONS.iter().any(|section| name == *section));
        for (_, service) in sections
            .get_mut("services")
            .and_then(Value::as_mapping_mut)
            .into_iter()
            .flatten()
        {
            if service.is_null() {
                *service = Mapping::new().into();
            }
            if let Value::Mapping(service) = service {
                form.service(service);
            }
        }
        let mut used = used(&document);
        let sections = document.as_mapping_mut().context("empty compose file")?;
        let default = used
            .get("networks")
            .is_some_and(|names| names.contains("default"));
        if default && form.normalize {
            let networks = sections.entry("networks".into());
            let networks = networks.or_insert_with(|| Mapping::new().into());
            if networks.is_null() {
                *networks = Mapping::new().into();
            }
            if let Value::Mapping(networks) = networks {
                networks.entry("default".into()).or_insert(Value::Null);
            }
        }
        let mut printed = Mapping::new();
        printed.insert("name".into(), loaded.name.as_str().into());
        for section in SECTIONS {
            let Some(Value::Mapping(items)) = sections.shift_remove(section) else {
                continue;
            };
            let used = used.remove(section).unwrap_or_default();
            let mut items: Vec<_> = items.into_iter().collect();
            if section != "services" {
                items.retain(|(name, _)| self.no_interpolate || used.contains(&key_text(name)));
                for (name, item) in &mut items {
                    form.resource(&loaded.name, &key_text(name), item);
                }
            }
            items.sort_by_key(|(name, _)| key_text(name));
            if !items.is_empty() || section == "services" {
                printed.insert(
                    section.into(),
                    items.into_iter().collect::<Mapping>().into(),
                );
            }
        }
        self.print(store, loaded, printed.into())
    }

    fn print(&self, store: &Store, loaded: &Loaded, mut document: Value) -> Result<()> {
        for (chosen, section) in [
            (self.service_names, "services"),
            (self.volumes, "volumes"),
            (self.networks, "networks"),
            (self.models, "models"),
        ] {
            if chosen {
                lines(names(&document, section));
                return Ok(());
            }
        }
        if self.images {
            let services = document.get("services").and_then(Value::as_mapping);
            lines(services.into_iter().flatten().map(
                |(name, service)| match service.get("image") {
                    Some(image) => key_text(image),
                    None => format!("{}-{}", loaded.name, key_text(name)),
                },
            ));
            return Ok(());
        }
        if self.resolve_image_digests || self.lock_image_digests {
            let pinned = pin(store, &mut document)?;
            if self.lock_image_digests {
                document = Mapping::from_iter([("services".into(), pinned.into())]).into();
            }
        }
        let mut text = if self.format == "json" {
            let mut text = serde_json::to_string_pretty(&json(document, self.lock_image_digests))?;
            text.push('\n');
            text
        } else {
            serde_yaml_ng::to_string(&document)?
        };
        if !self.no_interpolate {
            // Escaped, so that the output is a valid Compose file.
            text = text.replace('$', "$$");
        }
        if self.quiet {
            return Ok(());
        }
        match &self.output {
            Some(file) => {
                fs::write(file, text).with_context(|| format!("write {}", file.display()))
            }
            None => {
                print!("{text}");
                Ok(())
            }
        }
    }
}

/// As Docker prints JSON, which always has a service's command and
/// entrypoint.
fn json(mut document: Value, only_images: bool) -> Value {
    if !only_images {
        let services = document.get_mut("services").and_then(Value::as_mapping_mut);
        for (_, service) in services.into_iter().flatten() {
            if let Value::Mapping(service) = service {
                service.entry("command".into()).or_insert(Value::Null);
                service.entry("entrypoint".into()).or_insert(Value::Null);
            }
        }
    }
    document
}

fn print_variables(document: &Value, options: &Config) -> Result<()> {
    let mut variables = BTreeMap::new();
    interpolate::variables(document, &mut variables);
    if options.format == "json" {
        println!("{}", serde_json::to_string_pretty(&variables)?);
        return Ok(());
    }
    let row = |cells: [&str; 4]| {
        let [name, required, default, alternate] = cells;
        println!("{name:<19} {required:<19} {default:<19} {alternate}");
    };
    row(["NAME", "REQUIRED", "DEFAULT VALUE", "ALTERNATE VALUE"]);
    for (name, variable) in &variables {
        let Variable {
            required,
            default,
            alternate,
            ..
        } = variable;
        row([name, &required.to_string(), default, alternate]);
    }
    Ok(())
}

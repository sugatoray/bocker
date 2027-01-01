//! What a service becomes: its image, networks, volumes and container.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde_yaml_ng::Value;

use super::{
    dependencies::{self, Awaited},
    model::{
        Arguments, Environment, ExtraHosts, Healthcheck, LocalVolume, OneOrMany, Port, Project,
        Service, ServiceNetwork, ServiceNetworks, bind_source, scalar, volume_mapping,
    },
    variables::{self, Variables},
};
use crate::{
    containers::{Create, HealthOptions, Resources, RuntimeOptions},
    store::Store,
};

/// A store network a service joins, with its aliases and fixed address.
pub struct Attachment {
    pub network: String,
    pub aliases: Vec<String>,
    pub ip: Option<std::net::Ipv4Addr>,
}

impl Service {
    /// Puts the values of `env_file` and of variables named without a value
    /// into `environment`.
    pub fn resolve_environment(&mut self, variables: &Variables, directory: &Path) -> Result<()> {
        let mut environment = self.environment.entries(variables)?;
        if let Some(files) = self.env_file.take() {
            let files = files
                .paths()
                .into_iter()
                .map(|(path, required)| (directory.join(path), required))
                .collect();
            for (key, value) in variables::service_files(variables, files, &environment)? {
                environment.entry(key).or_insert(Some(value));
            }
        }
        self.environment = Environment::Mapping(
            environment
                .into_iter()
                .map(|(key, value)| (key, value.map_or(Value::Null, Value::String)))
                .collect(),
        );
        Ok(())
    }

    pub fn runtime_options(&self) -> Result<RuntimeOptions> {
        Ok(RuntimeOptions {
            resources: Resources {
                memory: scalar(&self.mem_limit, "mem_limit")?,
                cpus: scalar(&self.cpus, "cpus")?,
                pids_limit: self.pids_limit,
                ..Default::default()
            },
            cap_add: self.cap_add.clone(),
            cap_drop: self.cap_drop.clone(),
            privileged: self.privileged,
            security_opt: self.security_opt.clone(),
            read_only: self.read_only,
            ..Default::default()
        })
    }

    pub fn health_options(&self) -> HealthOptions {
        self.healthcheck
            .as_ref()
            .map(Healthcheck::options)
            .unwrap_or_default()
    }

    pub fn image(&self, project: &str, name: &str) -> String {
        self.image
            .clone()
            .unwrap_or_else(|| format!("{project}-{name}:latest"))
    }

    pub fn name(&self, project: &str, name: &str) -> String {
        self.container_name
            .clone()
            .unwrap_or_else(|| format!("{project}-{name}-1"))
    }

    /// The networks a service joins, in declaration order. A service with
    /// neither `networks` nor `network_mode` joins the project default.
    pub fn attachments(&self, project: &str, name: &str) -> Result<Vec<Attachment>> {
        if self.network_mode.is_some() {
            return Ok(Vec::new());
        }
        let networks: Vec<(String, ServiceNetwork)> = match &self.networks {
            None => vec![("default".into(), ServiceNetwork::default())],
            Some(ServiceNetworks::List(names)) => names
                .iter()
                .map(|n| (n.clone(), ServiceNetwork::default()))
                .collect(),
            Some(ServiceNetworks::Map(map)) => map
                .iter()
                .map(|(n, options)| (n.clone(), options.clone().unwrap_or_default()))
                .collect(),
        };
        networks
            .into_iter()
            .map(|(network, options)| {
                Ok(Attachment {
                    network: format!("{project}_{network}"),
                    aliases: std::iter::once(name.to_owned())
                        .chain(options.aliases)
                        .collect(),
                    ip: options
                        .ipv4_address
                        .as_deref()
                        .map(crate::networks::parse_ip)
                        .transpose()?,
                })
            })
            .collect()
    }

    pub fn network_names(&self) -> Vec<&str> {
        match &self.networks {
            None if self.network_mode.is_none() => vec!["default"],
            None => Vec::new(),
            Some(ServiceNetworks::List(names)) => names.iter().map(String::as_str).collect(),
            Some(ServiceNetworks::Map(map)) => map.keys().map(String::as_str).collect(),
        }
    }

    pub fn create(
        &self,
        project: &str,
        name: &str,
        directory: &Path,
        store: &Store,
        volumes: &BTreeMap<String, Option<LocalVolume>>,
    ) -> Result<Create> {
        let mut command = self
            .command
            .as_ref()
            .map(Arguments::argv)
            .transpose()?
            .unwrap_or_default();
        let entry = self.entrypoint.as_ref().map(Arguments::argv).transpose()?;
        let entrypoint = entry.map(|mut entry| {
            if entry.is_empty() {
                return String::new();
            }
            let first = entry.remove(0);
            entry.append(&mut command);
            command = entry;
            first
        });
        let mut mounts = Vec::with_capacity(self.volumes.len());
        for mount in &self.volumes {
            let (source, target) = volume_mapping(mount)?;
            let source = if bind_source(source) {
                directory.join(source).display().to_string()
            } else {
                let options = match volumes.get(source) {
                    Some(Some(volume)) => volume.options()?,
                    _ => BTreeMap::new(),
                };
                project_volume(store, project, source, options)?
            };
            mounts.push(format!("{source}:{target}"));
        }
        let mut attachments = self.attachments(project, name)?;
        let primary = (!attachments.is_empty()).then(|| attachments.remove(0));
        let network = match (&primary, self.network_mode.as_deref()) {
            (Some(primary), _) => primary.network.as_str(),
            (None, Some(mode)) => {
                ensure!(
                    matches!(mode, "none" | "host"),
                    "unsupported network_mode {mode}"
                );
                mode
            }
            (None, None) => "none",
        };
        Ok(Create {
            name: Some(self.name(project, name)),
            env: self.environment.vars()?,
            workdir: self.working_dir.clone(),
            entrypoint,
            network: network.into(),
            network_aliases: primary
                .as_ref()
                .map(|p| p.aliases.clone())
                .unwrap_or_default(),
            ip: primary.as_ref().and_then(|p| p.ip),
            publish: self
                .ports
                .iter()
                .map(Port::publish)
                .collect::<Result<_>>()?,
            mounts,
            restart: self.restart.clone(),
            health: self.health_options(),
            runtime: self.runtime_options()?,
            user: self.user.clone(),
            group_add: self
                .group_add
                .iter()
                .map(|group| scalar(&Some(group.clone()), "group_add"))
                .collect::<Result<Option<Vec<_>>>>()?
                .unwrap_or_default(),
            dns: OneOrMany::values(&self.dns)
                .iter()
                .map(|server| {
                    crate::networks::files::parse_dns(server)
                        .map_err(|error| anyhow::anyhow!("invalid Compose dns value: {error}"))
                })
                .collect::<Result<_>>()?,
            dns_search: OneOrMany::values(&self.dns_search),
            dns_options: self.dns_opt.clone(),
            add_hosts: ExtraHosts::entries(&self.extra_hosts)?,
            project: Some(project.to_owned()),
            image: self.image(project, name),
            command,
            ..Default::default()
        })
    }
}

/// Returns the store volume `<project>_<volume>` for a Compose volume,
/// creating it and moving in data from the legacy `volumes/<project>/<volume>`
/// directory on first use.
fn project_volume(
    store: &Store,
    project: &str,
    volume: &str,
    options: BTreeMap<String, String>,
) -> Result<String> {
    let name = format!("{project}_{volume}");
    let labels = BTreeMap::from([
        ("com.docker.compose.project".to_owned(), project.to_owned()),
        ("com.docker.compose.volume".to_owned(), volume.to_owned()),
    ]);
    let _lock = store.lock()?;
    let (created, new) = store.ensure_volume(Some(&name), labels, options.clone())?;
    // A volume's options are fixed when it is created.
    ensure!(
        new || created.options == options,
        "volume {name} exists with other driver options; remove it (bocker compose down --volumes, or bocker volume rm {name}) to create it from the Compose file"
    );
    let legacy_root = store.root.join("volumes").join(project);
    let legacy = legacy_root.join(volume);
    if legacy.is_dir() && !legacy_root.join("volume.json").exists() {
        if fs::read_dir(&created.mountpoint)?.next().is_none() {
            for entry in fs::read_dir(&legacy)? {
                let entry = entry?;
                fs::rename(entry.path(), created.mountpoint.join(entry.file_name()))
                    .with_context(|| format!("migrate Compose volume {volume}"))?;
            }
        }
        fs::remove_dir_all(&legacy)?;
        // Leave the project directory if other legacy volumes remain.
        let _ = fs::remove_dir(&legacy_root);
    }
    Ok(name)
}

/// Waits for the dependencies of `service` that have a condition.
pub fn await_dependencies(
    store: &Store,
    project: &Project,
    name: &str,
    service: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let awaited = project.services[service]
        .depends_on
        .needs()
        .into_iter()
        .filter_map(|need| {
            Some(Awaited {
                service: need.service.to_owned(),
                container: project.services.get(need.service)?.name(name, need.service),
                condition: need.condition?,
                required: need.required,
            })
        })
        .collect();
    dependencies::wait(store, awaited, cancelled)
}

/// Creates the project's networks that `services` use, keeping existing ones.
pub fn ensure_networks(
    store: &Store,
    project: &Project,
    name: &str,
    services: &[&str],
) -> Result<()> {
    let used: BTreeSet<&str> = services
        .iter()
        .flat_map(|service| project.services[*service].network_names())
        .collect();
    let _lock = store.lock()?;
    for network in used {
        let full = format!("{name}_{network}");
        if store.find_network(&full).is_ok() {
            continue;
        }
        let options = project.networks.get(network).and_then(Option::as_ref);
        let mut labels = options.map(|o| o.labels.clone()).unwrap_or_default();
        labels.insert("com.docker.compose.project".into(), name.into());
        labels.insert("com.docker.compose.network".into(), network.into());
        store.create_network(
            &full,
            crate::networks::NewNetwork {
                driver: "bridge".into(),
                labels,
                internal: options.is_some_and(|o| o.internal),
                attachable: options.is_some_and(|o| o.attachable),
                ..Default::default()
            },
        )?;
        eprintln!("Network {full} Created");
    }
    Ok(())
}

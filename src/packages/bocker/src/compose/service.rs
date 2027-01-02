//! What a service becomes: its image, networks, volumes and container.

use std::{cmp::Reverse, path::Path};

use anyhow::{Result, ensure};
use serde_yaml_ng::Value;

use super::{
    dependencies::{self, Awaited},
    model::{
        Arguments, Environment, ExtraHosts, Healthcheck, OneOrMany, Port, Project, Service,
        ServiceNetwork, ServiceNetworks, scalar,
    },
    project::Loaded,
    variables::{self, Variables},
};
use crate::{
    containers::{Create, HealthOptions},
    networks::mac::Mac,
    store::Store,
};

/// A store network a service joins, with its aliases and fixed address.
pub struct Attachment {
    pub network: String,
    pub aliases: Vec<String>,
    pub ip: Option<std::net::Ipv4Addr>,
    pub mac: Option<Mac>,
    pub gw_priority: i64,
}

impl Service {
    /// Puts the values of `env_file` and of variables named without a value
    /// into `environment`, and into the arguments of the build.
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
        if let Some(build) = &mut self.build {
            build.resolve(variables)?;
        }
        self.environment = Environment::Mapping(
            environment
                .into_iter()
                .map(|(key, value)| (key, value.map_or(Value::Null, Value::String)))
                .collect(),
        );
        Ok(())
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

    /// The name of the service's container with this number.
    pub fn name(&self, project: &str, name: &str, number: u32) -> String {
        self.container_name
            .clone()
            .unwrap_or_else(|| format!("{project}-{name}-{number}"))
    }

    /// The networks a service joins, by priority and then in declaration
    /// order. A service with
    /// neither `networks` nor `network_mode` joins the project default.
    pub fn attachments(&self, project: &Project, name: &str) -> Result<Vec<Attachment>> {
        if self.network_mode.is_some() {
            return Ok(Vec::new());
        }
        let mut networks: Vec<(String, ServiceNetwork)> = match &self.networks {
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
        networks.sort_by_key(|(_, options)| Reverse(options.priority.unwrap_or(0)));
        // The address of the service itself is for its first network.
        if let Some((_, first)) = networks.first_mut()
            && first.mac_address.is_none()
        {
            first.mac_address.clone_from(&self.mac_address);
        }
        networks
            .into_iter()
            .map(|(network, options)| {
                Ok(Attachment {
                    network: project.network_name(&network),
                    aliases: std::iter::once(name.to_owned())
                        .chain(options.aliases)
                        .collect(),
                    ip: options
                        .ipv4_address
                        .as_deref()
                        .map(crate::networks::parse_ip)
                        .transpose()?,
                    mac: options.mac_address.map(|mac| mac.parse()).transpose()?,
                    gw_priority: options.gw_priority.unwrap_or(0),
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

    /// The options of the service's container with this number.
    pub fn create(
        &self,
        store: &Store,
        loaded: &Loaded,
        name: &str,
        number: u32,
    ) -> Result<Create> {
        let project = loaded.name.as_str();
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
        let [mounts, mount_specs] = self.mounts(store, loaded)?;
        let mut attachments = self.attachments(&loaded.project, name)?;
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
        let options = self.options(&|service| loaded.first_container(store, service))?;
        Ok(Create {
            name: Some(self.name(project, name, number)),
            env: self.environment.vars()?,
            workdir: self.working_dir.clone(),
            entrypoint,
            network: network.into(),
            network_aliases: primary
                .as_ref()
                .map(|p| p.aliases.clone())
                .unwrap_or_default(),
            ip: primary.as_ref().and_then(|p| p.ip),
            mac_address: primary.as_ref().map_or(options.mac_address, |p| p.mac),
            gw_priority: primary.as_ref().map_or(0, |p| p.gw_priority),
            publish: self
                .ports
                .iter()
                .map(Port::publish)
                .collect::<Result<_>>()?,
            mounts,
            mount_specs,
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
            ..options
        })
    }
}

/// Waits for the dependencies of `service` that have a condition: for all
/// containers of each.
pub fn await_dependencies(
    store: &Store,
    loaded: &Loaded,
    service: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let services = &loaded.project.services;
    let needs = services[service].depends_on.needs();
    if needs.iter().all(|need| need.condition.is_none()) {
        return Ok(());
    }
    let existing = loaded.service_containers(store)?;
    let mut awaited = Vec::new();
    for need in needs {
        let (Some(condition), Some(config)) = (need.condition, services.get(need.service)) else {
            continue;
        };
        let containers = match existing.get(need.service) {
            Some(found) => found.iter().map(|one| one.record.name.clone()).collect(),
            None if config.replicas() == 0 => Vec::new(),
            // It is gone, which the wait says.
            None => vec![loaded.container(need.service, 1)],
        };
        awaited.extend(containers.into_iter().map(|container| Awaited {
            service: need.service.to_owned(),
            container,
            condition,
            required: need.required,
        }));
    }
    dependencies::wait(store, awaited, cancelled)
}

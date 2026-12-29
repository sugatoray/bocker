mod dependencies;
mod dotenv;
mod extensions;
mod interpolate;
mod merge;
mod profiles;
mod variables;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use dependencies::{Awaited, Dependencies};
use merge::Source;
use variables::Variables;

use crate::{
    builder::{self, Build},
    containers::ports::PortSpec,
    containers::{Create, HealthOptions, Resources, RestartPolicy, RuntimeOptions},
    registry,
    store::Store,
};

#[derive(Args)]
pub struct Compose {
    /// Read the project from FILE; repeat it to merge later files over it
    #[arg(short, long, global = true)]
    file: Vec<PathBuf>,
    #[arg(short = 'p', long, global = true)]
    project_name: Option<String>,
    /// Read variables from FILE instead of the project's .env file
    #[arg(long = "env-file", value_name = "FILE", global = true)]
    env_files: Vec<PathBuf>,
    /// Turn on the services of a profile, or of all of them with *
    #[arg(long = "profile", value_name = "NAME", global = true)]
    profiles: Vec<String>,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Validate and print the project configuration
    Config,
    /// Build the project's buildable services
    Build,
    /// Pull the project's service images
    Pull,
    /// Create and start the services
    Up {
        #[arg(short, long)]
        detach: bool,
        #[arg(long)]
        build: bool,
        #[arg(long)]
        force_recreate: bool,
        services: Vec<String>,
    },
    /// Stop and remove the project's containers
    Down {
        #[arg(short = 'v', long)]
        volumes: bool,
    },
    /// List the project's containers
    Ps,
    /// Display service output
    Logs { services: Vec<String> },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Project {
    name: Option<String>,
    version: Option<String>,
    services: BTreeMap<String, Service>,
    /// Services whose profiles are off.
    #[serde(skip)]
    inactive: BTreeMap<String, Service>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    volumes: BTreeMap<String, Option<LocalVolume>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    networks: BTreeMap<String, Option<ProjectNetwork>>,
}

/// A top-level Compose network, created as `<project>_<name>`.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectNetwork {
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    internal: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    attachable: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    labels: BTreeMap<String, String>,
}

/// A service's networks, in list or map form.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum ServiceNetworks {
    List(Vec<String>),
    Map(BTreeMap<String, Option<ServiceNetwork>>),
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ServiceNetwork {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ipv4_address: Option<String>,
}

/// A store network a service joins, with its aliases and fixed address.
struct Attachment {
    network: String,
    aliases: Vec<String>,
    ip: Option<std::net::Ipv4Addr>,
}

/// A top-level Compose volume, created as `<project>_<name>`. The local
/// driver's options make a host-folder volume (`type: none`, `o: bind`,
/// `device: /PATH`), as `volume create -o` does.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct LocalVolume {
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    driver_opts: BTreeMap<String, String>,
}

impl LocalVolume {
    /// Checked driver options, empty for a plain volume.
    fn options(&self) -> Result<BTreeMap<String, String>> {
        if let Some(driver) = &self.driver {
            ensure!(driver == "local", "unsupported volume driver {driver:?}");
        }
        crate::volumes::local_options(self.driver_opts.clone())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Service {
    image: Option<String>,
    build: Option<BuildSpec>,
    command: Option<Arguments>,
    entrypoint: Option<Arguments>,
    working_dir: Option<String>,
    environment: Environment,
    #[serde(skip_serializing_if = "Option::is_none")]
    env_file: Option<EnvFiles>,
    ports: Vec<Port>,
    volumes: Vec<String>,
    depends_on: Dependencies,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    profiles: Vec<String>,
    container_name: Option<String>,
    network_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    networks: Option<ServiceNetworks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    healthcheck: Option<Healthcheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mem_limit: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpus: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pids_limit: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    read_only: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cap_add: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cap_drop: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    privileged: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    security_opt: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    group_add: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dns: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dns_search: Option<OneOrMany>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    dns_opt: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extra_hosts: Option<ExtraHosts>,
}

/// A Compose value written as one string or a list of them.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn values(value: &Option<Self>) -> Vec<String> {
        match value {
            None => Vec::new(),
            Some(Self::One(text)) => vec![text.clone()],
            Some(Self::Many(list)) => list.clone(),
        }
    }
}

/// `extra_hosts` as `HOST:IP` entries or a `HOST: IP` mapping.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum ExtraHosts {
    List(Vec<String>),
    Map(serde_yaml_ng::Mapping),
}

impl ExtraHosts {
    fn entries(value: &Option<Self>) -> Result<Vec<String>> {
        match value {
            None => Ok(Vec::new()),
            Some(Self::List(list)) => Ok(list.clone()),
            Some(Self::Map(map)) => map
                .iter()
                .map(|(host, ip)| {
                    let host = scalar(&Some(host.clone()), "extra_hosts")?.unwrap_or_default();
                    let ip = scalar(&Some(ip.clone()), "extra_hosts")?.unwrap_or_default();
                    Ok(format!("{host}={ip}"))
                })
                .collect(),
        }
    }
}

fn scalar(value: &Option<Value>, key: &str) -> Result<Option<String>> {
    value
        .as_ref()
        .map(|value| match value {
            Value::String(text) => Ok(text.clone()),
            Value::Number(number) => Ok(number.to_string()),
            _ => bail!("invalid Compose {key} value"),
        })
        .transpose()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Healthcheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    test: Option<Arguments>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interval: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retries: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_period: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    disable: bool,
}

impl Healthcheck {
    fn options(&self) -> HealthOptions {
        let test = match &self.test {
            Some(Arguments::String(script)) => Some(vec!["CMD-SHELL".into(), script.clone()]),
            Some(Arguments::Words(words)) => Some(words.clone()),
            None => None,
        };
        if self.disable || test.as_deref() == Some(&["NONE".to_owned()][..]) {
            return HealthOptions {
                no_healthcheck: true,
                ..Default::default()
            };
        }
        HealthOptions {
            test,
            health_interval: self.interval.clone(),
            health_timeout: self.timeout.clone(),
            health_retries: self.retries,
            health_start_period: self.start_period.clone(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum BuildSpec {
    Context(PathBuf),
    Options {
        context: PathBuf,
        dockerfile: Option<PathBuf>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Arguments {
    Words(Vec<String>),
    String(String),
}

impl Arguments {
    fn argv(&self) -> Result<Vec<String>> {
        match self {
            Self::Words(args) => Ok(args.clone()),
            Self::String(text) => Ok(shell_words::split(text)?),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Environment {
    Mapping(BTreeMap<String, Value>),
    List(Vec<String>),
}

impl Default for Environment {
    fn default() -> Self {
        Self::Mapping(BTreeMap::new())
    }
}

impl Environment {
    /// The variables by name. One without a value takes it from the project's
    /// variables, and stays none if it is unset there too.
    fn entries(&self, variables: &Variables) -> Result<BTreeMap<String, Option<String>>> {
        match self {
            Self::List(entries) => Ok(entries
                .iter()
                .map(|entry| match entry.split_once('=') {
                    Some((key, value)) => (key.to_owned(), Some(value.to_owned())),
                    None => (entry.clone(), variables.get(entry)),
                })
                .collect()),
            Self::Mapping(entries) => entries
                .iter()
                .map(|(key, value)| {
                    let value = match value {
                        Value::Null => variables.get(key),
                        Value::String(value) => Some(value.clone()),
                        Value::Bool(value) => Some(value.to_string()),
                        Value::Number(value) => Some(value.to_string()),
                        _ => bail!("invalid Compose environment value for {key}"),
                    };
                    Ok((key.clone(), value))
                })
                .collect(),
        }
    }

    /// `-e` options. A variable that stayed unset is a name alone, which
    /// removes the image's value.
    fn vars(&self) -> Result<Vec<String>> {
        Ok(self
            .entries(&Variables::default())?
            .into_iter()
            .map(|(key, value)| match value {
                Some(value) => format!("{key}={value}"),
                None => key,
            })
            .collect())
    }
}

/// `env_file`: one path, or a list of paths and `{path, required}` entries.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum EnvFiles {
    One(PathBuf),
    Many(Vec<EnvFile>),
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum EnvFile {
    Path(PathBuf),
    Options(EnvFileOptions),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EnvFileOptions {
    path: PathBuf,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

impl EnvFiles {
    /// The files and whether each must exist.
    fn paths(&self) -> Vec<(&Path, bool)> {
        match self {
            Self::One(path) => vec![(path, true)],
            Self::Many(files) => files
                .iter()
                .map(|file| match file {
                    EnvFile::Path(path) => (path.as_path(), true),
                    EnvFile::Options(options) => (options.path.as_path(), options.required),
                })
                .collect(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Port {
    Short(String),
    Number(u16),
}

impl Port {
    fn publish(&self) -> Result<PortSpec> {
        let text = match self {
            Self::Short(text) => text.clone(),
            Self::Number(port) => port.to_string(),
        };
        text.parse()
    }
}

fn visit<'a>(
    project: &'a Project,
    name: &'a str,
    visiting: &mut BTreeSet<&'a str>,
    visited: &mut BTreeSet<&'a str>,
    order: &mut Vec<&'a str>,
) -> Result<()> {
    if visited.contains(name) {
        return Ok(());
    }
    ensure!(visiting.insert(name), "Compose dependency cycle at {name}");
    let service = project
        .services
        .get(name)
        .with_context(|| format!("unknown service {name}"))?;
    for need in service.depends_on.needs() {
        if !project.services.contains_key(need.service) {
            ensure!(
                !need.required && project.inactive.contains_key(need.service),
                "service {name:?} depends on undefined service {:?}: invalid compose project",
                need.service
            );
            continue;
        }
        visit(project, need.service, visiting, visited, order)?;
    }
    visiting.remove(name);
    visited.insert(name);
    order.push(name);
    Ok(())
}

fn order<'a>(project: &'a Project, selected: &'a [String]) -> Result<Vec<&'a str>> {
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    let roots: Vec<_> = if selected.is_empty() {
        project.services.keys().collect()
    } else {
        selected.iter().collect()
    };
    for name in roots {
        visit(project, name, &mut visiting, &mut visited, &mut order)?;
    }
    Ok(order)
}

impl Service {
    /// Puts the values of `env_file` and of variables named without a value
    /// into `environment`.
    fn resolve_environment(&mut self, variables: &Variables, directory: &Path) -> Result<()> {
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

    fn runtime_options(&self) -> Result<RuntimeOptions> {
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

    fn health_options(&self) -> HealthOptions {
        self.healthcheck
            .as_ref()
            .map(Healthcheck::options)
            .unwrap_or_default()
    }

    fn image(&self, project: &str, name: &str) -> String {
        self.image
            .clone()
            .unwrap_or_else(|| format!("{project}-{name}:latest"))
    }

    fn name(&self, project: &str, name: &str) -> String {
        self.container_name
            .clone()
            .unwrap_or_else(|| format!("{project}-{name}-1"))
    }

    fn build(&self, store: &Store, directory: &Path, project: &str, name: &str) -> Result<()> {
        if let Some(spec) = &self.build {
            let (context, dockerfile) = match spec {
                BuildSpec::Context(context) => (directory.join(context), None),
                BuildSpec::Options {
                    context,
                    dockerfile,
                } => {
                    let context = directory.join(context);
                    let file = dockerfile.as_ref().map(|file| context.join(file));
                    (context, file)
                }
            };
            let image = builder::build(
                store,
                &Build {
                    tag: vec![self.image(project, name)],
                    file: dockerfile,
                    network: "none".into(),
                    context,
                    ..Default::default()
                },
            )?;
            println!("Built {image}");
        }
        Ok(())
    }

    /// The networks a service joins, in declaration order. A service with
    /// neither `networks` nor `network_mode` joins the project default.
    fn attachments(&self, project: &str, name: &str) -> Result<Vec<Attachment>> {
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

    fn network_names(&self) -> Vec<&str> {
        match &self.networks {
            None if self.network_mode.is_none() => vec!["default"],
            None => Vec::new(),
            Some(ServiceNetworks::List(names)) => names.iter().map(String::as_str).collect(),
            Some(ServiceNetworks::Map(map)) => map.keys().map(String::as_str).collect(),
        }
    }

    fn create(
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
fn await_dependencies(store: &Store, project: &Project, name: &str, service: &str) -> Result<()> {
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
    dependencies::wait(store, awaited)
}

/// Creates the project's networks that `services` use, keeping existing ones.
fn ensure_networks(store: &Store, project: &Project, name: &str, services: &[&str]) -> Result<()> {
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

fn volume_mapping(mount: &str) -> Result<(&str, &str)> {
    mount
        .split_once(':')
        .context("Compose volume must specify a source and a destination")
}

fn bind_source(source: &str) -> bool {
    source.starts_with('.') || source.starts_with('/')
}

/// A project with its name, the folder its paths start from and the
/// variables it was read with.
struct Loaded {
    directory: PathBuf,
    project: Project,
    name: String,
    variables: Variables,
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

fn load_project(options: &Compose) -> Result<Loaded> {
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
            .runtime_options()?
            .validate()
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
    // `down` and `ps` are about the containers there are, whatever profiles
    // they were started with.
    if matches!(options.command, Action::Down { .. } | Action::Ps) {
        project.select(&[profiles::ALL.to_owned()]);
    } else {
        project.select(&profiles::requested(&options.profiles, &variables));
        order(&project, &[])?;
    }
    Ok(Loaded {
        directory,
        project,
        name,
        variables,
    })
}

/// Runs a Compose command and returns its exit status.
pub fn run(store: &Store, options: Compose) -> Result<i32> {
    match execute(store, options) {
        Ok(()) => Ok(0),
        // As in Docker, where 1 also says that the project itself failed.
        Err(error) if error.is::<dependencies::Failed>() => {
            eprintln!("bocker: {error:#}");
            Ok(1)
        }
        Err(error) => Err(error),
    }
}

fn execute(store: &Store, options: Compose) -> Result<()> {
    let Loaded {
        directory,
        mut project,
        name,
        variables,
    } = load_project(&options)?;
    let volumes_root = store.root.join("volumes").join(&name);
    let _project_lock = if matches!(&options.command, Action::Up { .. } | Action::Down { .. }) {
        let directory = store.root.join("compose");
        fs::create_dir_all(&directory)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(&name))?;
        FileExt::lock_exclusive(&file)?;
        Some(file)
    } else {
        None
    };
    match options.command {
        Action::Config => {
            for (name, service) in &mut project.services {
                service
                    .resolve_environment(&variables, &directory)
                    .with_context(|| format!("service {name}"))?;
            }
            // Escaped, so that the output is a valid Compose file.
            print!("{}", serde_yaml_ng::to_string(&project)?.replace('$', "$$"));
        }
        Action::Build => {
            for service in order(&project, &[])? {
                project.services[service].build(store, &directory, &name, service)?;
            }
        }
        Action::Pull => {
            for (service, config) in &project.services {
                if let Some(image) = &config.image {
                    println!(
                        "{service}: Pulled {}",
                        registry::pull(store, image, false, None)?
                    );
                }
            }
        }
        Action::Up {
            detach,
            build,
            force_recreate,
            services,
        } => {
            ensure!(
                detach,
                "use compose up -d to start services in the background"
            );
            project.activate(&services);
            let selected: Vec<String> = order(&project, &services)?
                .into_iter()
                .map(str::to_owned)
                .collect();
            ensure!(!selected.is_empty(), "no service selected");
            for service in &selected {
                project
                    .services
                    .get_mut(service)
                    .context("unknown service")?
                    .resolve_environment(&variables, &directory)
                    .with_context(|| format!("service {service}"))?;
            }
            let existing: BTreeSet<_> = store
                .project_containers(&name)?
                .into_iter()
                .map(|c| c.name)
                .collect();
            let mut created = Vec::new();
            ensure_networks(store, &project, &name, &order(&project, &services)?)?;
            let start = (|| -> Result<()> {
                for service in order(&project, &services)? {
                    let config = &project.services[service];
                    let options =
                        config.create(&name, service, &directory, store, &project.volumes)?;
                    let container = options
                        .name
                        .as_deref()
                        .expect("Compose sets a container name");
                    if existing.contains(container) {
                        if force_recreate || build {
                            store.stop(container, Duration::from_secs(1))?;
                            store.remove(container)?;
                        } else {
                            await_dependencies(store, &project, &name, service)?;
                            let record = store.resolve_container(container)?;
                            if store.state(&record.key)?["status"] != "running" {
                                ensure!(
                                    store.start(container, true, false)?.success(),
                                    "could not start {container}; see compose logs"
                                );
                            }
                            println!("{container}");
                            continue;
                        }
                    }
                    if config.build.is_some()
                        && (build || store.index()?.lookup(&options.image)?.is_none())
                    {
                        config.build(store, &directory, &name, service)?;
                    }
                    registry::ensure_image(store, &options.image, options.pull, false, None)?;
                    let container = store.create(&options, None)?;
                    created.push(container.clone());
                    for extra in config.attachments(&name, service)?.into_iter().skip(1) {
                        store.connect_network(
                            &extra.network,
                            &container,
                            extra.aliases,
                            extra.ip,
                        )?;
                    }
                    await_dependencies(store, &project, &name, service)?;
                    ensure!(
                        store.start(&container, true, false)?.success(),
                        "could not start {container}; see compose logs"
                    );
                    println!("{container}");
                }
                Ok(())
            })();
            if start.is_err() {
                for container in created.iter().rev() {
                    if store.resolve_container(container).is_err() {
                        continue; // Someone else removed it.
                    }
                    let _ = store.stop(container, Duration::from_secs(1));
                    if let Err(error) = store.remove(container) {
                        eprintln!("bocker: could not roll back {container}: {error:#}");
                    }
                }
            }
            start?;
        }
        Action::Down { volumes } => {
            let existing: BTreeSet<_> = store
                .project_containers(&name)?
                .into_iter()
                .map(|c| c.name)
                .collect();
            // A service that could never start must not keep the others up.
            let services = order(&project, &[])
                .unwrap_or_else(|_| project.services.keys().map(String::as_str).collect());
            let known = services
                .iter()
                .rev()
                .map(|service| project.services[*service].name(&name, service))
                .collect::<Vec<_>>();
            for container in known
                .iter()
                .filter(|container| existing.contains(*container))
                .chain(
                    existing
                        .iter()
                        .filter(|container| !known.contains(container)),
                )
            {
                store.stop(container, Duration::from_secs(1))?;
                store.remove(container)?;
            }
            {
                let _lock = store.lock()?;
                for network in store.networks()? {
                    if network.labels.get("com.docker.compose.project") == Some(&name)
                        && network.containers.is_empty()
                    {
                        store.remove_network_locked(&network)?;
                        eprintln!("Network {} Removed", network.name);
                    }
                }
            }
            if volumes {
                let _lock = store.lock()?;
                let users = store.volume_users()?;
                for volume in store.volumes()? {
                    if volume.labels.get("com.docker.compose.project") == Some(&name)
                        && !users.contains_key(&volume.name)
                    {
                        store.remove_volume_locked(&volume.name)?;
                    }
                }
                if volumes_root.is_dir() && !volumes_root.join("volume.json").exists() {
                    fs::remove_dir_all(&volumes_root)?;
                }
            }
        }
        Action::Ps => {
            println!("NAME\tIMAGE\tSTATUS");
            for record in store.project_containers(&name)? {
                let state = store.state(&record.key)?;
                println!(
                    "{}\t{}\t{}",
                    record.name,
                    record.image,
                    state["status"].as_str().unwrap_or("unknown")
                );
            }
        }
        Action::Logs { services } => {
            project.activate(&services);
            let existing: BTreeSet<_> = store
                .project_containers(&name)?
                .into_iter()
                .map(|c| c.name)
                .collect();
            let selected = if services.is_empty() {
                project.services.keys().cloned().collect()
            } else {
                services
            };
            for service in selected {
                let config = project
                    .services
                    .get(&service)
                    .with_context(|| format!("unknown service {service}"))?;
                let container = config.name(&name, &service);
                if existing.contains(&container) {
                    println!("==> {service} <==");
                    store.logs(&container, false)?;
                }
            }
        }
    }
    Ok(())
}

//! User-defined networks under `<store>/networks/<name>.json`, IP address
//! management, and container membership. The network holder (`holder`)
//! connects running members and answers their names; `wiring` joins
//! containers to it at each start.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind, Write},
    net::{IpAddr, Ipv4Addr},
};

mod dns;
pub mod files;
pub mod holder;
mod netlink;
pub mod wiring;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use gtmpl::{Context as TemplateContext, Value as TemplateValue};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    containers::identity::new_id,
    events::format::{parse_template, write_template},
    image::Label,
    image::prune::Filters,
    store::{Store, read_json},
};

#[derive(Subcommand)]
pub enum Action {
    /// Create a network
    Create {
        /// Network driver (only bridge is supported)
        #[arg(short, long, default_value = "bridge")]
        driver: String,
        /// Driver-specific option (not supported)
        #[arg(short = 'o', long = "opt", value_name = "KEY=VALUE")]
        options: Vec<String>,
        /// Set a network label
        #[arg(long = "label", value_name = "KEY[=VALUE]")]
        labels: Vec<String>,
        /// IPv4 subnet in CIDR form
        #[arg(long)]
        subnet: Option<String>,
        /// IPv4 gateway inside the subnet
        #[arg(long)]
        gateway: Option<Ipv4Addr>,
        /// Restrict external access to the network
        #[arg(long)]
        internal: bool,
        /// Allow manual container attachment (recorded for compatibility)
        #[arg(long)]
        attachable: bool,
        name: String,
    },
    /// List networks
    #[command(alias = "list")]
    Ls {
        /// Only print network IDs
        #[arg(short, long)]
        quiet: bool,
        /// Filter by name=, id=, label=, driver=, type=custom|builtin or dangling=
        #[arg(short, long)]
        filter: Vec<String>,
        /// table, json, or a Go template
        #[arg(long, default_value = "table")]
        format: String,
        /// Show full network IDs
        #[arg(long)]
        no_trunc: bool,
    },
    /// Show network details as JSON
    Inspect {
        #[arg(required = true, value_name = "NETWORK")]
        names: Vec<String>,
    },
    /// Remove networks
    #[command(alias = "remove")]
    Rm {
        /// Ignore networks that do not exist
        #[arg(short, long)]
        force: bool,
        #[arg(required = true, value_name = "NETWORK")]
        names: Vec<String>,
    },
    /// Remove unused user-defined networks
    Prune {
        /// Skip the confirmation prompt
        #[arg(short, long)]
        force: bool,
        /// Limit pruning by age or label (until=, label=, label!=)
        #[arg(long)]
        filter: Vec<String>,
    },
    /// Connect a container to a network
    Connect(Connect),
    /// Disconnect a container from a network
    Disconnect {
        /// Ignore a container that is not connected
        #[arg(short, long)]
        force: bool,
        network: String,
        container: String,
    },
}

#[derive(Args)]
pub struct Connect {
    /// Add a network-scoped alias for the container
    #[arg(long = "alias")]
    aliases: Vec<String>,
    /// IPv4 address on a network with a user-configured subnet
    #[arg(long)]
    ip: Option<Ipv4Addr>,
    network: String,
    container: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Network {
    pub name: String,
    pub id: String,
    pub created: String,
    pub scope: String,
    pub driver: String,
    #[serde(rename = "EnableIPv6")]
    pub enable_ipv6: bool,
    #[serde(rename = "IPAM")]
    pub ipam: Ipam,
    pub internal: bool,
    pub attachable: bool,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    #[serde(default, skip_deserializing)]
    pub containers: BTreeMap<String, Member>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Ipam {
    pub driver: String,
    pub config: Vec<IpamConfig>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct IpamConfig {
    pub subnet: String,
    pub gateway: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Member {
    pub name: String,
    #[serde(rename = "EndpointID")]
    pub endpoint_id: String,
    #[serde(rename = "IPv4Address")]
    pub ipv4_address: String,
}

/// A container's membership in a network, stored in its record.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Endpoint {
    #[serde(rename = "NetworkID")]
    pub network_id: String,
    #[serde(rename = "EndpointID")]
    pub endpoint_id: String,
    #[serde(rename = "IPAddress")]
    pub ip_address: Ipv4Addr,
    #[serde(rename = "IPPrefixLen")]
    pub prefix: u8,
    #[serde(rename = "Gateway")]
    pub gateway: Ipv4Addr,
    #[serde(rename = "Aliases", default)]
    pub aliases: Vec<String>,
}

/// The stored form adds whether the subnet came from the user, which
/// decides whether `--ip` is allowed, as in Docker.
#[derive(Deserialize, Serialize)]
struct Stored {
    #[serde(flatten)]
    network: Network,
    #[serde(rename = "BockerUserSubnet", default)]
    user_subnet: bool,
}

const PREDEFINED: [(&str, &str); 2] = [("host", "host"), ("none", "null")];

pub fn is_predefined(name: &str) -> bool {
    PREDEFINED.iter().any(|(predefined, _)| *predefined == name)
}

fn predefined(name: &str, driver: &str) -> Network {
    Network {
        name: name.into(),
        id: format!("{:x}", Sha256::digest(format!("bocker-network-{name}"))),
        created: String::new(),
        scope: "local".into(),
        driver: driver.into(),
        ipam: Ipam {
            driver: "default".into(),
            ..Ipam::default()
        },
        ..Network::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cidr {
    base: u32,
    prefix: u8,
}

impl Cidr {
    fn parse(text: &str) -> Result<Self> {
        let (address, prefix) = text
            .split_once('/')
            .with_context(|| format!("invalid subnet {text:?}: use ADDRESS/PREFIX"))?;
        if address.parse::<std::net::Ipv6Addr>().is_ok() {
            bail!("IPv6 networks are not supported: {text}");
        }
        let address: Ipv4Addr = address
            .parse()
            .with_context(|| format!("invalid subnet {text:?}"))?;
        let prefix: u8 = prefix
            .parse()
            .ok()
            .filter(|prefix| (1..=30).contains(prefix))
            .with_context(|| format!("invalid subnet {text:?}: prefix must be 1-30"))?;
        let cidr = Self { base: 0, prefix };
        Ok(Self {
            base: u32::from(address) & cidr.mask(),
            prefix,
        })
    }

    fn mask(self) -> u32 {
        u32::MAX << (32 - self.prefix)
    }

    fn contains(self, address: Ipv4Addr) -> bool {
        u32::from(address) & self.mask() == self.base
    }

    fn overlaps(self, other: Self) -> bool {
        let mask = self.mask() & other.mask();
        self.base & mask == other.base & mask
    }

    fn hosts(self) -> impl Iterator<Item = Ipv4Addr> {
        (self.base + 1..self.base | !self.mask()).map(Ipv4Addr::from)
    }

    fn first_host(self) -> Ipv4Addr {
        Ipv4Addr::from(self.base + 1)
    }
}

impl std::fmt::Display for Cidr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", Ipv4Addr::from(self.base), self.prefix)
    }
}

/// Docker's default address pools, skipping the 172.17.0.0/16 bridge.
fn pool() -> impl Iterator<Item = Cidr> {
    (18..=31)
        .map(|second| Cidr {
            base: u32::from(Ipv4Addr::new(172, second, 0, 0)),
            prefix: 16,
        })
        .chain((0..=240).step_by(16).map(|third| Cidr {
            base: u32::from(Ipv4Addr::new(192, 168, third, 0)),
            prefix: 20,
        }))
}

pub fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
        "invalid network name {name:?}: use [a-zA-Z0-9][a-zA-Z0-9_.-]*"
    );
    Ok(())
}

fn subnet(network: &Network) -> Result<Cidr> {
    Cidr::parse(
        &network
            .ipam
            .config
            .first()
            .context("network has no subnet")?
            .subnet,
    )
}

/// Options for a new user-defined network.
#[derive(Default)]
pub struct NewNetwork {
    pub driver: String,
    pub options: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub subnet: Option<String>,
    pub gateway: Option<Ipv4Addr>,
    pub internal: bool,
    pub attachable: bool,
}

/// What the holder needs to wire and resolve a container on one network:
/// its address, and the names it answers to there (container name,
/// network-scoped aliases and short ID, as in Docker).
pub(crate) fn attachment(
    name: &str,
    id: &str,
    endpoint: &Endpoint,
    internal: bool,
) -> serde_json::Value {
    let mut names = vec![name.to_owned()];
    names.extend(endpoint.aliases.iter().cloned());
    names.push(id.chars().take(12).collect());
    json!({
        "network_id": endpoint.network_id, "address": endpoint.ip_address,
        "prefix_len": endpoint.prefix, "gateway": endpoint.gateway, "names": names,
        "internal": internal,
    })
}

/// A container's endpoints in interface order: the primary network first,
/// as `eth0`, then the others by name.
pub(crate) fn ordered_endpoints(
    record: &crate::containers::Container,
) -> impl Iterator<Item = &Endpoint> {
    let primary = record.network_mode.as_deref();
    let first = primary.and_then(|name| record.networks.get(name));
    first.into_iter().chain(
        record
            .networks
            .iter()
            .filter(move |(name, _)| Some(name.as_str()) != primary)
            .map(|(_, endpoint)| endpoint),
    )
}

/// Capabilities that give a container power over the user namespace that
/// every member of a user-defined network shares.
const SHARED_NAMESPACE_CAPABILITIES: [&str; 2] = ["CAP_SYS_ADMIN", "CAP_NET_ADMIN"];

/// Refuses a container whose spec could reach the bridges and the other
/// members' endpoints through the shared user namespace.
pub(crate) fn check_shareable(spec: &serde_json::Value, network: &str) -> Result<()> {
    let bounding = spec["process"]["capabilities"]["bounding"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let powerful = bounding.iter().any(|cap| {
        cap.as_str()
            .is_some_and(|cap| SHARED_NAMESPACE_CAPABILITIES.contains(&cap))
    });
    ensure!(
        !powerful,
        "a privileged container, or one with CAP_SYS_ADMIN or CAP_NET_ADMIN, cannot join network \
         {network}: Bocker runs the members of a user-defined network in a shared user namespace"
    );
    Ok(())
}

pub fn check_driver(driver: &str) -> Result<()> {
    ensure!(
        driver == "bridge",
        "unsupported network driver {driver:?}: only bridge is supported"
    );
    Ok(())
}

impl Store {
    fn network_path(&self, name: &str) -> std::path::PathBuf {
        self.root.join("networks").join(format!("{name}.json"))
    }

    fn stored_networks(&self) -> Result<Vec<Stored>> {
        let entries = match self.root.join("networks").read_dir() {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut networks = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                networks.push(read_json::<Stored>(&path)?);
            }
        }
        networks.sort_by(|a, b| a.network.name.cmp(&b.network.name));
        Ok(networks)
    }

    /// All networks, predefined ones included, with their members filled in.
    pub fn networks(&self) -> Result<Vec<Network>> {
        let mut networks: Vec<Network> = PREDEFINED
            .iter()
            .map(|(name, driver)| predefined(name, driver))
            .chain(self.stored_networks()?.into_iter().map(|s| s.network))
            .collect();
        networks.sort_by(|a, b| a.name.cmp(&b.name));
        let records = self.container_records()?;
        for network in &mut networks {
            for record in &records {
                if let Some(endpoint) = record.networks.get(&network.name) {
                    network.containers.insert(
                        record.id.clone(),
                        Member {
                            name: record.name.clone(),
                            endpoint_id: endpoint.endpoint_id.clone(),
                            ipv4_address: format!("{}/{}", endpoint.ip_address, endpoint.prefix),
                        },
                    );
                } else if is_predefined(&network.name)
                    && record.network_mode.as_deref() == Some(&network.name)
                {
                    network.containers.insert(
                        record.id.clone(),
                        Member {
                            name: record.name.clone(),
                            endpoint_id: String::new(),
                            ipv4_address: String::new(),
                        },
                    );
                }
            }
        }
        Ok(networks)
    }

    /// Finds a network by exact name, then by unique ID prefix.
    pub fn find_network(&self, reference: &str) -> Result<Network> {
        let networks = self.networks()?;
        if let Some(network) = networks.iter().find(|n| n.name == reference) {
            return Ok(network.clone());
        }
        let matches: Vec<_> = networks
            .iter()
            .filter(|n| !reference.is_empty() && n.id.starts_with(reference))
            .collect();
        match matches.as_slice() {
            [network] => Ok((*network).clone()),
            [] => bail!("network {reference} not found"),
            _ => bail!("network ID prefix {reference} is ambiguous"),
        }
    }

    fn user_subnet(&self, name: &str) -> Result<bool> {
        Ok(read_json::<Stored>(&self.network_path(name))?.user_subnet)
    }

    /// Creates a network. The caller holds the store lock.
    pub(crate) fn create_network(&self, name: &str, new: NewNetwork) -> Result<Network> {
        validate_name(name)?;
        check_driver(&new.driver)?;
        ensure!(
            new.options.is_empty(),
            "network driver options are not supported"
        );
        let existing = self.stored_networks()?;
        ensure!(
            !is_predefined(name) && !existing.iter().any(|s| s.network.name == name),
            "network with name {name} already exists"
        );
        let taken: Vec<Cidr> = existing
            .iter()
            .map(|s| subnet(&s.network))
            .collect::<Result<_>>()?;
        let (cidr, gateway, user_subnet) = match &new.subnet {
            Some(text) => {
                let cidr = Cidr::parse(text)?;
                if let Some(other) = taken.iter().find(|other| other.overlaps(cidr)) {
                    bail!("subnet {cidr} overlaps with another network's subnet {other}");
                }
                let gateway = new.gateway.unwrap_or_else(|| cidr.first_host());
                ensure!(
                    cidr.contains(gateway),
                    "gateway {gateway} is not in subnet {cidr}"
                );
                (cidr, gateway, true)
            }
            None => {
                ensure!(new.gateway.is_none(), "a gateway requires --subnet");
                let cidr = pool()
                    .find(|cidr| !taken.iter().any(|other| other.overlaps(*cidr)))
                    .context("no available subnet for a new network")?;
                (cidr, cidr.first_host(), false)
            }
        };
        let network = Network {
            name: name.into(),
            id: new_id()?,
            created: crate::image::config::timestamp(),
            scope: "local".into(),
            driver: new.driver,
            enable_ipv6: false,
            ipam: Ipam {
                driver: "default".into(),
                config: vec![IpamConfig {
                    subnet: cidr.to_string(),
                    gateway: gateway.to_string(),
                }],
                options: BTreeMap::new(),
            },
            internal: new.internal,
            attachable: new.attachable,
            labels: new.labels,
            options: BTreeMap::new(),
            containers: BTreeMap::new(),
        };
        fs::create_dir_all(self.root.join("networks"))?;
        let mut file = tempfile::NamedTempFile::new_in(self.root.join("networks"))?;
        serde_json::to_writer_pretty(
            file.as_file_mut(),
            &Stored {
                network: network.clone(),
                user_subnet,
            },
        )?;
        file.persist(self.network_path(name))?;
        self.network_event("create", &network, None);
        Ok(network)
    }

    /// Builds an endpoint on `network` for a container that is not yet a
    /// member, choosing or checking its address. The caller holds the store lock.
    pub(crate) fn new_endpoint(
        &self,
        network: &Network,
        ip: Option<Ipv4Addr>,
        aliases: Vec<String>,
    ) -> Result<Endpoint> {
        let cidr = subnet(network)?;
        let gateway: Ipv4Addr = network.ipam.config[0].gateway.parse()?;
        let mut used: BTreeSet<Ipv4Addr> = BTreeSet::from([gateway]);
        for record in self.container_records()? {
            if let Some(endpoint) = record.networks.get(&network.name) {
                used.insert(endpoint.ip_address);
            }
        }
        let address = match ip {
            Some(ip) => {
                ensure!(
                    self.user_subnet(&network.name)?,
                    "user specified IP address is supported only when connecting to networks with user configured subnets"
                );
                ensure!(
                    cidr.hosts().any(|host| host == ip),
                    "IP address {ip} is not in subnet {cidr}"
                );
                ensure!(!used.contains(&ip), "IP address {ip} is already in use");
                ip
            }
            None => cidr
                .hosts()
                .find(|host| !used.contains(host))
                .with_context(|| format!("no free IP address in network {}", network.name))?,
        };
        Ok(Endpoint {
            network_id: network.id.clone(),
            endpoint_id: new_id()?,
            ip_address: address,
            prefix: cidr.prefix,
            gateway,
            aliases,
        })
    }

    /// Resolves `--network` for a new container: its network mode and any
    /// endpoint. The caller holds the store lock.
    pub(crate) fn container_network(
        &self,
        mode: &str,
        aliases: &[String],
        ip: Option<Ipv4Addr>,
    ) -> Result<(String, BTreeMap<String, Endpoint>)> {
        if is_predefined(mode) {
            ensure!(
                aliases.is_empty(),
                "network-scoped aliases are supported only for containers in user-defined networks"
            );
            ensure!(
                ip.is_none(),
                "user specified IP address is supported only for containers in user-defined networks"
            );
            return Ok((mode.to_owned(), BTreeMap::new()));
        }
        let network = self.find_network(mode)?;
        let endpoint = self.new_endpoint(&network, ip, aliases.to_vec())?;
        Ok((
            network.name.clone(),
            BTreeMap::from([(network.name, endpoint)]),
        ))
    }

    pub fn connect_network(
        &self,
        network: &str,
        container: &str,
        aliases: Vec<String>,
        ip: Option<Ipv4Addr>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        self.connect_locked(network, container, aliases, ip)
    }

    pub(crate) fn connect_locked(
        &self,
        network: &str,
        container: &str,
        aliases: Vec<String>,
        ip: Option<Ipv4Addr>,
    ) -> Result<()> {
        let network = self.find_network(network)?;
        let mut record = self.resolve_container(container)?;
        ensure!(
            network.name != "host" && record.network_mode.as_deref() != Some("host"),
            "container {} cannot use both host networking and network {}",
            record.name,
            network.name
        );
        ensure!(
            !is_predefined(&network.name),
            "cannot connect to the predefined network {}",
            network.name
        );
        ensure!(
            !record.networks.contains_key(&network.name),
            "endpoint with name {} already exists in network {}",
            record.name,
            network.name
        );
        let spec: serde_json::Value = read_json(&self.bundle(&record.key)?.join("config.json"))?;
        check_shareable(&spec, &network.name)?;
        let endpoint = self.new_endpoint(&network, ip, aliases)?;
        let connected = self.hot_plug(json!({
            "op": "connect", "container": record.id,
            "endpoint": attachment(&record.name, &record.id, &endpoint, network.internal),
        }))?;
        record.networks.insert(network.name.clone(), endpoint);
        self.save_record(&record)?;
        if connected {
            self.record_connected(&record, &network);
        }
        Ok(())
    }

    /// Changes a running container's links in place. Only a holder that has
    /// the container attached does anything; none is started for it. Returns
    /// whether the links changed.
    fn hot_plug(&self, body: serde_json::Value) -> Result<bool> {
        let Some(reply) = holder::request_running(&self.root, &body)? else {
            return Ok(false);
        };
        if reply["ok"] == true {
            return Ok(true);
        }
        let error = reply["error"].as_str().unwrap_or("no reason given");
        ensure!(
            error.ends_with(holder::NOT_ATTACHED),
            "the network holder refused: {error}"
        );
        Ok(false)
    }

    pub fn disconnect_network(&self, network: &str, container: &str, force: bool) -> Result<()> {
        let _lock = self.lock()?;
        let network = self.find_network(network)?;
        let mut record = self.resolve_container(container)?;
        if record.networks.remove(&network.name).is_none() {
            ensure!(
                force,
                "container {} is not connected to network {}",
                record.name,
                network.name
            );
            return Ok(());
        }
        self.hot_plug(json!({
            "op": "disconnect", "container": record.id, "network_id": network.id,
        }))?;
        if record.network_mode.as_deref() == Some(&network.name) {
            record.network_mode = Some("none".into());
        }
        self.save_record(&record)?;
        self.record_disconnected(&record, &network);
        Ok(())
    }

    /// Removes the unused user-defined networks the filters match and
    /// returns their names.
    pub(crate) fn prune_networks(&self, filters: &Filters) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let mut deleted = Vec::new();
        for network in self.networks()? {
            if is_predefined(&network.name)
                || !network.containers.is_empty()
                || !filters.matches_record(Some(&network.created), &network.labels)
            {
                continue;
            }
            self.remove_network_locked(&network)?;
            deleted.push(network.name);
        }
        self.prune_event("network", 0);
        Ok(deleted)
    }

    /// Removes a user-defined network with no members. The caller holds the
    /// store lock.
    pub(crate) fn remove_network_locked(&self, network: &Network) -> Result<()> {
        ensure!(
            !is_predefined(&network.name),
            "{} is a pre-defined network and cannot be removed",
            network.name
        );
        ensure!(
            network.containers.is_empty(),
            "error while removing network: network {} has active endpoints",
            network.name
        );
        fs::remove_file(self.network_path(&network.name))
            .with_context(|| format!("remove network {}", network.name))?;
        self.network_event("destroy", network, None);
        Ok(())
    }
}

fn parse_labels(labels: &[String]) -> Result<BTreeMap<String, String>> {
    labels
        .iter()
        .map(|label| {
            let (key, value) = label.split_once('=').unwrap_or((label, ""));
            ensure!(
                !key.is_empty() && !key.contains(char::is_whitespace),
                "invalid label {label:?}"
            );
            Ok((key.to_owned(), value.to_owned()))
        })
        .collect()
}

struct ListFilters {
    names: Vec<String>,
    ids: Vec<String>,
    labels: Vec<String>,
    drivers: Vec<String>,
    kind: Option<bool>,
    dangling: Option<bool>,
}

impl ListFilters {
    fn parse(args: &[String]) -> Result<Self> {
        let mut filters = Self {
            names: Vec::new(),
            ids: Vec::new(),
            labels: Vec::new(),
            drivers: Vec::new(),
            kind: None,
            dangling: None,
        };
        for arg in args {
            let (key, value) = arg
                .split_once('=')
                .with_context(|| format!("invalid filter {arg:?}"))?;
            match key {
                "name" => filters.names.push(value.into()),
                "id" => filters.ids.push(value.into()),
                "label" => {
                    Label::parse(value)?;
                    filters.labels.push(value.into());
                }
                "driver" => filters.drivers.push(value.into()),
                "type" => {
                    filters.kind = Some(match value {
                        "custom" => true,
                        "builtin" => false,
                        _ => bail!("invalid filter 'type={value}': use custom or builtin"),
                    })
                }
                "dangling" => {
                    filters.dangling = Some(match value {
                        "true" | "1" => true,
                        "false" | "0" => false,
                        _ => bail!("invalid filter 'dangling={value}'"),
                    })
                }
                _ => bail!("invalid filter {key:?}"),
            }
        }
        Ok(filters)
    }

    fn matches(&self, network: &Network) -> Result<bool> {
        let custom = !is_predefined(&network.name);
        Ok(
            (self.names.is_empty() || self.names.iter().any(|n| network.name.contains(n)))
                && (self.ids.is_empty() || self.ids.iter().any(|id| network.id.starts_with(id)))
                && (self.drivers.is_empty() || self.drivers.contains(&network.driver))
                && self.kind.is_none_or(|kind| kind == custom)
                // Docker never reports predefined networks as dangling.
                && self
                    .dangling
                    .is_none_or(|dangling| dangling == (custom && network.containers.is_empty()))
                && self
                    .labels
                    .iter()
                    .map(|label| Label::parse(label))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .all(|label| label.matches_map(&network.labels)),
        )
    }
}

fn row(network: &Network, truncate: bool) -> BTreeMap<&'static str, String> {
    let id = if truncate {
        network.id[..12].to_owned()
    } else {
        network.id.clone()
    };
    BTreeMap::from([
        ("CreatedAt", network.created.clone()),
        ("Driver", network.driver.clone()),
        ("ID", id),
        ("IPv6", network.enable_ipv6.to_string()),
        ("Internal", network.internal.to_string()),
        (
            "Labels",
            network
                .labels
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(","),
        ),
        ("Name", network.name.clone()),
        ("Scope", network.scope.clone()),
    ])
}

fn context(row: &BTreeMap<&'static str, String>) -> TemplateContext {
    TemplateContext::from(TemplateValue::Object(
        row.iter()
            .map(|(key, value)| ((*key).to_owned(), TemplateValue::from(value.as_str())))
            .collect(),
    ))
}

fn list(store: &Store, quiet: bool, filter: &[String], format: &str, no_trunc: bool) -> Result<()> {
    let filters = ListFilters::parse(filter)?;
    let mut networks = Vec::new();
    for network in store.networks()? {
        if filters.matches(&network)? {
            networks.push(network);
        }
    }
    let mut out = io::stdout().lock();
    let rows: Vec<_> = networks.iter().map(|n| row(n, !no_trunc)).collect();
    if quiet {
        for row in rows {
            writeln!(out, "{}", row["ID"])?;
        }
        return Ok(());
    }
    if format == "json" {
        for row in rows {
            serde_json::to_writer(&mut out, &row)?;
            writeln!(out)?;
        }
        return Ok(());
    }
    let (body, table) = match format {
        "table" => ("{{.ID}}\t{{.Name}}\t{{.Driver}}\t{{.Scope}}", true),
        _ => format
            .strip_prefix("table ")
            .map_or((format, false), |body| (body, true)),
    };
    let template = parse_template("network", body)?;
    let header = BTreeMap::from([
        ("CreatedAt", "CREATED AT".to_owned()),
        ("Driver", "DRIVER".into()),
        ("ID", "NETWORK ID".into()),
        ("IPv6", "IPV6".into()),
        ("Internal", "INTERNAL".into()),
        ("Labels", "LABELS".into()),
        ("Name", "NAME".into()),
        ("Scope", "SCOPE".into()),
    ]);
    let contexts = table
        .then(|| context(&header))
        .into_iter()
        .chain(rows.iter().map(context));
    write_template(out, &template, table, contexts)
}

fn confirm() -> Result<bool> {
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "WARNING! This will remove all custom networks not used by at least one container."
    )?;
    write!(out, "Are you sure you want to continue? [y/N] ")?;
    out.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// Runs a batch, reporting each failure and failing at the end if any did.
fn each(names: Vec<String>, mut action: impl FnMut(&str) -> Result<bool>) -> Result<()> {
    let mut failed = false;
    for name in names {
        match action(&name) {
            Ok(true) => println!("{name}"),
            Ok(false) => {}
            Err(error) => {
                eprintln!("bocker: {error:#}");
                failed = true;
            }
        }
    }
    ensure!(!failed, "one or more networks could not be removed");
    Ok(())
}

pub fn run(store: &Store, action: Action) -> Result<()> {
    match action {
        Action::Create {
            driver,
            options,
            labels,
            subnet,
            gateway,
            internal,
            attachable,
            name,
        } => {
            let labels = parse_labels(&labels)?;
            let _lock = store.lock()?;
            let network = store.create_network(
                &name,
                NewNetwork {
                    driver,
                    options,
                    labels,
                    subnet,
                    gateway,
                    internal,
                    attachable,
                },
            )?;
            println!("{}", network.id);
        }
        Action::Ls {
            quiet,
            filter,
            format,
            no_trunc,
        } => list(store, quiet, &filter, &format, no_trunc)?,
        Action::Inspect { names } => {
            let networks = names
                .iter()
                .map(|name| store.find_network(name))
                .collect::<Result<Vec<_>>>()?;
            println!("{}", serde_json::to_string_pretty(&networks)?);
        }
        Action::Rm { force, names } => {
            let _lock = store.lock()?;
            each(names, |name| {
                let network = match store.find_network(name) {
                    Ok(network) => network,
                    Err(_) if force => return Ok(false),
                    Err(error) => return Err(error),
                };
                store.remove_network_locked(&network)?;
                Ok(true)
            })?;
        }
        Action::Prune { force, filter } => {
            let filters = Filters::parse(&filter)?;
            if !force && !confirm()? {
                return Ok(());
            }
            let deleted = store.prune_networks(&filters)?;
            if !deleted.is_empty() {
                println!("Deleted Networks:");
                for name in deleted {
                    println!("{name}");
                }
            }
        }
        Action::Connect(Connect {
            aliases,
            ip,
            network,
            container,
        }) => store.connect_network(&network, &container, aliases, ip)?,
        Action::Disconnect {
            force,
            network,
            container,
        } => store.disconnect_network(&network, &container, force)?,
    }
    Ok(())
}

/// Parses an IP for `--ip`, rejecting IPv6, which networks do not support.
pub fn parse_ip(text: &str) -> Result<Ipv4Addr> {
    match text.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => Ok(ip),
        Ok(IpAddr::V6(_)) => bail!("IPv6 addresses are not supported"),
        Err(_) => bail!("invalid IP address {text:?}"),
    }
}

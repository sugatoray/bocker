//! User-defined networks under `<store>/networks/<name>.json`, IP address
//! management (`ipam`), and container membership. The network holder (`holder`)
//! connects running members and answers their names; `wiring` joins
//! containers to it at each start.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Write},
    net::{IpAddr, Ipv4Addr},
};

mod dns;
pub mod files;
pub mod holder;
pub(crate) mod ipam;
pub mod mac;
mod netlink;
pub mod wiring;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use mac::Mac;

use crate::{
    containers::identity::new_id,
    engine_api::inspect,
    events::format::RowFormat,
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
        /// Give containers addresses from this part of the subnet only
        #[arg(long, value_name = "CIDR")]
        ip_range: Option<ipam::Range>,
        /// Keep an address of the subnet from containers
        #[arg(long = "aux-address", value_name = "NAME=IP")]
        aux_addresses: Vec<String>,
        /// Record an option for the IP address management driver
        #[arg(long = "ipam-opt", value_name = "KEY[=VALUE]")]
        ipam_options: Vec<String>,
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
    Inspect(inspect::NetworkOptions),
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
    /// The network with the highest priority is the way out of the container
    #[arg(
        long,
        value_name = "NUMBER",
        default_value_t = 0,
        allow_negative_numbers = true
    )]
    gw_priority: i64,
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
    /// The part of the subnet that containers get their addresses from.
    #[serde(rename = "IPRange", default, skip_serializing_if = "Option::is_none")]
    pub ip_range: Option<String>,
    pub gateway: String,
    /// Addresses that containers don't get, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auxiliary_addresses: BTreeMap<String, Ipv4Addr>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Member {
    pub name: String,
    #[serde(rename = "EndpointID")]
    pub endpoint_id: String,
    #[serde(rename = "IPv4Address")]
    pub ipv4_address: String,
    pub mac_address: String,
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
    /// Which of the container's networks is its way out: the one with the
    /// highest priority.
    #[serde(rename = "GwPriority", default)]
    pub gw_priority: i64,
    /// Kept across restarts, like the IP address. Containers from before
    /// 0.38.0 have none, and get another from the kernel at each start.
    #[serde(rename = "MacAddress", default)]
    pub mac_address: Option<Mac>,
}

impl Endpoint {
    /// For `inspect`, which has an empty text for none.
    pub(crate) fn mac(&self) -> String {
        self.mac_address
            .map(|mac| mac.to_string())
            .unwrap_or_default()
    }
}

/// What a container asks for when it joins a network.
#[derive(Clone, Default)]
pub struct Joining {
    pub aliases: Vec<String>,
    pub ip: Option<Ipv4Addr>,
    pub gw_priority: i64,
    pub mac: Option<Mac>,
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

fn ipam_config(network: &Network) -> Result<&IpamConfig> {
    network.ipam.config.first().context("network has no subnet")
}

/// Options for a new user-defined network.
#[derive(Default)]
pub struct NewNetwork {
    pub driver: String,
    pub options: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub subnet: Option<String>,
    pub gateway: Option<Ipv4Addr>,
    pub ip_range: Option<ipam::Range>,
    /// Addresses by name.
    pub aux_addresses: BTreeMap<String, String>,
    pub ipam_options: BTreeMap<String, String>,
    pub internal: bool,
    pub attachable: bool,
}

impl NewNetwork {
    /// Checks the addresses without a look at other networks.
    pub(crate) fn check(&self) -> Result<()> {
        ipam::configure(self, &[]).map(drop)
    }
}

/// What the holder needs to wire and resolve a container on one network:
/// its address, and the names it answers to there (container name,
/// network-scoped aliases and short ID, as in Docker).
pub(crate) fn attachment(
    name: &str,
    id: &str,
    endpoint: &Endpoint,
    network: &Network,
) -> serde_json::Value {
    let mut names = vec![name.to_owned()];
    names.extend(endpoint.aliases.iter().cloned());
    names.push(id.chars().take(12).collect());
    json!({
        "network_id": endpoint.network_id, "address": endpoint.ip_address,
        "prefix_len": endpoint.prefix, "gateway": endpoint.gateway, "names": names,
        "internal": network.internal, "network": network.name,
        "gw_priority": endpoint.gw_priority, "mac": endpoint.mac_address,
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
                            mac_address: endpoint.mac(),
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
                            mac_address: String::new(),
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
        let taken: Vec<_> = existing
            .iter()
            .map(|s| ipam_config(&s.network)?.cidr())
            .collect::<Result<_>>()?;
        let user_subnet = new.subnet.is_some();
        let config = ipam::configure(&new, &taken)?;
        let network = Network {
            name: name.into(),
            id: new_id()?,
            created: crate::image::config::timestamp(),
            scope: "local".into(),
            driver: new.driver,
            enable_ipv6: false,
            ipam: Ipam {
                driver: "default".into(),
                config: vec![config],
                options: new.ipam_options,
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
    pub(crate) fn new_endpoint(&self, network: &Network, joining: Joining) -> Result<Endpoint> {
        let config = ipam_config(network)?;
        let cidr = config.cidr()?;
        let mut used = config.reserved()?;
        for record in self.container_records()? {
            if let Some(endpoint) = record.networks.get(&network.name) {
                used.insert(endpoint.ip_address);
            }
        }
        let address = match joining.ip {
            Some(ip) => {
                ensure!(
                    self.user_subnet(&network.name)?,
                    "user specified IP address is supported only when connecting to networks with user configured subnets"
                );
                ensure!(cidr.is_host(ip), "IP address {ip} is not in subnet {cidr}");
                ensure!(!used.contains(&ip), "IP address {ip} is already in use");
                ip
            }
            None => config
                .free_address(&used)?
                .with_context(|| format!("no free IP address in network {}", network.name))?,
        };
        Ok(Endpoint {
            network_id: network.id.clone(),
            endpoint_id: new_id()?,
            ip_address: address,
            prefix: cidr.prefix,
            gateway: config.gateway.parse()?,
            aliases: joining.aliases,
            gw_priority: joining.gw_priority,
            mac_address: Some(joining.mac.map_or_else(Mac::random, Ok)?),
        })
    }

    /// Resolves `--network` for a new container: its network mode and any
    /// endpoint. The caller holds the store lock.
    fn container_network(
        &self,
        mode: &str,
        joining: Joining,
    ) -> Result<(String, BTreeMap<String, Endpoint>)> {
        if is_predefined(mode) {
            ensure!(
                joining.aliases.is_empty(),
                "network-scoped aliases are supported only for containers in user-defined networks"
            );
            ensure!(
                joining.ip.is_none(),
                "user specified IP address is supported only for containers in user-defined networks"
            );
            return Ok((mode.to_owned(), BTreeMap::new()));
        }
        let network = self.find_network(mode)?;
        let endpoint = self.new_endpoint(&network, joining)?;
        Ok((
            network.name.clone(),
            BTreeMap::from([(network.name, endpoint)]),
        ))
    }

    /// The same with more networks beside the one of `--network`.
    pub(crate) fn container_networks(
        &self,
        mode: &str,
        joining: Joining,
        others: &[(String, Joining)],
    ) -> Result<(String, BTreeMap<String, Endpoint>)> {
        let (mode, mut endpoints) = self.container_network(mode, joining)?;
        for (reference, joining) in others {
            let network = self.find_network(reference)?;
            ensure!(
                mode != "host",
                "a container cannot use both host networking and network {}",
                network.name
            );
            ensure!(
                !is_predefined(&network.name),
                "cannot connect to the predefined network {}",
                network.name
            );
            ensure!(
                !endpoints.contains_key(&network.name),
                "the container is already on network {}",
                network.name
            );
            let endpoint = self.new_endpoint(&network, joining.clone())?;
            endpoints.insert(network.name, endpoint);
        }
        Ok((mode, endpoints))
    }

    pub fn connect_network(&self, network: &str, container: &str, joining: Joining) -> Result<()> {
        let _lock = self.lock()?;
        self.connect_locked(network, container, joining)
    }

    pub(crate) fn connect_locked(
        &self,
        network: &str,
        container: &str,
        joining: Joining,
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
        let endpoint = self.new_endpoint(&network, joining)?;
        let connected = self.hot_plug(json!({
            "op": "connect", "container": record.id,
            "endpoint": attachment(&record.name, &record.id, &endpoint, &network),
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
    let format = RowFormat::parse(
        "network",
        format,
        "{{.ID}}\t{{.Name}}\t{{.Driver}}\t{{.Scope}}",
    )?;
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
    format.write(out, &header, &rows)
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

pub fn run(store: &Store, action: Action) -> Result<i32> {
    match action {
        Action::Create {
            driver,
            options,
            labels,
            subnet,
            gateway,
            ip_range,
            aux_addresses,
            ipam_options,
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
                    ip_range,
                    aux_addresses: ipam::parse_map(&aux_addresses),
                    ipam_options: ipam::parse_map(&ipam_options),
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
        Action::Inspect(options) => return inspect::networks(store, &options),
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
                return Ok(0);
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
            gw_priority,
            network,
            container,
        }) => store.connect_network(
            &network,
            &container,
            Joining {
                aliases,
                ip,
                gw_priority,
                mac: None,
            },
        )?,
        Action::Disconnect {
            force,
            network,
            container,
        } => store.disconnect_network(&network, &container, force)?,
    }
    Ok(0)
}

/// Parses an IP for `--ip`, rejecting IPv6, which networks do not support.
pub fn parse_ip(text: &str) -> Result<Ipv4Addr> {
    match text.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => Ok(ip),
        Ok(IpAddr::V6(_)) => bail!("IPv6 addresses are not supported"),
        Err(_) => bail!("invalid IP address {text:?}"),
    }
}

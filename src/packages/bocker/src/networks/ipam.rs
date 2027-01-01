//! IP address management: subnets, the addresses that a new network keeps
//! for itself, and the next free address for a container.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
};

use anyhow::{Context, Result, bail, ensure};

use super::{IpamConfig, NewNetwork};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cidr {
    base: u32,
    pub(super) prefix: u8,
}

impl Cidr {
    pub(super) fn parse(text: &str) -> Result<Self> {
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
        Ok(Self::new(address, prefix))
    }

    fn new(address: Ipv4Addr, prefix: u8) -> Self {
        let cidr = Self { base: 0, prefix };
        Self {
            base: u32::from(address) & cidr.mask(),
            prefix,
        }
    }

    fn mask(self) -> u32 {
        u32::MAX
            .checked_shl(32 - u32::from(self.prefix))
            .unwrap_or(0)
    }

    fn last(self) -> u32 {
        self.base | !self.mask()
    }

    pub(super) fn contains(self, address: Ipv4Addr) -> bool {
        u32::from(address) & self.mask() == self.base
    }

    pub(super) fn overlaps(self, other: Self) -> bool {
        let mask = self.mask() & other.mask();
        self.base & mask == other.base & mask
    }

    /// Whether `address` can belong to a container or a gateway: not the
    /// subnet's own address, and not its broadcast address.
    pub(super) fn is_host(self, address: Ipv4Addr) -> bool {
        (self.base + 1..self.last()).contains(&u32::from(address))
    }

    /// The host addresses of this subnet that are in `range`, or all.
    fn hosts(self, range: Option<Self>) -> impl Iterator<Item = Ipv4Addr> {
        let (first, last) = range.map_or((self.base, self.last()), |r| (r.base, r.last()));
        (first.max(self.base + 1)..=last.min(self.last() - 1)).map(Ipv4Addr::from)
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
        .map(|second| Cidr::new(Ipv4Addr::new(172, second, 0, 0), 16))
        .chain(
            (0..=240)
                .step_by(16)
                .map(|third| Cidr::new(Ipv4Addr::new(192, 168, third, 0), 20)),
        )
}

/// The value of `--ip-range`, which can be an IPv6 range until it is
/// compared with the subnet, as in Docker.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    address: IpAddr,
    prefix: u8,
}

impl std::str::FromStr for Range {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        text.split_once('/')
            .and_then(|(address, prefix)| {
                let address: IpAddr = address.parse().ok()?;
                let most = if address.is_ipv4() { 32 } else { 128 };
                let prefix = prefix.parse().ok().filter(|prefix| *prefix <= most)?;
                Some(Self { address, prefix })
            })
            .ok_or_else(|| format!("invalid string being converted to CIDR: {text}"))
    }
}

impl Range {
    /// The range as a part of `subnet`.
    fn within(self, subnet: Cidr) -> Result<Cidr> {
        let refuse =
            |range: &dyn std::fmt::Display| anyhow::anyhow!("no matching subnet for range {range}");
        match self.address {
            IpAddr::V4(address) => {
                let range = Cidr::new(address, self.prefix);
                ensure!(
                    range.prefix >= subnet.prefix && subnet.overlaps(range),
                    refuse(&range)
                );
                Ok(range)
            }
            IpAddr::V6(address) => Err(refuse(&format_args!("{address}/{}", self.prefix))),
        }
    }
}

/// The value of an option such as `--aux-address`: `KEY=VALUE`, or a `KEY`
/// with an empty value. The last one of a key wins.
pub(super) fn parse_map(entries: &[String]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|entry| entry.split_once('=').unwrap_or((entry, "")))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// Chooses or checks the addresses of a new network, whose subnet can't
/// overlap with those in `taken`.
pub(super) fn configure(new: &NewNetwork, taken: &[Cidr]) -> Result<IpamConfig> {
    // As in Docker, an entry without an address reserves nothing.
    let auxiliary = new
        .aux_addresses
        .iter()
        .filter(|(_, address)| !address.is_empty())
        .map(|(name, address)| {
            let address: IpAddr = address
                .parse()
                .map_err(|_| anyhow::anyhow!("ParseAddr({address:?}): unable to parse IP"))?;
            Ok((name.clone(), address))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let subnet = match &new.subnet {
        Some(text) => {
            let subnet = Cidr::parse(text)?;
            if let Some(other) = taken.iter().find(|other| other.overlaps(subnet)) {
                bail!("subnet {subnet} overlaps with another network's subnet {other}");
            }
            subnet
        }
        None => {
            ensure!(
                new.gateway.is_none() && new.ip_range.is_none(),
                "every ip-range or gateway must have a corresponding subnet"
            );
            if let Some(address) = auxiliary.values().next() {
                bail!("no matching subnet for aux-address {address}");
            }
            pool()
                .find(|subnet| !taken.iter().any(|other| other.overlaps(*subnet)))
                .context("no available subnet for a new network")?
        }
    };
    let range = new.ip_range.map(|range| range.within(subnet)).transpose()?;
    let gateway = match new.gateway {
        Some(gateway) => {
            ensure!(
                subnet.contains(gateway),
                "no matching subnet for gateway {gateway}"
            );
            ensure!(
                subnet.is_host(gateway),
                "failed to allocate gateway ({gateway}): Address already in use"
            );
            gateway
        }
        None => subnet
            .hosts(range)
            .next()
            .context("failed to allocate gateway (): no available addresses on this pool")?,
    };
    let mut used = BTreeSet::from([gateway]);
    let mut auxiliary_addresses = BTreeMap::new();
    for (name, address) in auxiliary {
        let address = match address {
            IpAddr::V4(address) if subnet.contains(address) => address,
            _ => bail!("no matching subnet for aux-address {address}"),
        };
        ensure!(
            subnet.is_host(address) && used.insert(address),
            "failed to allocate secondary ip address ({name}:{address}): Address already in use"
        );
        auxiliary_addresses.insert(name, address);
    }
    Ok(IpamConfig {
        subnet: subnet.to_string(),
        ip_range: range.map(|range| range.to_string()),
        gateway: gateway.to_string(),
        auxiliary_addresses,
    })
}

impl IpamConfig {
    pub(super) fn cidr(&self) -> Result<Cidr> {
        Cidr::parse(&self.subnet)
    }

    /// The addresses that no container can have.
    pub(super) fn reserved(&self) -> Result<BTreeSet<Ipv4Addr>> {
        let gateway = self.gateway.parse()?;
        let auxiliary = self.auxiliary_addresses.values().copied();
        Ok(auxiliary.chain([gateway]).collect())
    }

    /// The first address for a container that is not in `used`.
    pub(super) fn free_address(&self, used: &BTreeSet<Ipv4Addr>) -> Result<Option<Ipv4Addr>> {
        let subnet = self.cidr()?;
        let range = self
            .ip_range
            .as_deref()
            .map(|text| {
                let range: Range = text.parse().map_err(anyhow::Error::msg)?;
                range.within(subnet)
            })
            .transpose()?;
        Ok(subnet.hosts(range).find(|host| !used.contains(host)))
    }
}

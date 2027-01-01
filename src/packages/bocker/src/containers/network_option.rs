//! Docker's long form of `--network`, such as `name=app,alias=db`.

use anyhow::{Context, Result, bail, ensure};

use super::Create;

impl Create {
    /// Puts the settings of a long `--network` where those of the separate
    /// options go.
    pub(crate) fn read_network(&mut self) -> Result<()> {
        if !self.network.contains('=') {
            return Ok(());
        }
        let text = std::mem::take(&mut self.network);
        let (mut aliases, mut ip, mut mac) = (Vec::new(), None, None);
        for field in text.trim_matches('"').split(',') {
            let (key, value) = field
                .split_once('=')
                .with_context(|| format!("invalid field {field:?} in --network {text:?}"))?;
            match key.to_ascii_lowercase().as_str() {
                "name" => self.network = value.to_owned(),
                "alias" => aliases.push(value.to_ascii_lowercase()),
                "ip" => ip = Some(crate::networks::parse_ip(value)?),
                "mac-address" => mac = Some(value.parse()?),
                "gw-priority" => {
                    self.gw_priority = value
                        .parse()
                        .with_context(|| format!("invalid gw-priority {value:?}"))?;
                }
                "ip6" | "link-local-ip" | "driver-opt" => {
                    bail!("{key:?} in --network {text:?} is not supported")
                }
                _ => bail!("invalid field key {key:?} in --network {text:?}"),
            }
        }
        ensure!(
            !self.network.is_empty(),
            "--network {text:?} has no name=NETWORK"
        );
        for (both, option, setting) in [
            (
                !aliases.is_empty() && !self.network_aliases.is_empty(),
                "--network-alias",
                "alias",
            ),
            (ip.is_some() && self.ip.is_some(), "--ip", "IPv4 address"),
            (
                mac.is_some() && self.mac_address.is_some(),
                "--mac-address",
                "MAC address",
            ),
        ] {
            ensure!(
                !both,
                "conflicting options: cannot specify both {option} and per-network {setting}"
            );
        }
        self.network_aliases.extend(aliases);
        self.ip = ip.or(self.ip);
        self.mac_address = mac.or(self.mac_address);
        Ok(())
    }
}

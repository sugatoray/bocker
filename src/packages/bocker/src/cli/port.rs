//! `port`: the published ports of a container.

use anyhow::{Context, Result, ensure};
use clap::Args;

use crate::{containers::ports, store::Store};

#[derive(Args)]
pub struct PortOptions {
    name: String,
    port: Option<String>,
}

impl PortOptions {
    pub fn execute(self, store: &Store) -> Result<()> {
        let name = self.name;
        let bindings = store.published_ports(&name)?;
        let Some(port) = self.port else {
            for binding in bindings {
                println!(
                    "{}/{} -> {}",
                    binding.target,
                    binding.protocol.as_str(),
                    binding.address
                );
            }
            return Ok(());
        };
        let (target, protocol) = ports::port_and_protocol(&port)?;
        let target: u16 = target.parse().context("invalid container port")?;
        let matching: Vec<_> = bindings
            .into_iter()
            .filter(|b| b.target == target && b.protocol == protocol)
            .collect();
        ensure!(
            !matching.is_empty(),
            "container {name} does not publish port {target}/{}",
            protocol.as_str()
        );
        for binding in matching {
            println!("{}", binding.address);
        }
        Ok(())
    }
}

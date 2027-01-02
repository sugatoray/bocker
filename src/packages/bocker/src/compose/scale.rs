//! How many containers a service has: the settings, `up --scale` and
//! `compose scale`.

use anyhow::{Context, Result, bail, ensure};
use clap::Args;

use super::{
    model::{Project, Service},
    project::Loaded,
    say,
    up::{Hooks, Plan, Start, lock_project, selection},
};
use crate::store::Store;

#[derive(Args)]
pub struct Scale {
    /// Leave the services alone that the named ones depend on
    #[arg(long)]
    no_deps: bool,
    /// How many containers each service gets
    #[arg(value_name = "SERVICE=REPLICAS", required = true)]
    pub(super) services: Vec<String>,
}

/// The name and number in `SERVICE=NUM`.
fn split(text: &str) -> Option<(&str, &str)> {
    text.split_once('=').filter(|(name, _)| !name.is_empty())
}

/// The values of `--scale` options. Of two for a service, the last counts.
pub fn options(values: &[String]) -> Result<Vec<(String, u32)>> {
    values
        .iter()
        .map(|text| {
            let (name, number) = split(text).with_context(|| {
                format!("invalid --scale option {text:?}. Should be SERVICE=NUM")
            })?;
            let number = number
                .parse()
                .with_context(|| format!("invalid --scale option {text:?}"))?;
            Ok((name.to_owned(), number))
        })
        .collect()
}

impl Service {
    /// How many containers the service has.
    pub fn replicas(&self) -> u32 {
        let deployed = self.deploy.as_ref().and_then(|deploy| deploy.replicas);
        let number = self.scale.or(deployed).unwrap_or(1);
        number.try_into().unwrap_or(0)
    }

    /// Checks the settings that say how many containers there are.
    pub fn check_replicas(&self, name: &str) -> Result<()> {
        let deployed = self.deploy.as_ref().and_then(|deploy| deploy.replicas);
        for (key, number) in [("scale", self.scale), ("deploy.replicas", deployed)] {
            ensure!(
                number.is_none_or(|number| number >= 0),
                "services.{name}.{key}: must be greater than or equal to 0"
            );
        }
        ensure!(
            self.scale.is_none() || deployed.is_none() || self.scale == deployed,
            "services.{name}: can't set distinct values on 'scale' and 'deploy.replicas'"
        );
        ensure!(
            self.container_name.is_none() || self.replicas() < 2,
            "services.{name}: can't set container_name and scale as container name must be unique"
        );
        Ok(())
    }
}

impl Project {
    /// Gives services of `selected` other numbers of containers.
    pub fn set_replicas(&mut self, scales: &[(String, u32)], selected: &[String]) -> Result<()> {
        for (name, number) in scales {
            self.require(std::slice::from_ref(name))?;
            ensure!(
                selected.contains(name),
                "cannot scale service {name:?}, which this command doesn't start"
            );
            if let Some(service) = self.services.get_mut(name) {
                service.scale = Some((*number).into());
            }
        }
        for name in selected {
            let service = &self.services[name];
            if let Some(custom) = service.container_name.as_ref()
                && service.replicas() > 1
            {
                bail!(
                    "The {name:?} service is using the custom container name {custom:?}. Each container must have a unique name. Remove the custom name to scale the service"
                );
            }
        }
        Ok(())
    }
}

pub fn run(store: &Store, mut loaded: Loaded, options: &Scale) -> Result<()> {
    let scales = options
        .services
        .iter()
        .map(|text| {
            let (name, number) =
                split(text).with_context(|| format!("invalid scale specifier: {text}"))?;
            let number = number.parse().with_context(|| {
                format!("invalid scale specifier: can't parse replica value as int: {text}")
            })?;
            Ok((name.to_owned(), number))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut named: Vec<String> = scales.iter().map(|(name, _)| name.clone()).collect();
    named.sort();
    named.dedup();
    let mut selected = selection(&mut loaded, &named)?;
    if options.no_deps {
        selected.retain(|service| named.contains(service));
    }
    loaded.project.set_replicas(&scales, &selected)?;
    let _lock = lock_project(store, &loaded.name)?;
    let mut start = Start::new(store, &loaded, &selected, &named, Plan::default())?;
    start.prepare()?;
    loaded.settle_orphans(store, false, None)?;
    start.run(&Hooks {
        started: &|container, started| {
            let state = if started { "Started" } else { "Running" };
            say(format_args!("Container {container} {state}"));
        },
        ..Hooks::none()
    })
}

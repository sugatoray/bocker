//! `compose build` and `compose pull`: the images of the services.

use std::path::Path;

use anyhow::Result;

use super::{
    model::{BuildSpec, Service, order},
    project::Loaded,
};
use crate::{
    builder::{self, Build},
    registry,
    store::Store,
};

impl Service {
    pub fn build(&self, store: &Store, directory: &Path, project: &str, name: &str) -> Result<()> {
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
}

pub fn run(store: &Store, loaded: &Loaded) -> Result<()> {
    let Loaded {
        directory,
        project,
        name,
        ..
    } = loaded;
    for service in order(project, &[])? {
        project.services[service].build(store, directory, name, service)?;
    }
    Ok(())
}

pub fn pull(store: &Store, loaded: &Loaded) -> Result<()> {
    for (service, config) in &loaded.project.services {
        // As in Docker, these images come from somewhere else.
        if matches!(config.pull_policy.as_deref(), Some("never" | "build")) {
            continue;
        }
        if let Some(image) = &config.image {
            println!(
                "{service}: Pulled {}",
                registry::pull(store, image, false, config.platform.as_deref())?
            );
        }
    }
    Ok(())
}

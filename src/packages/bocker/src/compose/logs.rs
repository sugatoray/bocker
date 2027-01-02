//! `compose logs`.

use std::collections::BTreeSet;

use anyhow::{Context, Result};

use super::project::Loaded;
use crate::store::Store;

/// Shows the output of the services, or of all that are turned on.
pub fn run(store: &Store, loaded: Loaded, services: Vec<String>) -> Result<()> {
    let Loaded {
        mut project, name, ..
    } = loaded;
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
            store.logs(&container, &Default::default())?;
        }
    }
    Ok(())
}

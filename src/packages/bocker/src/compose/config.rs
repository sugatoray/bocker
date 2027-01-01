//! `compose config`.

use anyhow::{Context, Result};

use super::project::Loaded;

/// Prints the project as a Compose file.
pub fn run(loaded: Loaded) -> Result<()> {
    let Loaded {
        directory,
        mut project,
        variables,
        ..
    } = loaded;
    for (name, service) in &mut project.services {
        service
            .resolve_environment(&variables, &directory)
            .with_context(|| format!("service {name}"))?;
    }
    // Escaped, so that the output is a valid Compose file.
    print!("{}", serde_yaml_ng::to_string(&project)?.replace('$', "$$"));
    Ok(())
}

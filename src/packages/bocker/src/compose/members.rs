//! The containers of a project, for the commands that report.

use anyhow::{Context, Result};

use super::project::Loaded;
use crate::{containers::Container, store::Store};

/// What the labels of Compose start with.
pub const LABEL: &str = "com.docker.compose.";

/// A label of Compose on a container.
pub fn label<'a>(record: &'a Container, name: &str) -> Option<&'a str> {
    record
        .labels
        .get(&format!("{LABEL}{name}"))
        .map(String::as_str)
}

/// What to say if no container of a service has the number.
pub fn not_running(service: &str, index: u32) -> String {
    format!("service {service:?} is not running container #{index}")
}

/// A container of a project.
pub struct Member {
    pub record: Container,
    pub service: String,
    /// Made by `compose run`, so it has no number.
    pub oneoff: bool,
    pub number: String,
}

impl Member {
    /// The container's name without that of the project.
    pub fn short_name(&self, project: &str) -> &str {
        let name = self.record.name.as_str();
        name.strip_prefix(project)
            .and_then(|rest| rest.strip_prefix('-'))
            .unwrap_or(name)
    }
}

impl Loaded {
    /// The project's containers in the order of their names: those of these
    /// services, or of all. Also those of services that the files no longer
    /// have, or never had if the project is only a name.
    pub fn members(&self, store: &Store, services: &[String]) -> Result<Vec<Member>> {
        let mut members = Vec::new();
        for owned in self.owned(store)? {
            let record = owned.container;
            let service = owned
                .service
                .unwrap_or_else(|| self.former_service(&record));
            if !services.is_empty() && !services.contains(&service) {
                continue;
            }
            let number = match label(&record, "container-number") {
                Some(number) => number,
                None if owned.one_off => "",
                None => "1",
            };
            members.push(Member {
                service,
                oneoff: owned.one_off,
                number: number.to_owned(),
                record,
            });
        }
        Ok(members)
    }

    /// The service of a container that the project has no service for.
    /// Containers from before 0.39.0 have no label, only a name.
    fn former_service(&self, record: &Container) -> String {
        let name = record.name.as_str();
        let part = || {
            name.strip_prefix(&format!("{}-", self.name))?
                .strip_suffix("-1")
        };
        label(record, "service")
            .or_else(part)
            .unwrap_or(name)
            .to_owned()
    }

    /// Checks that the project has these services, if its file is known.
    pub fn check_services(&self, names: &[String]) -> Result<()> {
        if self.files.is_empty() {
            return Ok(());
        }
        self.project.require(names)
    }

    /// The container with this number of a service.
    pub fn numbered(&self, store: &Store, service: &str, index: u32) -> Result<Member> {
        let members = self.members(store, &[service.to_owned()])?;
        let found = members
            .into_iter()
            .find(|member| !member.oneoff && member.number == index.to_string());
        found.with_context(|| not_running(service, index))
    }
}

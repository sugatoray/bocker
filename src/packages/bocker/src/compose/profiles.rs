//! Compose profiles: which services a command sees.

use super::{model::Project, variables::Variables};

/// Turns on every service.
pub const ALL: &str = "*";

/// The profiles to turn on: those of `--profile`, or else COMPOSE_PROFILES.
pub fn requested(options: &[String], variables: &Variables) -> Vec<String> {
    if !options.is_empty() {
        return options.to_vec();
    }
    variables
        .get("COMPOSE_PROFILES")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|profile| !profile.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Project {
    /// Turns on the services with one of `profiles`. The rest, except those
    /// without a profile, become inactive.
    pub fn select(&mut self, profiles: &[String]) {
        self.inactive.append(&mut self.services);
        let on = |profile: &String| profiles.contains(profile);
        let all = profiles.iter().any(|profile| profile == ALL);
        for (name, service) in std::mem::take(&mut self.inactive) {
            if all || service.profiles.is_empty() || service.profiles.iter().any(on) {
                self.services.insert(name, service);
            } else {
                self.inactive.insert(name, service);
            }
        }
    }

    /// Turns on the inactive services among `names`, with all the services
    /// that share a profile with them.
    pub fn activate(&mut self, names: &[String]) {
        let profiles: Vec<String> = names
            .iter()
            .filter_map(|name| self.inactive.get(name))
            .flat_map(|service| service.profiles.clone())
            .collect();
        let on = |profile: &String| profiles.contains(profile);
        for (name, service) in std::mem::take(&mut self.inactive) {
            if service.profiles.iter().any(on) {
                self.services.insert(name, service);
            } else {
                self.inactive.insert(name, service);
            }
        }
    }
}

//! `depends_on`: which services a service needs, and what it waits for.

use std::{
    collections::BTreeMap,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use super::{attached::Interrupted, say};
use crate::{containers::Progress, store::Store};

const POLL_INTERVAL: Duration = Duration::from_millis(200);
/// Longer than the longest pause before an automatic restart. A container
/// that is still down after it has no monitor left to restart it.
const RESTART_LIMIT: Duration = Duration::from_secs(90);

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Dependencies {
    Names(Vec<String>),
    Options(BTreeMap<String, Option<Dependency>>),
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dependency {
    condition: String,
    required: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    restart: bool,
}

impl Default for Dependency {
    fn default() -> Self {
        Self {
            condition: "service_started".into(),
            required: true,
            restart: false,
        }
    }
}

impl Default for Dependencies {
    fn default() -> Self {
        Self::Names(Vec::new())
    }
}

/// What a dependent service or `up --wait` waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    /// Running, and healthy if it has a health check.
    Ready,
    Healthy,
    Completed,
}

pub struct Need<'a> {
    pub service: &'a str,
    /// None when a started container is enough.
    pub condition: Option<Condition>,
    /// Whether the dependent fails without it.
    pub required: bool,
}

impl Dependencies {
    /// Checks the options, and fills in the ones left out.
    pub fn check(&mut self) -> Result<()> {
        let Self::Options(options) = self else {
            return Ok(());
        };
        for (name, dependency) in options {
            let dependency = dependency.get_or_insert_default();
            ensure!(
                matches!(
                    dependency.condition.as_str(),
                    "service_started" | "service_healthy" | "service_completed_successfully"
                ),
                "unsupported dependency condition for {name}: {} (use service_started, service_healthy or service_completed_successfully)",
                dependency.condition
            );
            ensure!(
                !dependency.restart,
                "depends_on {name}: restart: true is not supported"
            );
        }
        Ok(())
    }

    /// Adds a service that must have started.
    pub fn add(&mut self, service: &str) {
        match self {
            Self::Names(names) if names.iter().any(|name| name == service) => {}
            Self::Names(names) => names.push(service.to_owned()),
            Self::Options(options) => {
                options
                    .entry(service.to_owned())
                    .or_insert_with(|| Some(Dependency::default()));
            }
        }
    }

    pub fn needs(&self) -> Vec<Need<'_>> {
        match self {
            Self::Names(names) => names
                .iter()
                .map(|service| Need {
                    service,
                    condition: None,
                    required: true,
                })
                .collect(),
            Self::Options(options) => options
                .iter()
                .map(|(service, options)| {
                    let options = options.clone().unwrap_or_default();
                    Need {
                        service,
                        condition: match options.condition.as_str() {
                            "service_healthy" => Some(Condition::Healthy),
                            "service_completed_successfully" => Some(Condition::Completed),
                            _ => None,
                        },
                        required: options.required,
                    }
                })
                .collect(),
        }
    }
}

/// A dependency that didn't reach its condition. `compose` then exits with 1.
#[derive(Debug)]
pub struct Failed(pub String);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failed {}

/// A dependency's container and the condition it must reach.
pub struct Awaited {
    pub service: String,
    pub container: String,
    pub condition: Condition,
    pub required: bool,
}

enum Verdict {
    Pending,
    /// What to say about the container.
    Reached(&'static str),
    Failed(String),
}

impl Awaited {
    fn judge(&self, progress: Option<Progress>, restarting: Duration) -> Verdict {
        let container = &self.container;
        let failed = |reason: &str| {
            Verdict::Failed(if self.condition == Condition::Ready {
                format!("container {container} {reason}")
            } else {
                format!("failed to start: container {container} {reason}")
            })
        };
        match (progress, self.condition) {
            (None, _) => failed("was removed"),
            (Some(Progress::Restarting(_)), _) if restarting < RESTART_LIMIT => Verdict::Pending,
            (Some(Progress::Exited(0)), Condition::Completed) => Verdict::Reached("Exited"),
            (Some(Progress::Exited(code) | Progress::Restarting(code)), Condition::Completed) => {
                Verdict::Failed(format!("didn't complete successfully: exit {code}"))
            }
            (Some(Progress::Exited(code) | Progress::Restarting(code)), _) => {
                failed(&format!("exited ({code})"))
            }
            (Some(Progress::Running { .. }), Condition::Completed) => Verdict::Pending,
            (Some(Progress::Running { health }), condition) => match health.as_deref() {
                None if condition == Condition::Ready => Verdict::Reached("Healthy"),
                None => failed("has no healthcheck configured"),
                Some("healthy") => Verdict::Reached("Healthy"),
                Some("unhealthy") => failed("is unhealthy"),
                Some(_) => Verdict::Pending,
            },
        }
    }

    fn failure(&self, reason: &str) -> Failed {
        if self.condition == Condition::Ready {
            return Failed(reason.to_owned());
        }
        // Docker names the service in one of these messages only.
        Failed(if reason.starts_with("didn't") {
            format!("service {:?} {reason}", self.service)
        } else {
            format!("dependency {reason}")
        })
    }
}

/// Waits until every dependency reaches its condition, or one that is
/// required can't any more, or `cancelled` says to stop.
pub fn wait(store: &Store, awaited: Vec<Awaited>, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut pending = Vec::with_capacity(awaited.len());
    for dependency in awaited {
        // It may be gone already. Then it has no progress either.
        let key = store
            .resolve_container(&dependency.container)
            .ok()
            .map(|container| container.key);
        say(format_args!("Container {} Waiting", dependency.container));
        pending.push((dependency, key, None::<Instant>));
    }
    while !pending.is_empty() {
        ensure!(!cancelled(), Interrupted);
        let mut waiting = Vec::with_capacity(pending.len());
        for (dependency, key, mut since) in pending {
            let progress = match &key {
                Some(key) => store.progress(key)?,
                None => None,
            };
            since = match progress {
                Some(Progress::Restarting(_)) => since.or_else(|| Some(Instant::now())),
                _ => None,
            };
            let restarting = since.map_or(Duration::ZERO, |since| since.elapsed());
            match dependency.judge(progress, restarting) {
                Verdict::Pending => waiting.push((dependency, key, since)),
                Verdict::Reached(state) => {
                    say(format_args!("Container {} {state}", dependency.container));
                }
                Verdict::Failed(reason) if dependency.required => {
                    return Err(dependency.failure(&reason).into());
                }
                Verdict::Failed(reason) => eprintln!(
                    "bocker: warning: optional dependency {:?} {reason}",
                    dependency.service
                ),
            }
        }
        pending = waiting;
        if !pending.is_empty() {
            thread::sleep(POLL_INTERVAL);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restarting_dependency_is_given_up_after_a_limit() {
        let awaited = |condition| Awaited {
            service: "db".into(),
            container: "demo-db-1".into(),
            condition,
            required: true,
        };
        let judged = |condition, seconds| {
            let awaited = awaited(condition);
            match awaited.judge(Some(Progress::Restarting(7)), Duration::from_secs(seconds)) {
                Verdict::Pending => "pending".to_owned(),
                Verdict::Reached(state) => state.to_owned(),
                Verdict::Failed(reason) => awaited.failure(&reason).to_string(),
            }
        };
        assert_eq!(judged(Condition::Healthy, 60), "pending");
        assert_eq!(
            judged(Condition::Healthy, 90),
            "dependency failed to start: container demo-db-1 exited (7)"
        );
        assert_eq!(judged(Condition::Completed, 60), "pending");
        assert_eq!(
            judged(Condition::Completed, 90),
            "service \"db\" didn't complete successfully: exit 7"
        );
    }
}

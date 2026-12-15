//! `GET /events` (slice E4). Bocker has no daemon that sees every change, so
//! the service compares snapshots of the store a few times a second and
//! reports the differences as Docker events. There is no history: `since`
//! is accepted but only changes after the request are reported.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde_json::{Value, json};

use super::read::{filters, store};
use super::{ApiError, Outcome, Query};
use crate::store::Store;

const POLL: Duration = Duration::from_millis(100);
const FILTERS: &[&str] = &[
    "type",
    "event",
    "container",
    "image",
    "label",
    "network",
    "volume",
    "scope",
    "daemon",
    "plugin",
    "node",
    "service",
    "secret",
    "config",
];

/// Routes `/events`, or None for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    root: &Path,
) -> Option<Result<Outcome>> {
    (method == "GET" && path == "/events").then(|| events(root, query))
}

/// A Docker timestamp: seconds since the epoch, with optional nanoseconds.
fn timestamp(query: &Query, key: &str) -> Result<Option<SystemTime>> {
    let Some(text) = query.get(key).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let invalid = || ApiError::new(400, format!("invalid value for \"{key}\": {text:?}"));
    let (seconds, fraction) = text.split_once('.').unwrap_or((text, ""));
    let seconds: u64 = seconds.parse().map_err(|_| invalid())?;
    let nanos: u32 = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<9}")
            .get(..9)
            .and_then(|digits| digits.parse().ok())
            .ok_or_else(invalid)?
    };
    Ok(Some(UNIX_EPOCH + Duration::new(seconds, nanos)))
}

#[derive(Clone, PartialEq)]
struct ContainerState {
    attributes: BTreeMap<String, String>,
    image: String,
    status: String,
    run: Option<(String, Option<i32>)>,
}

#[derive(Default)]
struct Snapshot {
    containers: BTreeMap<String, ContainerState>,
    tags: BTreeMap<String, String>,
    images: BTreeSet<String>,
}

impl Snapshot {
    fn take(store: &Store) -> Result<Self> {
        let mut containers = BTreeMap::new();
        for record in store.container_records()? {
            let Ok(state) = store.state(&record.key) else {
                continue;
            };
            let mut attributes = record.labels.clone();
            attributes.insert("image".into(), record.image.clone());
            attributes.insert("name".into(), record.name.clone());
            containers.insert(
                record.id.clone(),
                ContainerState {
                    attributes,
                    image: record.image.clone(),
                    status: state["status"].as_str().unwrap_or_default().to_owned(),
                    run: store.current_run(&record.key).ok().flatten(),
                },
            );
        }
        let index = store.index()?;
        Ok(Self {
            containers,
            tags: index.tags.clone(),
            images: index.images.keys().cloned().collect(),
        })
    }

    /// The events that lead from this snapshot to the next.
    fn changes(&self, next: &Self) -> Vec<Event> {
        let mut events = Vec::new();
        for (id, now) in &next.containers {
            let container = |action: &str, extra: &[(&str, String)]| {
                let mut attributes = now.attributes.clone();
                for (key, value) in extra {
                    attributes.insert((*key).into(), value.clone());
                }
                Event::new("container", action, id, attributes, Some(&now.image))
            };
            let before = self.containers.get(id);
            if before.is_none() {
                events.push(container("create", &[]));
            }
            let old_run = before.and_then(|b| b.run.as_ref());
            if let Some((run, code)) = &now.run {
                let same = old_run.is_some_and(|(old, _)| old == run);
                if !same {
                    events.push(container("start", &[]));
                }
                let reported = same && old_run.is_some_and(|(_, old)| old.is_some());
                if let Some(code) = code.filter(|_| !reported) {
                    events.push(container("die", &[("exitCode", code.to_string())]));
                }
            }
            if let Some(before) = before {
                match (before.status.as_str(), now.status.as_str()) {
                    ("running", "paused") => events.push(container("pause", &[])),
                    ("paused", "running") => events.push(container("unpause", &[])),
                    _ => {}
                }
            }
        }
        for (id, gone) in &self.containers {
            if !next.containers.contains_key(id) {
                events.push(Event::new(
                    "container",
                    "destroy",
                    id,
                    gone.attributes.clone(),
                    Some(&gone.image),
                ));
            }
        }
        let image = |action: &str, id: &str, name: &str| {
            let attributes = BTreeMap::from([("name".to_owned(), name.to_owned())]);
            Event::new("image", action, id, attributes, None)
        };
        for (name, id) in &self.tags {
            if next.tags.get(name) != Some(id) {
                events.push(image("untag", id, name));
            }
        }
        for (name, id) in &next.tags {
            if self.tags.get(name) != Some(id) {
                events.push(image("tag", id, name));
            }
        }
        for id in self.images.difference(&next.images) {
            events.push(image("delete", id, id));
        }
        events
    }
}

struct Event {
    kind: &'static str,
    action: String,
    id: String,
    attributes: BTreeMap<String, String>,
    from: Option<String>,
}

impl Event {
    fn new(
        kind: &'static str,
        action: &str,
        id: &str,
        attributes: BTreeMap<String, String>,
        from: Option<&str>,
    ) -> Self {
        Self {
            kind,
            action: action.to_owned(),
            id: id.to_owned(),
            attributes,
            from: from.map(str::to_owned),
        }
    }

    fn matches(&self, filters: &BTreeMap<String, Vec<String>>) -> bool {
        filters.iter().all(|(key, values)| {
            values.is_empty()
                || values.iter().any(|value| match key.as_str() {
                    "type" => value == self.kind,
                    "event" => *value == self.action,
                    "scope" => value == "local",
                    "container" => {
                        self.kind == "container"
                            && (self.id.starts_with(value.as_str())
                                || self.attributes.get("name") == Some(value))
                    }
                    "image" => match self.kind {
                        "container" => self.from.as_ref() == Some(value),
                        "image" => {
                            self.id == *value
                                || self
                                    .id
                                    .trim_start_matches("sha256:")
                                    .starts_with(value.as_str())
                                || self.attributes.get("name") == Some(value)
                        }
                        _ => false,
                    },
                    "label" => match value.split_once('=') {
                        Some((label, wanted)) => {
                            self.attributes.get(label).map(String::as_str) == Some(wanted)
                        }
                        None => self.attributes.contains_key(value),
                    },
                    // Bocker reports no events of the other kinds.
                    _ => false,
                })
        })
    }

    fn json(&self, at: SystemTime) -> Value {
        let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut event = json!({
            "Type": self.kind,
            "Action": self.action,
            "Actor": { "ID": self.id, "Attributes": self.attributes },
            "scope": "local",
            "time": since.as_secs(),
            "timeNano": since.as_nanos() as u64,
        });
        if self.kind == "container" {
            event["status"] = json!(self.action);
            event["id"] = json!(self.id);
            event["from"] = json!(self.from);
        }
        event
    }
}

/// `GET /events`
fn events(root: &Path, query: &Query) -> Result<Outcome> {
    let filters = filters(query, FILTERS)?;
    timestamp(query, "since")?;
    let until = timestamp(query, "until")?;
    let store = store(root);
    let mut snapshot = Snapshot::take(&store)?;
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            out.flush()?;
            while until.is_none_or(|until| SystemTime::now() < until) {
                thread::sleep(POLL);
                let Ok(next) = Snapshot::take(&store) else {
                    continue;
                };
                let now = SystemTime::now();
                for event in snapshot.changes(&next) {
                    if event.matches(&filters) {
                        serde_json::to_writer(&mut *out, &event.json(now))?;
                        out.write_all(b"\n")?;
                        out.flush()?;
                    }
                }
                snapshot = next;
            }
            Ok(())
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(status: &str, run: Option<(&str, Option<i32>)>) -> ContainerState {
        ContainerState {
            attributes: BTreeMap::from([("name".into(), "c".into())]),
            image: "img".into(),
            status: status.into(),
            run: run.map(|(id, code)| (id.to_owned(), code)),
        }
    }

    fn actions(before: &Snapshot, after: &Snapshot) -> Vec<String> {
        before
            .changes(after)
            .into_iter()
            .map(|e| e.action)
            .collect()
    }

    #[test]
    fn reports_container_changes() {
        let empty = Snapshot::default();
        let mut created = Snapshot::default();
        created
            .containers
            .insert("a".into(), state("created", None));
        let mut ran = Snapshot::default();
        ran.containers
            .insert("a".into(), state("stopped", Some(("r1", Some(3)))));
        assert_eq!(actions(&empty, &created), ["create"]);
        assert_eq!(actions(&created, &ran), ["start", "die"]);
        assert!(actions(&ran, &ran).is_empty());
        assert_eq!(actions(&empty, &ran), ["create", "start", "die"]);
        let mut paused = Snapshot::default();
        paused
            .containers
            .insert("a".into(), state("paused", Some(("r2", None))));
        let mut running = Snapshot::default();
        running
            .containers
            .insert("a".into(), state("running", Some(("r2", None))));
        assert_eq!(actions(&running, &paused), ["pause"]);
        assert_eq!(actions(&paused, &running), ["unpause"]);
        assert_eq!(actions(&ran, &running), ["start"]);
        assert_eq!(actions(&running, &empty), ["destroy"]);
    }

    #[test]
    fn matches_dockers_filters() {
        let event = Event::new(
            "container",
            "start",
            "abc123",
            BTreeMap::from([("name".into(), "web".into()), ("team".into(), "a".into())]),
            Some("img"),
        );
        let filter = |key: &str, value: &str| {
            event.matches(&BTreeMap::from([(key.to_owned(), vec![value.to_owned()])]))
        };
        assert!(filter("type", "container"));
        assert!(!filter("type", "image"));
        assert!(filter("container", "web"));
        assert!(filter("container", "abc"));
        assert!(filter("image", "img"));
        assert!(filter("label", "team"));
        assert!(filter("label", "team=a"));
        assert!(!filter("label", "team=b"));
        assert!(!filter("network", "bridge"));
    }
}

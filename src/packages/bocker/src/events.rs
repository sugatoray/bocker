//! The store's event log. Bocker has no daemon that sees every change: the
//! CLI, the Engine API service, container monitors and the network holder
//! all change the store. So each change appends one Docker event to
//! `<store>/events.jsonl`, and `GET /events` and `bocker events` read it.
//!
//! Each line is written with one `write` on a file opened with `O_APPEND`,
//! so lines from different processes never interleave. Recording never
//! fails the change it records. Past [`LIMIT`] bytes the log moves to
//! `events.1.jsonl`, replacing the previous one, so two files of history
//! are kept.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use fs2::FileExt;
use serde::{Deserialize, Serialize};

use crate::store::Store;

pub(crate) mod format;

pub const LOG: &str = "events.jsonl";
pub const ROTATED: &str = "events.1.jsonl";
const LOCK: &str = "events.lock";
/// The size past which the log is rotated.
pub const LIMIT: u64 = 1 << 20;
/// Lines stay under `PIPE_BUF` so one `write` stays whole.
const LINE_LIMIT: usize = 4000;
/// Longer attribute values are cut.
const VALUE_LIMIT: usize = 512;
const POLL: Duration = Duration::from_millis(50);

/// The filter keys Docker accepts for events.
pub const FILTERS: &[&str] = &[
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

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Actor {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "Attributes", default)]
    pub attributes: BTreeMap<String, String>,
}

/// Actions with details after a colon, such as an exec's command. A filter
/// for one of them makes Docker compare the start of every action.
const PREFIXED: &[&str] = &["exec_create", "exec_start", "health_status"];

/// One event, in the shape of Docker's `events.Message`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Event {
    /// Docker's older fields, set for container events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(rename = "Action")]
    pub action: String,
    #[serde(rename = "Actor")]
    pub actor: Actor,
    pub scope: String,
    pub time: u64,
    #[serde(rename = "timeNano")]
    pub time_nano: u64,
}

impl Event {
    pub fn new(
        kind: &str,
        action: &str,
        id: &str,
        attributes: BTreeMap<String, String>,
        at: SystemTime,
    ) -> Self {
        let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
        let container = kind == "container";
        Self {
            status: container.then(|| action.to_owned()),
            id: container.then(|| id.to_owned()),
            from: container
                .then(|| attributes.get("image").cloned())
                .flatten(),
            kind: kind.to_owned(),
            action: action.to_owned(),
            actor: Actor {
                id: id.to_owned(),
                attributes,
            },
            scope: "local".into(),
            time: since.as_secs(),
            time_nano: since.as_nanos() as u64,
        }
    }

    /// The JSON line written to the log.
    fn line(&self) -> Result<Vec<u8>> {
        let mut event = self.clone();
        // An exec's action holds its whole command.
        cut(&mut event.action, VALUE_LIMIT);
        event.status.iter_mut().for_each(|s| cut(s, VALUE_LIMIT));
        for value in event.actor.attributes.values_mut() {
            cut(value, VALUE_LIMIT);
        }
        let mut line = serde_json::to_vec(&event)?;
        while line.len() >= LINE_LIMIT && !event.actor.attributes.is_empty() {
            // Drop the longest attribute until the line fits.
            let longest = event
                .actor
                .attributes
                .iter()
                .max_by_key(|(_, value)| value.len())
                .map(|(key, _)| key.clone())
                .unwrap_or_default();
            event.actor.attributes.remove(&longest);
            line = serde_json::to_vec(&event)?;
        }
        line.push(b'\n');
        Ok(line)
    }

    /// Whether the event passes Docker's event filters.
    pub fn matches(&self, filters: &BTreeMap<String, Vec<String>>) -> bool {
        let attributes = &self.actor.attributes;
        let id = &self.actor.id;
        // Docker compares these keys with the start of any object's ID or
        // name, whatever its type.
        let named = |value: &str| {
            id.starts_with(value)
                || attributes
                    .get("name")
                    .is_some_and(|name| name.starts_with(value))
        };
        filters.iter().all(|(key, values)| {
            values.is_empty()
                || values.iter().any(|value| match key.as_str() {
                    "type" => *value == self.kind,
                    "event" => {
                        *value == self.action
                            || (values.iter().any(|v| PREFIXED.contains(&v.as_str()))
                                && self.action.starts_with(value.as_str()))
                    }
                    "scope" => value == "local",
                    "container" | "network" | "volume" => named(value),
                    "image" => match self.kind.as_str() {
                        "container" => self.from.as_ref() == Some(value),
                        "image" => {
                            id == value
                                || id.trim_start_matches("sha256:").starts_with(value.as_str())
                                || attributes.get("name") == Some(value)
                        }
                        _ => false,
                    },
                    "label" => match value.split_once('=') {
                        Some((label, wanted)) => {
                            attributes.get(label).map(String::as_str) == Some(wanted)
                        }
                        None => attributes.contains_key(value),
                    },
                    // Bocker records no events of the other kinds yet.
                    _ => false,
                })
        })
    }
}

/// Shortens text to at most `limit` bytes, on a character boundary.
fn cut(text: &mut String, limit: usize) {
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// Checks filter keys against the ones Docker accepts for events.
pub fn check_filters(filters: &BTreeMap<String, Vec<String>>) -> Result<()> {
    for key in filters.keys() {
        if !FILTERS.contains(&key.as_str()) {
            bail!("invalid filter '{key}'");
        }
    }
    Ok(())
}

impl Store {
    /// Appends an event to the log. Errors are reported and otherwise
    /// ignored: the change being recorded has already happened.
    pub fn record_event(
        &self,
        kind: &str,
        action: &str,
        id: &str,
        attributes: BTreeMap<String, String>,
    ) {
        let event = Event::new(kind, action, id, attributes, SystemTime::now());
        if let Err(error) = append(&self.root, &event) {
            eprintln!("bocker: warning: could not record a {kind} {action} event: {error:#}");
        }
    }
}

/// Appends one event line to the log under `root`, rotating it when full.
pub fn append(root: &Path, event: &Event) -> Result<()> {
    let line = event.line()?;
    let path = root.join(LOG);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(&line)?;
    if file.metadata()?.len() > LIMIT {
        rotate(root)?;
    }
    Ok(())
}

/// Moves a full log aside. A separate lock keeps writers from rotating
/// twice; the store lock may already be held by this process.
fn rotate(root: &Path) -> Result<()> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(root.join(LOCK))?;
    if lock.try_lock_exclusive().is_err() {
        return Ok(());
    }
    let path = root.join(LOG);
    match fs::metadata(&path) {
        Ok(metadata) if metadata.len() > LIMIT => fs::rename(&path, root.join(ROTATED))?,
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// What to read from the log.
pub struct Window {
    pub since: Option<SystemTime>,
    pub until: Option<SystemTime>,
    pub filters: BTreeMap<String, Vec<String>>,
}

fn nanos(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}

/// An open log file and the partial line read from it so far.
struct Tail {
    path: PathBuf,
    file: Option<File>,
    partial: Vec<u8>,
}

impl Tail {
    fn open(path: PathBuf, at_end: bool) -> Result<Self> {
        let file = match File::open(&path) {
            Ok(mut file) => {
                if at_end {
                    file.seek(SeekFrom::End(0))?;
                }
                Some(file)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            path,
            file,
            partial: Vec::new(),
        })
    }

    /// The whole lines written since the last read.
    fn lines(&mut self) -> Result<Vec<Vec<u8>>> {
        let mut lines = Vec::new();
        if let Some(file) = &mut self.file {
            file.read_to_end(&mut self.partial)?;
            while let Some(end) = self.partial.iter().position(|b| *b == b'\n') {
                let rest = self.partial.split_off(end + 1);
                let mut line = std::mem::replace(&mut self.partial, rest);
                line.pop();
                lines.push(line);
            }
        }
        Ok(lines)
    }

    /// Whether the path now names another file than the one open, as after
    /// a rotation; or a file appeared where there was none.
    fn replaced(&self) -> bool {
        let Ok(current) = fs::metadata(&self.path) else {
            return false;
        };
        match &self.file {
            None => true,
            Some(file) => file
                .metadata()
                .map(|open| (open.dev(), open.ino()) != (current.dev(), current.ino()))
                .unwrap_or(true),
        }
    }
}

/// Reads the log under `root` the way Docker serves events: with `since` or
/// `until`, the history in that window first; then, unless `until` has
/// passed, new events as they are written, until `until`. Calls `emit` for
/// each matching event, and with none each time it waits for more, and stops
/// when that fails.
pub fn read(
    root: &Path,
    window: &Window,
    mut emit: impl FnMut(Option<&Event>) -> Result<()>,
) -> Result<()> {
    let since = window.since.map(nanos);
    let until = window.until.map(nanos);
    let pass = |line: &[u8], emit: &mut dyn FnMut(Option<&Event>) -> Result<()>| -> Result<()> {
        let Ok(event) = serde_json::from_slice::<Event>(line) else {
            return Ok(());
        };
        let after = since.is_none_or(|since| event.time_nano >= since);
        let before = until.is_none_or(|until| event.time_nano <= until);
        if after && before && event.matches(&window.filters) {
            emit(Some(&event))?;
        }
        Ok(())
    };
    let history = since.is_some() || until.is_some();
    if history {
        let mut rotated = Tail::open(root.join(ROTATED), false)?;
        for line in rotated.lines()? {
            pass(&line, &mut emit)?;
        }
    }
    let mut tail = Tail::open(root.join(LOG), !history)?;
    loop {
        for line in tail.lines()? {
            pass(&line, &mut emit)?;
        }
        if window.until.is_some_and(|until| SystemTime::now() > until) {
            return Ok(());
        }
        if tail.replaced() {
            // Finish the old file, then follow the new one from its start.
            for line in tail.lines()? {
                pass(&line, &mut emit)?;
            }
            tail = Tail::open(root.join(LOG), false)?;
            continue;
        }
        emit(None)?;
        thread::sleep(POLL);
    }
}

/// `bocker events`: shows the store's events, as `docker events` does.
#[derive(clap::Args, Debug)]
pub struct Options {
    /// Show events created since this time: a Unix timestamp, an RFC 3339
    /// date and time, or a duration before now such as 10m
    #[arg(long)]
    since: Option<String>,
    /// Stream events until this time, in the same forms as --since
    #[arg(long)]
    until: Option<String>,
    /// Filter events (key=value), as in docker events
    #[arg(short, long = "filter")]
    filter: Vec<String>,
    /// json, or a Go template
    #[arg(long)]
    format: Option<String>,
}

/// Parses a time the way the Docker CLI does for `--since` and `--until`.
pub fn parse_time(text: &str, now: SystemTime) -> Result<SystemTime> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime};
    if let Some(time) = crate::engine_api::parse_timestamp(text) {
        return Ok(time);
    }
    if let Ok(nanos) = crate::image::config::duration_nanos(text) {
        return Ok(now
            .checked_sub(Duration::from_nanos(nanos))
            .unwrap_or(UNIX_EPOCH));
    }
    if let Some(later) = text.strip_prefix('-')
        && let Ok(nanos) = crate::image::config::duration_nanos(later)
    {
        return Ok(now + Duration::from_nanos(nanos));
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Ok(time.into());
    }
    let text = text.strip_suffix('Z').unwrap_or(text);
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M"))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .ok()
                .and_then(|date| date.and_hms_opt(0, 0, 0))
        });
    match naive {
        Some(naive) => Ok(naive.and_utc().into()),
        None => {
            bail!("invalid time {text:?}: use a Unix timestamp, an RFC 3339 time or a duration")
        }
    }
}

/// Docker's default line: time, type, action, actor, then sorted attributes.
fn line(event: &Event) -> String {
    use chrono::{DateTime, Utc};
    let at = UNIX_EPOCH + Duration::from_nanos(event.time_nano);
    let mut text = format!(
        "{} {} {} {}",
        DateTime::<Utc>::from(at).format("%Y-%m-%dT%H:%M:%S%.9fZ"),
        event.kind,
        event.action,
        event.actor.id
    );
    if !event.actor.attributes.is_empty() {
        let attributes: Vec<String> = event
            .actor
            .attributes
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        text.push_str(&format!(" ({})", attributes.join(", ")));
    }
    text
}

/// A JSON value as a template value.
fn template_value(value: &serde_json::Value) -> gtmpl::Value {
    use serde_json::Value as Json;
    match value {
        Json::Null => gtmpl::Value::Nil,
        Json::Bool(value) => gtmpl::Value::from(*value),
        Json::Number(number) => match (number.as_u64(), number.as_i64()) {
            (Some(value), _) => gtmpl::Value::from(value),
            (_, Some(value)) => gtmpl::Value::from(value),
            _ => gtmpl::Value::from(number.as_f64().unwrap_or_default()),
        },
        Json::String(text) => gtmpl::Value::from(text.as_str()),
        Json::Array(items) => gtmpl::Value::Array(items.iter().map(template_value).collect()),
        Json::Object(fields) => gtmpl::Value::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), template_value(value)))
                .collect(),
        ),
    }
}

/// The event with the field names Docker's templates use.
fn template_context(event: &Event) -> gtmpl::Context {
    let value = serde_json::json!({
        "Status": event.status.clone().unwrap_or_default(),
        "ID": event.id.clone().unwrap_or_default(),
        "From": event.from.clone().unwrap_or_default(),
        "Type": event.kind,
        "Action": event.action,
        "Actor": { "ID": event.actor.id, "Attributes": event.actor.attributes },
        "Scope": event.scope,
        "Time": event.time,
        "TimeNano": event.time_nano,
    });
    gtmpl::Context::from(template_value(&value))
}

/// Runs `bocker events`.
pub fn print(store: &Store, options: &Options) -> Result<()> {
    let now = SystemTime::now();
    let mut filters: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for filter in &options.filter {
        let Some((key, value)) = filter.split_once('=') else {
            bail!("bad format of filter (expected name=value): {filter}");
        };
        filters
            .entry(key.to_owned())
            .or_default()
            .push(value.to_owned());
    }
    check_filters(&filters)?;
    let window = Window {
        since: options
            .since
            .as_deref()
            .map(|t| parse_time(t, now))
            .transpose()?,
        until: options
            .until
            .as_deref()
            .map(|t| parse_time(t, now))
            .transpose()?,
        filters,
    };
    let template = match options.format.as_deref() {
        None | Some("" | "json") => None,
        Some(body) => Some(format::parse_template("events", body)?),
    };
    let json = options.format.as_deref() == Some("json");
    let stdout = std::io::stdout();
    read(&store.root, &window, |event| {
        let Some(event) = event else {
            return Ok(());
        };
        let mut out = stdout.lock();
        if json {
            serde_json::to_writer(&mut out, event)?;
            writeln!(out)?;
        } else if let Some(template) = &template {
            format::write_template(&mut out, template, false, [template_context(event)])?;
        } else {
            writeln!(out, "{}", line(event))?;
        }
        out.flush()?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(action: &str, at: u64) -> Event {
        Event::new(
            "container",
            action,
            "abc123",
            BTreeMap::from([
                ("name".into(), "web".into()),
                ("image".into(), "img".into()),
                ("team".into(), "a".into()),
            ]),
            UNIX_EPOCH + Duration::from_secs(at),
        )
    }

    fn history(root: &Path, since: u64, until: u64) -> Vec<String> {
        let window = Window {
            since: Some(UNIX_EPOCH + Duration::from_secs(since)),
            until: Some(UNIX_EPOCH + Duration::from_secs(until)),
            filters: BTreeMap::new(),
        };
        let mut actions = Vec::new();
        read(root, &window, |e| {
            actions.extend(e.map(|event| event.action.clone()));
            Ok(())
        })
        .unwrap();
        actions
    }

    #[test]
    fn parses_dockers_times() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let at = |text| {
            parse_time(text, now)
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        assert_eq!(at("1700000000"), 1_700_000_000);
        assert_eq!(at("1700000000.5"), 1_700_000_000);
        assert_eq!(at("10m"), 1_000_000 - 600);
        assert_eq!(at("1h30m"), 1_000_000 - 5400);
        assert_eq!(at("2023-11-14T22:13:20Z"), 1_700_000_000);
        assert_eq!(at("2023-11-14T23:13:20+01:00"), 1_700_000_000);
        assert_eq!(at("2023-11-14T22:13:20"), 1_700_000_000);
        assert_eq!(at("2023-11-14"), 1_699_920_000);
        assert_eq!(at("2023-11-14T22:13"), 1_699_999_980);
        assert_eq!(at("2023-11-14T22:13Z"), 1_699_999_980);
        assert_eq!(at("-10m"), 1_000_000 + 600);
        assert!(parse_time("soon", now).is_err());
        assert!(parse_time("-1", now).is_err());
    }

    #[test]
    fn prints_dockers_default_line() {
        let mut e = event("start", 1_700_000_000);
        e.time_nano += 5;
        assert_eq!(
            line(&e),
            "2023-11-14T22:13:20.000000005Z container start abc123 (image=img, name=web, team=a)"
        );
        e.actor.attributes.clear();
        assert!(line(&e).ends_with("start abc123"));
    }

    #[test]
    fn matches_dockers_filters() {
        let event = event("start", 1);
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
        assert!(check_filters(&BTreeMap::from([("colour".into(), vec![])])).is_err());
    }

    #[test]
    fn matches_names_and_exec_actions_by_prefix_as_docker_does() {
        let matches = |event: &Event, key: &str, values: &[&str]| {
            let values = values.iter().map(|v| (*v).to_owned()).collect();
            event.matches(&BTreeMap::from([(key.to_owned(), values)]))
        };
        let exec = event("exec_start: sh -c ls", 1);
        assert!(matches(&exec, "event", &["exec_start"]));
        assert!(matches(&exec, "event", &["die", "exec_start"]));
        assert!(!matches(&exec, "event", &["exec_create"]));
        assert!(!matches(&exec, "event", &["exec"]));
        assert!(!matches(&event("restart", 1), "event", &["re"]));
        let network = Event::new(
            "network",
            "connect",
            "f00d",
            BTreeMap::from([("name".into(), "blue".into())]),
            UNIX_EPOCH,
        );
        assert!(matches(&network, "network", &["blue"]));
        assert!(matches(&network, "network", &["bl"]));
        assert!(matches(&network, "network", &["f0"]));
        assert!(!matches(&network, "network", &["green"]));
        assert!(!matches(&network, "volume", &["data"]));
        let volume = Event::new("volume", "create", "data", BTreeMap::new(), UNIX_EPOCH);
        assert!(matches(&volume, "volume", &["data"]));
        assert!(!matches(&volume, "network", &["blue"]));
        assert!(matches(&event("start", 1), "container", &["we"]));
        assert!(!matches(&volume, "container", &["web"]));
    }

    #[test]
    fn a_long_command_keeps_its_attributes() {
        let long = event(&format!("exec_create: {}", "x".repeat(100_000)), 1);
        let line = long.line().unwrap();
        assert!(line.len() < LINE_LIMIT + 1);
        let kept: Event = serde_json::from_slice(&line).unwrap();
        assert!(kept.action.starts_with("exec_create: xxx"));
        assert_eq!(kept.actor.attributes["name"], "web");
    }

    #[test]
    fn reads_a_window_of_history() {
        let root = tempfile::tempdir().unwrap();
        for (action, at) in [("create", 10), ("start", 20), ("die", 30)] {
            append(root.path(), &event(action, at)).unwrap();
        }
        assert_eq!(history(root.path(), 0, 100), ["create", "start", "die"]);
        assert_eq!(history(root.path(), 15, 25), ["start"]);
        assert!(history(root.path(), 40, 50).is_empty());
    }

    #[test]
    fn concurrent_writers_keep_whole_lines() {
        let root = tempfile::tempdir().unwrap();
        let long = "x".repeat(3000);
        let writers: Vec<_> = (0..4)
            .map(|n| {
                let root = root.path().to_owned();
                let long = long.clone();
                thread::spawn(move || {
                    for i in 0..200 {
                        let mut e = event(&format!("w{n}-{i}"), 1);
                        e.actor.attributes.insert("long".into(), long.clone());
                        e.actor
                            .attributes
                            .insert("longer".into(), long.clone() + "y");
                        append(&root, &e).unwrap();
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let text = fs::read_to_string(root.path().join(LOG)).unwrap();
        let mut count = 0;
        for line in text.lines() {
            assert!(line.len() < LINE_LIMIT, "{}", line.len());
            let event: Event = serde_json::from_str(line).unwrap();
            assert_eq!(event.actor.attributes["name"], "web");
            count += 1;
        }
        assert_eq!(count, 800);
    }

    #[test]
    fn rotates_and_reads_across_the_rotated_file() {
        let root = tempfile::tempdir().unwrap();
        let filler = "y".repeat(400);
        let mut written = 0;
        while !root.path().join(ROTATED).exists() {
            let mut e = event("old", 10);
            e.actor.attributes.insert("filler".into(), filler.clone());
            append(root.path(), &e).unwrap();
            written += 1;
        }
        append(root.path(), &event("new", 20)).unwrap();
        assert!(fs::metadata(root.path().join(LOG)).unwrap().len() < LIMIT);
        let actions = history(root.path(), 0, 100);
        assert_eq!(actions.len(), written + 1);
        assert_eq!(actions.last().unwrap(), "new");
    }

    #[test]
    fn follows_new_events_until_the_deadline() {
        let root = tempfile::tempdir().unwrap();
        append(root.path(), &event("before", 1)).unwrap();
        let path = root.path().to_owned();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            append(
                &path,
                &Event::new(
                    "image",
                    "tag",
                    "sha256:1",
                    BTreeMap::new(),
                    SystemTime::now(),
                ),
            )
            .unwrap();
        });
        let window = Window {
            since: None,
            until: Some(SystemTime::now() + Duration::from_millis(600)),
            filters: BTreeMap::from([("type".into(), vec!["image".into()])]),
        };
        let mut seen = Vec::new();
        read(root.path(), &window, |e| {
            seen.extend(e.map(|event| event.action.clone()));
            Ok(())
        })
        .unwrap();
        writer.join().unwrap();
        assert_eq!(seen, ["tag"]);
    }
}

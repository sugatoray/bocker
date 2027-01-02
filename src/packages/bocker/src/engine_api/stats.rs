//! `GET /containers/{id}/stats`, what a container uses, from the same numbers
//! as `bocker stats`. The client computes the percentages.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use super::{Outcome, Query, Reply, read, stream::find_container};
use crate::{
    containers::stats::{Sample, clock_frequency},
    store::Store,
};

/// The time between two samples, as in Docker.
const INTERVAL: Duration = Duration::from_secs(1);

/// Routes `/containers/{id}/stats`, or `None` for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    root: &Path,
) -> Option<Result<Outcome>> {
    let id = path
        .strip_prefix("/containers/")?
        .strip_suffix("/stats")
        .filter(|id| method == "GET" && !id.is_empty() && !id.contains('/'))?;
    Some(stats(root, &super::percent_decode(id), query))
}

fn stats(root: &Path, reference: &str, query: &Query) -> Result<Outcome> {
    let store = read::store(root);
    let id = find_container(&store, reference)?.id;
    let hz = clock_frequency()?;
    if !query.flag("stream", true) {
        let mut last = Moment::take(&store, &id, hz)?;
        if last.running && !query.flag("one-shot", false) {
            thread::sleep(INTERVAL);
            let before = last;
            last = Moment::take(&store, &id, hz)?;
            last.follow(&before);
        }
        return Ok(Reply::json(200, last.document).into());
    }
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            out.flush()?;
            let mut before: Option<Moment> = None;
            loop {
                let mut now = match Moment::take(&store, &id, hz) {
                    Ok(now) => now,
                    // The samples of a container end when it is removed.
                    Err(_) if store.resolve_container(&id).is_err() => return Ok(()),
                    Err(error) => return Err(std::io::Error::other(error)),
                };
                if let Some(before) = &before {
                    now.follow(before);
                }
                // In one piece, as some clients read a document per chunk.
                out.write_all(format!("{}\n", now.document).as_bytes())?;
                // Fails once the client has gone.
                out.flush()?;
                before = Some(now);
                thread::sleep(INTERVAL);
            }
        }),
    })
}

/// The document for one sample of a container.
struct Moment {
    running: bool,
    document: Value,
}

impl Moment {
    fn take(store: &Store, id: &str, hz: u64) -> Result<Self> {
        let container = store.resolve_container(id)?;
        let sample = store.sample(&container.key, hz)?;
        let mut document = json!({
            "id": container.id,
            "name": format!("/{}", container.name),
            "os_type": "linux",
            "read": "0001-01-01T00:00:00Z",
            "preread": "0001-01-01T00:00:00Z",
            "cpu_stats": cpu(&Sample::default()),
            "precpu_stats": cpu(&Sample::default()),
            "memory_stats": {},
            "pids_stats": {},
            "blkio_stats": disk(None),
            "num_procs": 0,
            "storage_stats": {},
        });
        let running = sample.is_some();
        if let Some((_, sample)) = sample {
            let now: DateTime<Utc> = SystemTime::now().into();
            document["read"] = json!(now.to_rfc3339_opts(SecondsFormat::Nanos, true));
            document["cpu_stats"] = cpu(&sample);
            document["cpu_stats"]["system_cpu_usage"] = json!(system_cpu(hz)?);
            document["cpu_stats"]["online_cpus"] = json!(online_cpus());
            document["memory_stats"] = json!({
                "usage": sample.memory,
                "stats": sample.memory_parts,
                "limit": sample.memory_limit,
            });
            document["pids_stats"]["current"] = json!(sample.threads);
            if let Some(limit) = sample.threads_limit {
                document["pids_stats"]["limit"] = json!(limit);
            }
            document["blkio_stats"] = disk(Some(&sample));
            if !sample.network.is_empty() {
                document["networks"] = networks(&sample);
            }
        }
        Ok(Self { running, document })
    }

    /// Takes the sample before this one into the document.
    fn follow(&mut self, before: &Self) {
        if self.running {
            self.document["preread"] = before.document["read"].clone();
            self.document["precpu_stats"] = before.document["cpu_stats"].clone();
        }
    }
}

fn cpu(sample: &Sample) -> Value {
    let [total, kernel, user] = sample.cpu;
    let [periods, throttled, lost] = sample.throttling;
    json!({
        "cpu_usage": {
            "total_usage": total,
            "usage_in_kernelmode": kernel,
            "usage_in_usermode": user,
        },
        "throttling_data": {
            "periods": periods,
            "throttled_periods": throttled,
            "throttled_time": lost,
        },
    })
}

/// Docker's lists of the disk counters. With cgroup v2, only the bytes have
/// values.
fn disk(sample: Option<&Sample>) -> Value {
    let bytes = sample.map(|sample| {
        let mut bytes = Vec::new();
        for ([major, minor], values) in &sample.disk {
            for (op, value) in ["read", "write"].iter().zip(values) {
                bytes.push(json!({"major": major, "minor": minor, "op": op, "value": value}));
            }
        }
        bytes
    });
    json!({
        "io_service_bytes_recursive": bytes,
        "io_serviced_recursive": null,
        "io_queue_recursive": null,
        "io_service_time_recursive": null,
        "io_wait_time_recursive": null,
        "io_merged_recursive": null,
        "io_time_recursive": null,
        "sectors_recursive": null,
    })
}

fn networks(sample: &Sample) -> Value {
    const COUNTERS: [(&str, usize); 8] = [
        ("rx_bytes", 0),
        ("rx_packets", 1),
        ("rx_errors", 2),
        ("rx_dropped", 3),
        ("tx_bytes", 8),
        ("tx_packets", 9),
        ("tx_errors", 10),
        ("tx_dropped", 11),
    ];
    let interfaces = sample.network.iter().map(|(name, counters)| {
        let values = COUNTERS.map(|(key, field)| (key.to_owned(), json!(counters[field])));
        (name.clone(), Value::Object(values.into_iter().collect()))
    });
    Value::Object(interfaces.collect::<Map<_, _>>())
}

/// Nanoseconds that all CPUs of the computer have passed, also idle.
fn system_cpu(hz: u64) -> Result<u64> {
    let stat = fs::read_to_string("/proc/stat")?;
    let line = stat.lines().next().context("empty /proc/stat")?;
    // User, nice, system, idle, iowait, irq and softirq, as Docker adds them.
    let ticks: u64 = line
        .split_whitespace()
        .skip(1)
        .take(7)
        .filter_map(|field| field.parse::<u64>().ok())
        .sum();
    Ok(ticks * (1_000_000_000 / hz))
}

fn online_cpus() -> i64 {
    unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.max(1)
}

use super::{Container, Store, processes::processes};
use crate::{events::format::RowFormat, image::size_text};
use anyhow::{Context, Result, ensure};
use clap::Args;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, IsTerminal, StdoutLock, Write},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

#[derive(Args)]
pub struct Stats {
    /// Include inactive containers
    #[arg(short, long)]
    all: bool,
    /// Print one sample and exit
    #[arg(long)]
    no_stream: bool,
    /// Print full container IDs
    #[arg(long)]
    no_trunc: bool,
    /// Table, json or a Go template
    #[arg(long, default_value = "table")]
    format: String,
    #[arg(value_name = "CONTAINER")]
    containers: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Sample {
    cpu_seconds: f64,
    pub memory: u64,
    limit: u64,
    pub threads: u64,
    pub disk: [u64; 2],
    pub network: [u64; 2],
}

fn counter(data: &str, key: &str) -> Option<u64> {
    data.lines().find_map(|line| {
        let mut items = line.split_whitespace();
        if items.next()? != key {
            return None;
        }
        items.next()?.parse().ok()
    })
}

// A runtime can inherit the caller's cgroup. Never charge that entire group to one workload.
fn dedicated_group(pid: u32, key: &str) -> Option<PathBuf> {
    let membership = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = membership
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))?;
    if path.split('/').next_back()? != key || path.split('/').any(|part| part == "..") {
        return None;
    }
    let dir = PathBuf::from("/sys/fs/cgroup").join(path);
    let members = fs::read_to_string(dir.join("cgroup.procs")).ok()?;
    let contains = |id: u32| members.lines().any(|line| line.parse() == Ok(id));
    (contains(pid) && !contains(std::process::id())).then_some(dir)
}

fn network(pid: u32) -> [u64; 2] {
    let mut totals = [0; 2];
    let dir = PathBuf::from(format!("/proc/{pid}"));
    if let (Ok(ns), Ok(host)) = (
        fs::read_link(dir.join("ns/net")),
        fs::read_link("/proc/self/ns/net"),
    ) && ns != host
        && let Ok(data) = fs::read_to_string(dir.join("net/dev"))
    {
        for (name, fields) in data.lines().filter_map(|s| s.split_once(':')) {
            if name.trim() == "lo" {
                continue;
            }
            let mut values = fields.split_whitespace().step_by(8);
            for total in &mut totals {
                *total += values
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(0);
            }
        }
    }
    totals
}

impl Sample {
    fn read(pid: u32, key: &str, hz: f64) -> Result<(u64, Self)> {
        let children = processes(pid)?;
        let start = children[0].start;
        let mut sample = Self {
            limit: counter(&fs::read_to_string("/proc/meminfo")?, "MemTotal:").unwrap_or_default()
                * 1024,
            network: network(pid),
            ..Self::default()
        };
        for process in children {
            sample.cpu_seconds += process.cpu as f64 / hz;
            let dir = PathBuf::from(format!("/proc/{}", process.pid));
            let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
            sample.memory += counter(&status, "VmRSS:").unwrap_or_default() * 1024;
            sample.threads += counter(&status, "Threads:").unwrap_or(1);
            if let Ok(io) = fs::read_to_string(dir.join("io")) {
                sample.disk[0] += counter(&io, "read_bytes:").unwrap_or_default();
                sample.disk[1] += counter(&io, "write_bytes:").unwrap_or_default();
            }
        }
        if let Some(dir) = dedicated_group(pid, key) {
            let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap_or_default();
            if let Some(cpu) = counter(&read("cpu.stat"), "usage_usec") {
                sample.cpu_seconds = cpu as f64 / 1e6;
            }
            if let Ok(current) = read("memory.current").trim().parse::<u64>() {
                sample.memory = current.saturating_sub(
                    counter(&read("memory.stat"), "inactive_file").unwrap_or_default(),
                );
            }
            if let Ok(limit) = read("memory.max").trim().parse::<u64>() {
                sample.limit = limit.min(sample.limit);
            }
            if let Ok(n) = read("pids.current").trim().parse() {
                sample.threads = n;
            }
            if let Ok(io) = fs::read_to_string(dir.join("io.stat")) {
                for (i, key) in ["rbytes=", "wbytes="].iter().enumerate() {
                    sample.disk[i] = io
                        .split_whitespace()
                        .filter_map(|v| v.strip_prefix(key)?.parse::<u64>().ok())
                        .sum();
                }
            }
        }
        Ok((start, sample))
    }
}

type Row = BTreeMap<&'static str, String>;
const KEYS: [&str; 9] = [
    "ID",
    "Name",
    "CPUPerc",
    "MemUsage",
    "MemPerc",
    "NetIO",
    "BlockIO",
    "PIDs",
    "Container",
];
fn row(values: [String; 9]) -> Row {
    KEYS.into_iter().zip(values).collect()
}
pub(crate) fn memory(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024.0 {
            let text = format!("{value:.3}");
            return format!("{}{unit}", text.trim_end_matches('0').trim_end_matches('.'));
        }
        value /= 1024.0;
    }
    unreachable!()
}

/// What one container uses now.
pub(crate) struct Usage {
    pub record: Container,
    /// Percent of one processor.
    pub cpu: f64,
    pub sample: Sample,
}

/// Two counters in a cell.
pub(crate) fn pair([a, b]: [u64; 2]) -> String {
    format!("{} / {}", size_text(a, true), size_text(b, true))
}

impl Usage {
    pub(crate) fn memory(&self) -> String {
        format!(
            "{} / {}",
            memory(self.sample.memory),
            memory(self.sample.limit)
        )
    }

    pub(crate) fn memory_percent(&self) -> String {
        let limit = self.sample.limit.max(1) as f64;
        format!("{:.2}%", 100.0 * self.sample.memory as f64 / limit)
    }

    /// The cells of `stats`. `reference` is what the container was asked for
    /// with.
    fn row(&self, no_trunc: bool, reference: Option<&String>) -> Row {
        let id = if no_trunc {
            &self.record.id
        } else {
            &self.record.id[..12]
        };
        row([
            id.into(),
            self.record.name.clone(),
            format!("{:.2}%", self.cpu),
            self.memory(),
            self.memory_percent(),
            pair(self.sample.network),
            pair(self.sample.disk),
            self.sample.threads.to_string(),
            reference.cloned().unwrap_or_else(|| id.into()),
        ])
    }
}

fn format(text: &str) -> Result<RowFormat> {
    RowFormat::parse(
        "stats",
        text,
        "{{.ID}}\t{{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.NetIO}}\t{{.BlockIO}}\t{{.PIDs}}",
    )
}

fn header() -> Row {
    row([
        "CONTAINER ID",
        "NAME",
        "CPU %",
        "MEM USAGE / LIMIT",
        "MEM %",
        "NET I/O",
        "BLOCK I/O",
        "PIDS",
        "CONTAINER",
    ]
    .map(String::from))
}

impl Store {
    pub fn stats(&self, options: Stats) -> Result<()> {
        let format = format(&options.format)?;
        let names = &options.containers;
        let select = || {
            if names.is_empty() {
                return self.container_records();
            }
            names
                .iter()
                .map(|name| self.resolve_container(name))
                .collect()
        };
        // One that is named is shown in any state.
        let all = options.all || !names.is_empty();
        self.watch_usage(all, !options.no_stream, select, |usages, output| {
            let rows: Vec<Row> = usages
                .iter()
                .enumerate()
                .map(|(index, usage)| usage.row(options.no_trunc, names.get(index)))
                .collect();
            format.write(output, &header(), &rows)
        })
    }

    /// Shows what these containers use, as `stats` does.
    pub(crate) fn stats_of(
        &self,
        text: &str,
        no_trunc: bool,
        all: bool,
        stream: bool,
        select: impl Fn() -> Result<Vec<Container>>,
    ) -> Result<()> {
        let format = format(text)?;
        self.watch_usage(all, stream, select, |usages, output| {
            let rows: Vec<Row> = usages
                .iter()
                .map(|usage| usage.row(no_trunc, Some(&usage.record.id)))
                .collect();
            format.write(output, &header(), &rows)
        })
    }

    /// Hands over what the selected containers use, and with `stream` again
    /// every second. Only `all` includes those that don't run.
    pub(crate) fn watch_usage(
        &self,
        all: bool,
        stream: bool,
        select: impl Fn() -> Result<Vec<Container>>,
        show: impl Fn(&[Usage], &mut StdoutLock) -> Result<()>,
    ) -> Result<()> {
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        ensure!(hz > 0, "missing system clock frequency");
        let mut output = io::stdout().lock();
        let mut previous = BTreeMap::<_, (Instant, f64)>::new();
        let mut first = true;
        loop {
            let mut usages = Vec::new();
            let mut current = BTreeMap::new();
            for record in select()? {
                let state = self.state(&record.key)?;
                let mut cpu = 0.0;
                let sample = if matches!(state["status"].as_str(), Some("running" | "paused")) {
                    let pid = state["pid"]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| *n > 0)
                        .context("missing container PID")?;
                    let (start, sample) = Sample::read(pid, &record.key, hz as f64)?;
                    let key = (record.id.clone(), pid, start);
                    let now = Instant::now();
                    if let Some(&(then, seconds)) = previous.get(&key) {
                        let elapsed = now.duration_since(then).as_secs_f64();
                        if elapsed > 0.0 {
                            cpu = (sample.cpu_seconds - seconds).max(0.0) * 100.0 / elapsed;
                        }
                    }
                    current.insert(key, (now, sample.cpu_seconds));
                    sample
                } else if all {
                    Sample::default()
                } else {
                    continue;
                };
                usages.push(Usage {
                    record,
                    cpu,
                    sample,
                });
            }
            previous = current;
            if first && !previous.is_empty() {
                first = false;
                thread::sleep(Duration::from_millis(150));
                continue;
            }
            first = false;
            if stream && output.is_terminal() {
                write!(output, "\x1b[2J\x1b[H")?;
            }
            show(&usages, &mut output)?;
            output.flush()?;
            if !stream {
                return Ok(());
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}

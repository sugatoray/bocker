use super::{Container, Store, processes::processes};
use crate::{events::format::RowFormat, image::size_text};
use anyhow::{Context, Result};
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

/// What a running container has used since its start, and its limits.
#[derive(Default)]
pub(crate) struct Sample {
    /// Nanoseconds of CPU time: in all, in the kernel and in user mode.
    pub(crate) cpu: [u64; 3],
    /// The periods of a CPU limit, those throttled, and the nanoseconds lost.
    pub(crate) throttling: [u64; 3],
    /// Bytes of memory, with the files that the kernel can drop.
    pub(crate) memory: u64,
    /// The kernel's `memory.stat`. Empty without a cgroup of its own.
    pub(crate) memory_parts: BTreeMap<String, u64>,
    pub(crate) memory_limit: u64,
    pub(crate) threads: u64,
    pub(crate) threads_limit: Option<u64>,
    /// Bytes read and written, by the device's numbers. `0:0` stands for all
    /// devices, when only the processes tell.
    pub(crate) disk: BTreeMap<[u64; 2], [u64; 2]>,
    /// The counters of `/proc/net/dev` of each network interface.
    pub(crate) network: BTreeMap<String, Vec<u64>>,
}

/// A process can get the ID of one that ended, so its start time belongs to
/// the key.
type Process = (u32, u64);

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

/// The interfaces of a container with a network of its own, without `lo`.
fn network(pid: u32) -> BTreeMap<String, Vec<u64>> {
    let dir = PathBuf::from(format!("/proc/{pid}"));
    if let (Ok(ns), Ok(host)) = (
        fs::read_link(dir.join("ns/net")),
        fs::read_link("/proc/self/ns/net"),
    ) && ns != host
        && let Ok(data) = fs::read_to_string(dir.join("net/dev"))
    {
        return interfaces(&data);
    }
    BTreeMap::new()
}

fn interfaces(data: &str) -> BTreeMap<String, Vec<u64>> {
    data.lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, fields)| {
            let counters = fields.split_whitespace().map_while(|n| n.parse().ok());
            (name.trim().to_owned(), counters.collect::<Vec<_>>())
        })
        .filter(|(name, counters)| name != "lo" && counters.len() == 16)
        .collect()
}

/// The bytes that `io.stat` has for each device.
fn devices(io: &str) -> BTreeMap<[u64; 2], [u64; 2]> {
    io.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (major, minor) = words.next()?.split_once(':')?;
            let mut bytes = [0; 2];
            for word in words {
                match word.split_once('=')? {
                    ("rbytes", value) => bytes[0] = value.parse().ok()?,
                    ("wbytes", value) => bytes[1] = value.parse().ok()?,
                    _ => {}
                }
            }
            Some(([major.parse().ok()?, minor.parse().ok()?], bytes))
        })
        .collect()
}

impl Sample {
    fn read(pid: u32, key: &str, hz: u64) -> Result<(Process, Self)> {
        let children = processes(pid)?;
        let start = children[0].start;
        let mut sample = Self {
            memory_limit: counter(&fs::read_to_string("/proc/meminfo")?, "MemTotal:")
                .unwrap_or_default()
                * 1024,
            network: network(pid),
            ..Self::default()
        };
        let mut disk = [0; 2];
        for process in children {
            let [user, kernel] = process.cpu.map(|ticks| ticks * 1_000_000_000 / hz);
            for (total, used) in sample.cpu.iter_mut().zip([user + kernel, kernel, user]) {
                *total += used;
            }
            let dir = PathBuf::from(format!("/proc/{}", process.pid));
            let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
            sample.memory += counter(&status, "VmRSS:").unwrap_or_default() * 1024;
            sample.threads += counter(&status, "Threads:").unwrap_or(1);
            if let Ok(io) = fs::read_to_string(dir.join("io")) {
                disk[0] += counter(&io, "read_bytes:").unwrap_or_default();
                disk[1] += counter(&io, "write_bytes:").unwrap_or_default();
            }
        }
        if disk != [0; 2] {
            sample.disk.insert([0, 0], disk);
        }
        if let Some(dir) = dedicated_group(pid, key) {
            let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap_or_default();
            let cpu = read("cpu.stat");
            let nanos = |key: &str| counter(&cpu, key).map(|usec| usec * 1000);
            if let Some(total) = nanos("usage_usec") {
                sample.cpu = [
                    total,
                    nanos("system_usec").unwrap_or_default(),
                    nanos("user_usec").unwrap_or_default(),
                ];
            }
            sample.throttling = [
                counter(&cpu, "nr_periods").unwrap_or_default(),
                counter(&cpu, "nr_throttled").unwrap_or_default(),
                nanos("throttled_usec").unwrap_or_default(),
            ];
            if let Ok(current) = read("memory.current").trim().parse::<u64>() {
                sample.memory = current;
                sample.memory_parts = read("memory.stat")
                    .lines()
                    .filter_map(|line| line.split_once(' '))
                    .filter_map(|(key, value)| Some((key.to_owned(), value.trim().parse().ok()?)))
                    .collect();
            }
            if let Ok(limit) = read("memory.max").trim().parse::<u64>() {
                sample.memory_limit = limit.min(sample.memory_limit);
            }
            if let Ok(n) = read("pids.current").trim().parse() {
                sample.threads = n;
                sample.threads_limit = read("pids.max").trim().parse().ok();
            }
            if let Ok(io) = fs::read_to_string(dir.join("io.stat")) {
                sample.disk = devices(&io);
            }
        }
        Ok(((pid, start), sample))
    }

    /// The memory that Docker shows: without the files that the kernel drops
    /// first when memory is short.
    pub(crate) fn shown_memory(&self) -> u64 {
        let dropped = self.memory_parts.get("inactive_file");
        self.memory.saturating_sub(dropped.copied().unwrap_or(0))
    }

    /// Bytes received and sent on all interfaces.
    pub(crate) fn network_bytes(&self) -> [u64; 2] {
        [0, 8].map(|field| self.network.values().map(|counters| counters[field]).sum())
    }

    /// Bytes read and written on all devices.
    pub(crate) fn disk_bytes(&self) -> [u64; 2] {
        [0, 1].map(|field| self.disk.values().map(|bytes| bytes[field]).sum())
    }
}

/// Clock ticks in a second.
pub(crate) fn clock_frequency() -> Result<u64> {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(hz)
        .ok()
        .filter(|hz| *hz > 0)
        .context("missing system clock frequency")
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
            memory(self.sample.shown_memory()),
            memory(self.sample.memory_limit)
        )
    }

    pub(crate) fn memory_percent(&self) -> String {
        let limit = self.sample.memory_limit.max(1) as f64;
        format!("{:.2}%", 100.0 * self.sample.shown_memory() as f64 / limit)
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
            pair(self.sample.network_bytes()),
            pair(self.sample.disk_bytes()),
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
    /// What a container uses now, or `None` if it doesn't run.
    pub(crate) fn sample(&self, key: &str, hz: u64) -> Result<Option<(Process, Sample)>> {
        let running = || -> Result<Option<u64>> {
            let state = self.state(key)?;
            let running = matches!(state["status"].as_str(), Some("running" | "paused"));
            Ok(running.then(|| state["pid"].as_u64().unwrap_or(0)))
        };
        let Some(pid) = running()? else {
            return Ok(None);
        };
        let pid = u32::try_from(pid)
            .ok()
            .filter(|n| *n > 0)
            .context("missing container PID")?;
        match Sample::read(pid, key, hz) {
            Ok(sample) => Ok(Some(sample)),
            // It can end while its processes are read.
            Err(_) if running()?.is_none() => Ok(None),
            Err(error) => Err(error),
        }
    }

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
        let hz = clock_frequency()?;
        let mut output = io::stdout().lock();
        let mut previous = BTreeMap::<_, (Instant, u64)>::new();
        let mut first = true;
        loop {
            let mut usages = Vec::new();
            let mut current = BTreeMap::new();
            for record in select()? {
                let mut cpu = 0.0;
                let sample = if let Some((process, sample)) = self.sample(&record.key, hz)? {
                    let key = (record.id.clone(), process);
                    let now = Instant::now();
                    if let Some(&(then, before)) = previous.get(&key) {
                        let elapsed = now.duration_since(then).as_nanos();
                        if elapsed > 0 {
                            cpu = sample.cpu[0].saturating_sub(before) as f64 * 100.0
                                / elapsed as f64;
                        }
                    }
                    current.insert(key, (now, sample.cpu[0]));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_kernels_counters() {
        let found = interfaces(
            "Inter-|   Receive  |  Transmit\n face |bytes packets|bytes packets\n\
             \x20   lo: 9 9 0 0 0 0 0 0 9 9 0 0 0 0 0 0\n\
             \x20 eth0: 1 2 3 4 0 0 0 0 5 6 7 8 0 0 0 0\n\
             eth1:10 0 0 0 0 0 0 0 20 0 0 0 0 0 0 0\n",
        );
        assert_eq!(found.keys().collect::<Vec<_>>(), ["eth0", "eth1"]);
        let sample = Sample {
            network: found,
            disk: devices(
                "8:0 rbytes=1 wbytes=2 rios=3 wios=4 dbytes=0 dios=0\n\
                 259:1 rbytes=10 wbytes=20 rios=0 wios=0 dbytes=0 dios=0\n7:0\n",
            ),
            memory: 100,
            memory_parts: BTreeMap::from([("inactive_file".to_owned(), 30)]),
            ..Sample::default()
        };
        assert_eq!(sample.network_bytes(), [11, 25]);
        assert_eq!(sample.disk[&[259, 1]], [10, 20]);
        assert_eq!(sample.disk_bytes(), [11, 22]);
        assert_eq!(sample.shown_memory(), 70);
    }
}

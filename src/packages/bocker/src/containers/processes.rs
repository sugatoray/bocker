use std::{collections::BTreeSet, fs, os::unix::fs::MetadataExt, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use clap::Args;

use super::{Container, Store, listing::write_table};

#[derive(Args)]
pub struct Top {
    container: String,
    /// Process options, such as -eo pid,ppid,comm
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    options: Vec<String>,
}

pub(super) struct Process {
    pub(super) pid: u32,
    parent: u32,
    uid: u32,
    name: String,
    args: String,
    pub(super) start: u64,
    /// Clock ticks in user mode and in the kernel.
    pub(super) cpu: [u64; 2],
    tty: String,
}

fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl Process {
    fn read(pid: u32) -> Result<Self> {
        let dir = PathBuf::from(format!("/proc/{pid}"));
        let stat = fs::read(dir.join("stat"))?;
        let stat = String::from_utf8_lossy(&stat);
        // The comm field can itself contain whitespace and closing parentheses.
        let (name, tail) = stat.rsplit_once(") ").context("bad process stat")?;
        let name = clean(name.split_once('(').context("missing comm")?.1);
        let fields: Vec<_> = tail.split_whitespace().collect();
        ensure!(fields.len() >= 20, "incomplete process stat");
        let uid = fs::metadata(&dir)?.uid();
        let args = fs::read(dir.join("cmdline")).unwrap_or_default();
        let args = if args.is_empty() {
            format!("[{name}]")
        } else {
            clean(String::from_utf8_lossy(&args).trim_end_matches('\0'))
        };
        let tty = if fields[4] == "0" {
            "?".to_string()
        } else {
            fs::read_link(dir.join("fd/0"))
                .ok()
                .and_then(|p| {
                    p.strip_prefix("/dev/")
                        .ok()
                        .map(|s| clean(&s.to_string_lossy()))
                })
                .unwrap_or_else(|| "?".into())
        };
        Ok(Self {
            pid,
            parent: fields[1].parse()?,
            uid,
            name,
            args,
            tty,
            start: fields[19].parse()?,
            cpu: [fields[11].parse()?, fields[12].parse()?],
        })
    }

    fn ticks(&self) -> u64 {
        self.cpu.iter().sum()
    }
}

fn namespace(pid: u32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/ns/pid")).ok()
}

fn cgroup(pid: u32) -> Option<String> {
    let all = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let own = all.lines().find_map(|line| line.strip_prefix("0::"));
    own.map(str::to_owned)
}

pub(super) fn processes(init: u32) -> Result<Vec<Process>> {
    let first = Process::read(init).context("read container init process")?;
    let started = first.start;
    let mut pids = BTreeSet::from([init]);
    // Active exec sessions can have a runtime parent outside the PID namespace.
    let isolated = namespace(init)
        .zip(namespace(std::process::id()))
        .filter(|(ns, host)| ns != host);
    let group = cgroup(init);
    let mut children = std::collections::HashMap::<u32, Vec<u32>>::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if let Some((ns, _)) = &isolated {
            // Another container can share the namespace.
            if namespace(pid).as_ref() == Some(ns) && cgroup(pid) == group {
                pids.insert(pid);
            }
        } else {
            // Some kernels omit task/*/children. Use parent IDs for the
            // fallback without reading unrelated process arguments.
            let Ok(stat) = fs::read(entry.path().join("stat")) else {
                continue;
            };
            if let Some(parent) = String::from_utf8_lossy(&stat)
                .rsplit_once(") ")
                .and_then(|(_, s)| s.split_whitespace().nth(1)?.parse::<u32>().ok())
            {
                children.entry(parent).or_default().push(pid);
            }
        }
    }
    let mut queue = vec![init];
    while let Some(pid) = queue.pop() {
        for child in children.remove(&pid).unwrap_or_default() {
            if pids.insert(child) {
                queue.push(child);
            }
        }
    }
    let mut result = vec![first];
    for pid in pids {
        if pid != init
            && let Ok(process) = Process::read(pid)
            && process.start >= started
        {
            result.push(process);
        }
    }
    ensure!(
        Process::read(init)?.start == started,
        "container init process changed"
    );
    Ok(result)
}

fn columns(args: &[String]) -> Result<Vec<(&str, &str)>> {
    let mut spec = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "-e" | "-f" | "-ef" | "-fe" | "-A" => (),
            "-eo" | "-o" | "-fo" | "--format" => {
                spec = Some(args.next().context("missing process columns")?.as_str())
            }
            _ if flag.starts_with("-o") => spec = Some(&flag[2..]),
            _ => bail!("unsupported top option {flag}"),
        }
    }
    let mut cols = Vec::new();
    for field in spec
        .unwrap_or("uid,pid,ppid,c,stime,tty,time,cmd")
        .split([',', ' '])
        .filter(|s| !s.is_empty())
    {
        let (key, label) = field
            .split_once('=')
            .map_or((field, None), |(key, text)| (key, Some(text)));
        let default = match key {
            "uid" => "UID",
            "pid" => "PID",
            "ppid" => "PPID",
            "c" => "C",
            "stime" => "STIME",
            "tty" => "TTY",
            "time" => "TIME",
            "cmd" => "CMD",
            "comm" | "args" => "COMMAND",
            _ => bail!("unsupported top column {key}"),
        };
        cols.push((key, label.unwrap_or(default)));
    }
    ensure!(!cols.is_empty(), "missing process columns");
    Ok(cols)
}

impl Store {
    pub fn top(&self, options: Top) -> Result<()> {
        // Before the container, as a wrong option is the first to be seen.
        columns(&options.options)?;
        let record = self.resolve_container(&options.container)?;
        let table = self.process_table(&record, &options.options)?;
        write_table(&mut std::io::stdout().lock(), table.into_iter())
    }

    /// The processes of a running container below their headings.
    pub(crate) fn process_table(
        &self,
        record: &Container,
        options: &[String],
    ) -> Result<Vec<Vec<String>>> {
        let cols = columns(options)?;
        let state = self.state(&record.key)?;
        ensure!(
            matches!(state["status"].as_str(), Some("running" | "paused")),
            "container {} is not running",
            record.name
        );
        let pid = state["pid"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .context("missing container PID")?;
        let rows = processes(pid)?;
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        ensure!(hz > 0, "missing system clock frequency");
        let uptime = fs::read_to_string("/proc/uptime")?
            .split_whitespace()
            .next()
            .context("missing uptime")?
            .parse::<f64>()?;
        let boot = std::time::SystemTime::now() - std::time::Duration::from_secs_f64(uptime);
        let mut table = Vec::new();
        if cols.iter().any(|(_, label)| !label.is_empty()) {
            table.push(cols.iter().map(|(_, label)| (*label).to_owned()).collect());
        }
        for row in rows {
            let started = row.start as f64 / hz as f64;
            let date = DateTime::<Utc>::from(boot + std::time::Duration::from_secs_f64(started));
            let seconds = row.ticks() / hz as u64;
            let cells = cols
                .iter()
                .map(|(key, _)| match *key {
                    "pid" => row.pid.to_string(),
                    "ppid" => row.parent.to_string(),
                    "uid" => row.uid.to_string(),
                    "c" => ((row.ticks() as f64 * 100.0 / hz as f64 / (uptime - started).max(0.01))
                        as u64)
                        .to_string(),
                    "stime" => date.format("%H:%M").to_string(),
                    "tty" => row.tty.clone(),
                    "time" => format!(
                        "{:02}:{:02}:{:02}",
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    ),
                    "comm" => row.name.clone(),
                    _ => row.args.clone(),
                })
                .collect::<Vec<_>>();
            table.push(cells);
        }
        Ok(table)
    }
}

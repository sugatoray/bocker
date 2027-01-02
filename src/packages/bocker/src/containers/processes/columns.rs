//! The columns of `top`, with the names, titles and values of `ps`.

use std::{cmp::Ordering, collections::HashMap, fs};

use anyhow::{Context, Result, ensure};

use super::Process;

/// How many characters of a user or group `ps` shows by default.
const NAME_WIDTH: usize = 8;
const PAGE_KB: u64 = 4;
const DAY: i64 = 24 * 60 * 60;

/// What the values of all processes are made from.
pub(super) struct Host {
    /// Clock ticks in a second.
    hz: u64,
    booted: i64,
    now: i64,
    uptime: u64,
    memory_kb: u64,
    users: HashMap<u32, String>,
    groups: HashMap<u32, String>,
}

fn names(path: &str) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        let mut fields = line.split(':');
        if let (Some(name), Some(Ok(id))) = (fields.next(), fields.nth(1).map(str::parse)) {
            names.entry(id).or_insert_with(|| name.to_owned());
        }
    }
    names
}

fn number_after(text: &str, label: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(label))?;
    line.split_whitespace().next()?.parse().ok()
}

/// A time of this computer's time zone, in a format of `strftime`.
fn local(time: i64, format: &std::ffi::CStr) -> String {
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    let mut buffer = [0u8; 64];
    let length = unsafe {
        libc::localtime_r(&time, &mut parts);
        libc::strftime(
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            format.as_ptr(),
            &parts,
        )
    };
    String::from_utf8_lossy(&buffer[..length]).into_owned()
}

impl Host {
    pub(super) fn read() -> Result<Self> {
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        ensure!(hz > 0, "missing system clock frequency");
        let uptime = fs::read_to_string("/proc/uptime")?;
        let uptime = uptime.split('.').next().context("missing uptime")?;
        let booted = number_after(&fs::read_to_string("/proc/stat")?, "btime")
            .context("missing boot time")?;
        let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        Ok(Self {
            hz: hz as u64,
            booted: booted as i64,
            now: now.as_secs() as i64,
            uptime: uptime.trim().parse()?,
            memory_kb: number_after(&memory, "MemTotal:").unwrap_or(0),
            users: names("/etc/passwd"),
            groups: names("/etc/group"),
        })
    }

    fn started(&self, row: &Process) -> i64 {
        self.booted + (row.start / self.hz) as i64
    }

    fn elapsed(&self, row: &Process) -> u64 {
        self.uptime.saturating_sub(row.start / self.hz)
    }

    /// Tenths of a percent of one processor, over the life of the process.
    fn cpu(&self, row: &Process) -> u64 {
        (row.ticks() * 1000 / self.hz)
            .checked_div(self.elapsed(row))
            .unwrap_or(0)
    }

    fn short_start(&self, row: &Process) -> String {
        let started = self.started(row);
        let same = |format| local(started, format) == local(self.now, format);
        let format = if !same(c"%Y") {
            c"%Y"
        } else if !same(c"%j") {
            c"%b%d"
        } else {
            c"%H:%M"
        };
        local(started, format)
    }

    fn user(&self, row: &Process, which: usize) -> String {
        name(&self.users, row.owner("Uid:", which).unwrap_or(row.uid))
    }

    fn group(&self, row: &Process, which: usize) -> String {
        match row.owner("Gid:", which) {
            Some(id) => name(&self.groups, id),
            None => "?".into(),
        }
    }
}

fn name(names: &HashMap<u32, String>, id: u32) -> String {
    names.get(&id).cloned().unwrap_or_else(|| id.to_string())
}

/// `[DD-]HH:MM:SS`
fn clock(seconds: u64) -> String {
    let time = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    );
    match seconds / (DAY as u64) {
        0 => time,
        days => format!("{days:02}-{time}"),
    }
}

fn tenths(value: u64) -> String {
    format!("{}.{}", value / 10, value % 10)
}

impl Process {
    /// A field of `/proc/PID/stat`, numbered as in its manual page.
    fn stat<T: std::str::FromStr + Default>(&self, number: usize) -> T {
        self.stat
            .get(number - 3)
            .and_then(|field| field.parse().ok())
            .unwrap_or_default()
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(format!("/proc/{}/{name}", self.pid)).unwrap_or_default()
    }

    /// The real (0) or effective (1) owner.
    fn owner(&self, label: &str, which: usize) -> Option<u32> {
        let status = self.file("status");
        let line = status.lines().find_map(|line| line.strip_prefix(label))?;
        line.split_whitespace().nth(which)?.parse().ok()
    }

    /// `stat` has only an estimate of it.
    fn resident_kb(&self) -> u64 {
        number_after(&self.file("status"), "VmRSS:").unwrap_or(0)
    }

    /// The state and its flags, such as `Ss+`.
    fn state_flags(&self) -> String {
        let mut flags: String = self.stat(3);
        let nice: i64 = self.stat(19);
        if nice != 0 {
            flags.push(if nice < 0 { '<' } else { 'N' });
        }
        if number_after(&self.file("status"), "VmLck:").is_some_and(|locked| locked > 0) {
            flags.push('L');
        }
        let (group, session, foreground): (i64, i64, i64) =
            (self.stat(5), self.stat(6), self.stat(8));
        if session == i64::from(self.pid) {
            flags.push('s');
        }
        if self.stat::<u64>(20) > 1 {
            flags.push('l');
        }
        if group == foreground {
            flags.push('+');
        }
        flags
    }

    fn with_end(&self, text: &str) -> String {
        if self.stat::<String>(3) == "Z" {
            format!("{text} <defunct>")
        } else {
            text.to_owned()
        }
    }
}

type Value = fn(&Process, &Host) -> String;

/// The names of each column, its title and its value.
const COLUMNS: &[(&[&str], &str, Value)] = &[
    (&["pid", "tgid"], "PID", |row, _| row.pid.to_string()),
    (&["ppid"], "PPID", |row, _| row.parent.to_string()),
    (&["pgid", "pgrp"], "PGID", |row, _| row.stat(5)),
    (&["sid", "session"], "SID", |row, _| row.stat(6)),
    (&["sess"], "SESS", |row, _| row.stat(6)),
    (&["tpgid"], "TPGID", |row, _| row.stat(8)),
    (&["lwp", "spid"], "LWP", |row, _| row.pid.to_string()),
    (&["tid"], "TID", |row, _| row.pid.to_string()),
    (&["uid", "euid"], "UID", |row, _| {
        row.owner("Uid:", 1).unwrap_or(row.uid).to_string()
    }),
    (&["user", "uname"], "USER", |row, host| host.user(row, 1)),
    // `-f` shows the name below the title of the number.
    (&["-uid"], "UID", |row, host| host.user(row, 1)),
    (&["euser"], "EUSER", |row, host| host.user(row, 1)),
    (&["ruser"], "RUSER", |row, host| host.user(row, 0)),
    (&["gid", "egid"], "GID", |row, _| {
        let id = row.owner("Gid:", 1);
        id.map_or("?".into(), |id| id.to_string())
    }),
    (&["group"], "GROUP", |row, host| host.group(row, 1)),
    (&["egroup"], "EGROUP", |row, host| host.group(row, 1)),
    (&["rgroup"], "RGROUP", |row, host| host.group(row, 0)),
    (&["c"], "C", |row, host| {
        (host.cpu(row) / 10).min(99).to_string()
    }),
    (&["%cpu", "pcpu"], "%CPU", |row, host| tenths(host.cpu(row))),
    (&["%mem", "pmem"], "%MEM", |row, host| {
        let used = row.resident_kb() * 1000;
        tenths(used.checked_div(host.memory_kb).unwrap_or(0))
    }),
    (&["vsz", "vsize"], "VSZ", |row, _| {
        (row.stat::<u64>(23) / 1024).to_string()
    }),
    (&["rss", "rssize", "rsz"], "RSS", |row, _| {
        row.resident_kb().to_string()
    }),
    (&["sz"], "SZ", |row, _| {
        (row.stat::<u64>(23) / 1024 / PAGE_KB).to_string()
    }),
    (&["tty", "tt"], "TT", |row, _| row.tty.clone()),
    (&["tname"], "TTY", |row, _| row.tty.clone()),
    (&["stat"], "STAT", |row, _| row.state_flags()),
    (&["s", "state"], "S", |row, _| row.stat(3)),
    (&["f", "flag", "flags"], "F", |row, _| {
        (row.stat::<u64>(9) >> 6 & 7).to_string()
    }),
    (&["ni", "nice"], "NI", |row, _| row.stat(19)),
    (&["pri"], "PRI", |row, _| {
        (39 - row.stat::<i64>(18)).to_string()
    }),
    // `-l` and `l` have scales of their own.
    (&["opri"], "PRI", |row, _| {
        (60 + row.stat::<i64>(18)).to_string()
    }),
    (&["priority"], "PRI", |row, _| row.stat(18)),
    (&["rtprio"], "RTPRIO", |row, _| match row.stat(40) {
        0u64 => "-".into(),
        priority => priority.to_string(),
    }),
    (&["cls", "class", "policy"], "CLS", |row, _| {
        match row.stat(41) {
            0u64 => "TS".into(),
            1 => "FF".into(),
            2 => "RR".into(),
            3 => "B".into(),
            5 => "IDL".into(),
            6 => "DLN".into(),
            other => format!("#{other}"),
        }
    }),
    (&["nlwp"], "NLWP", |row, _| row.stat(20)),
    (&["thcount"], "THCNT", |row, _| row.stat(20)),
    (&["psr"], "PSR", |row, _| row.stat(39)),
    (&["addr"], "ADDR", |_, _| "-".into()),
    (&["wchan"], "WCHAN", |row, _| {
        match row.file("wchan").as_str() {
            "" | "0" => "-".into(),
            name => name.to_owned(),
        }
    }),
    (&["start_time"], "START", |row, host| host.short_start(row)),
    (&["bsdstart"], "START", |row, host| host.short_start(row)),
    (&["stime"], "STIME", |row, host| host.short_start(row)),
    (&["start"], "STARTED", |row, host| {
        let started = host.started(row);
        let recent = host.now - started < DAY;
        local(started, if recent { c"%H:%M:%S" } else { c"%b %d" })
    }),
    (&["lstart"], "STARTED", |row, host| {
        local(host.started(row), c"%a %b %e %H:%M:%S %Y")
    }),
    (&["etime"], "ELAPSED", |row, host| {
        let time = clock(host.elapsed(row));
        time.strip_prefix("00:").unwrap_or(&time).to_owned()
    }),
    (&["etimes"], "ELAPSED", |row, host| {
        host.elapsed(row).to_string()
    }),
    (&["time", "cputime"], "TIME", |row, host| {
        clock(row.ticks() / host.hz)
    }),
    (&["cputimes", "times"], "TIME", |row, host| {
        (row.ticks() / host.hz).to_string()
    }),
    (&["bsdtime"], "TIME", |row, host| {
        let seconds = row.ticks() / host.hz;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }),
    (&["cgroup"], "CGROUP", |row, _| {
        let all = row.file("cgroup");
        let own: Vec<&str> = all.lines().filter(|group| !group.ends_with(":/")).collect();
        if own.is_empty() {
            "-".into()
        } else {
            own.join(",")
        }
    }),
    (&["comm", "ucomm"], "COMMAND", |row, _| {
        row.with_end(&row.name)
    }),
    (&["ucmd"], "CMD", |row, _| row.with_end(&row.name)),
    (&["fname"], "COMMAND", |row, _| {
        row.name.chars().take(8).collect()
    }),
    (&["args", "command"], "COMMAND", |row, _| {
        row.with_end(&row.args)
    }),
    (&["cmd"], "CMD", |row, _| row.with_end(&row.args)),
];

/// A column of the table.
#[derive(Clone)]
pub(super) struct Column {
    name: String,
    pub(super) title: String,
    width: Option<usize>,
    value: Value,
}

impl Column {
    /// A column by its name, such as `pid`, or `user:20` for a wider one.
    pub(super) fn named(name: &str) -> Option<Self> {
        let (name, width) = match name.split_once(':') {
            Some((name, width)) => (name, Some(width.parse().ok().filter(|width| *width > 0)?)),
            None => (name, None),
        };
        let (_, title, value) = COLUMNS.iter().find(|(names, ..)| names.contains(&name))?;
        Some(Self {
            name: name.to_owned(),
            title: (*title).to_owned(),
            width,
            value: *value,
        })
    }

    pub(super) fn cell(&self, row: &Process, host: &Host) -> String {
        let text = (self.value)(row, host);
        let width = match self.name.as_str() {
            "-uid" | "user" | "uname" | "euser" | "ruser" | "group" | "egroup" | "rgroup" => {
                self.width.unwrap_or(NAME_WIDTH)
            }
            "wchan" => {
                return text
                    .chars()
                    .take(self.width.unwrap_or(usize::MAX))
                    .collect();
            }
            _ => return text,
        };
        if text.chars().count() <= width {
            return text;
        }
        text.chars().take(width - 1).chain(['+']).collect()
    }

    /// Whether it has the command, which `f` shows as a tree.
    pub(super) fn is_command(&self) -> bool {
        ["comm", "ucomm", "ucmd", "args", "command", "cmd"].contains(&self.name.as_str())
    }

    pub(super) fn compare(&self, a: &Process, b: &Process, host: &Host) -> Ordering {
        // The start and the processor time as text lose their order.
        match self.name.as_str() {
            "start" | "start_time" | "bsdstart" | "stime" | "lstart" => a.start.cmp(&b.start),
            "etime" | "etimes" => b.start.cmp(&a.start),
            "time" | "cputime" | "bsdtime" | "cputimes" | "times" => a.ticks().cmp(&b.ticks()),
            _ => {
                let (a, b) = ((self.value)(a, host), (self.value)(b, host));
                match (a.parse::<f64>(), b.parse::<f64>()) {
                    (Ok(a), Ok(b)) => a.total_cmp(&b),
                    _ => a.cmp(&b),
                }
            }
        }
    }
}

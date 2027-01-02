//! `compose logs`.

use std::{
    collections::BTreeSet,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    thread,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use clap::Args;

use super::{cli::Ansi, members::Member, project::Loaded};
use crate::{
    containers::{
        Container, Progress, STDERR,
        logs::{Log, LogQuery, limit, tail},
        restarting_by_user,
    },
    events::parse_time,
    store::Store,
};

const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The colors of the names, in the order of Docker.
const COLORS: [&str; 10] = [
    "36", "33", "32", "35", "34", "36;1", "33;1", "32;1", "35;1", "34;1",
];

#[derive(Args)]
pub struct Logs {
    // `-f` has another meaning here, so the project's file has only its long
    // form.
    #[arg(long, id = "file", value_name = "FILE", hide = true)]
    _file: Vec<PathBuf>,
    /// Stream new output until the containers stop
    #[arg(short, long)]
    follow: bool,
    /// The container of the service with this number
    #[arg(long)]
    index: Option<u32>,
    /// Print the names without color
    #[arg(long)]
    no_color: bool,
    /// Show output without the container's name before each line
    #[arg(long)]
    no_log_prefix: bool,
    /// Show output since this time: a Unix timestamp, an RFC 3339 time, or a
    /// duration such as 10m
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    since: Option<String>,
    /// Show only this many of the last lines of each container
    #[arg(
        short = 'n',
        long,
        value_name = "LINES",
        default_value = "all",
        allow_hyphen_values = true
    )]
    tail: String,
    /// Show the time of each line
    #[arg(short, long)]
    timestamps: bool,
    /// Show output until this time, in the same forms as --since
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    until: Option<String>,
    services: Vec<String>,
}

/// How the lines of all containers look.
struct Style {
    prefix: bool,
    colors: bool,
    /// The width of the longest name.
    width: AtomicUsize,
}

/// Writes the lines of one container.
struct Writer<'a> {
    style: &'a Style,
    name: String,
    color: &'static str,
    /// The parts of a long line that has not ended yet, for both streams.
    pending: [Vec<u8>; 2],
}

impl Writer<'_> {
    fn add(&mut self, stream: u8, bytes: &[u8]) -> io::Result<()> {
        let stream = usize::from(stream == STDERR);
        self.pending[stream].extend_from_slice(bytes);
        if bytes.ends_with(b"\n") {
            self.flush(stream)?;
        }
        Ok(())
    }

    fn flush(&mut self, stream: usize) -> io::Result<()> {
        let mut line = std::mem::take(&mut self.pending[stream]);
        if line.is_empty() {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            line.push(b'\n');
        }
        // As in Docker, both streams go to standard output.
        let mut out = io::stdout().lock();
        if self.style.prefix {
            let width = self.style.width.load(SeqCst);
            let name = format!("{:width$}  | ", self.name);
            if self.style.colors {
                write!(out, "\x1b[{}m{name}\x1b[0m", self.color)?;
            } else {
                out.write_all(name.as_bytes())?;
            }
        }
        out.write_all(&line)?;
        out.flush()
    }

    /// Shows the lines that the query chooses, and with `follow` those that
    /// come until the container stops.
    fn show(&mut self, store: &Store, key: &str, query: &LogQuery) -> Result<()> {
        store.read_logs(key, query, |log| match log {
            Log::Line(stream, bytes) => self.add(stream, bytes),
            Log::Pause => Ok(()),
        })?;
        (0..2).try_for_each(|stream| self.flush(stream))?;
        Ok(())
    }

    /// Follows a container from run to run, until `over` or its removal.
    fn follow(
        &mut self,
        store: &Store,
        record: &Container,
        mut query: LogQuery,
        over: &AtomicBool,
    ) -> Result<()> {
        let key = &record.key;
        let gone = || !store.container_at(key).is_ok_and(|now| now.id == record.id);
        loop {
            // None before its first run.
            let Some((run, ended)) = store.current_run(key)? else {
                if over.load(SeqCst) || gone() {
                    return Ok(());
                }
                thread::sleep(POLL_INTERVAL);
                continue;
            };
            // The log has an end as long as the run is not in the runtime yet.
            while ended.is_none()
                && !store.is_active(key).unwrap_or(false)
                && store.run_exit(key, &run)?.is_none()
                && !over.load(SeqCst)
                && !gone()
            {
                thread::sleep(POLL_INTERVAL);
            }
            self.show(store, key, &query)?;
            let mut code = store.run_exit(key, &run)?;
            while code.is_none() && !over.load(SeqCst) && !gone() {
                thread::sleep(POLL_INTERVAL);
                code = store.run_exit(key, &run)?;
            }
            if let (Some(code), None) = (code, ended) {
                let again = if is_alive(store, record) {
                    " (restarting)"
                } else {
                    ""
                };
                println!("{} exited with code {code}{again}", self.name);
            }
            // The next run adds to the same file.
            if code.is_some() {
                query.since = limit(Some(store.run_ended(key, &run)?));
                query.tail = None;
            }
            while !gone() && store.current_run(key)?.is_none_or(|(now, _)| now == run) {
                if over.load(SeqCst) {
                    return Ok(());
                }
                thread::sleep(POLL_INTERVAL);
            }
            if gone() {
                return Ok(());
            }
        }
    }
}

/// Whether the container runs, or is about to run again.
fn is_alive(store: &Store, record: &Container) -> bool {
    let restarting = store
        .bundle(&record.key)
        .and_then(|bundle| restarting_by_user(&bundle));
    restarting.unwrap_or(false)
        || matches!(
            store.progress(&record.key),
            Ok(Some(Progress::Restarting(_) | Progress::Running { .. }))
        )
}

impl Logs {
    fn query(&self) -> Result<LogQuery> {
        let now = SystemTime::now();
        let time = |option: &str, text: &Option<String>| {
            text.as_deref()
                .filter(|text| !text.is_empty())
                .map(|text| parse_time(text, now))
                .transpose()
                .with_context(|| format!("--{option}"))
        };
        Ok(LogQuery {
            follow: self.follow,
            tail: tail(&self.tail),
            since: limit(time("since", &self.since)?),
            until: limit(time("until", &self.until)?),
            timestamps: self.timestamps,
            details: false,
        })
    }

    fn members(&self, store: &Store, loaded: &Loaded) -> Result<Vec<Member>> {
        let index = self.index.filter(|index| *index > 0);
        if let (Some(index), [service]) = (index, self.services.as_slice()) {
            return Ok(vec![loaded.numbered(store, service, index)?]);
        }
        let mut members = loaded.members(store, &self.services)?;
        // Without names, the file and its profiles choose the services.
        let all = loaded.files.is_empty() || !self.services.is_empty();
        members.retain(|member| !member.oneoff && (all || loaded.active.contains(&member.service)));
        Ok(members)
    }

    /// Shows the output of the services' containers.
    pub fn run(self, store: &Store, loaded: &Loaded, ansi: Ansi) -> Result<()> {
        ensure!(
            self.index.is_none() || self.services.len() == 1,
            "--index requires one service to be selected"
        );
        let query = self.query()?;
        loaded.check_services(&self.services)?;
        let style = Style {
            prefix: !self.no_log_prefix,
            colors: !self.no_color
                && match ansi {
                    Ansi::Never => false,
                    Ansi::Always => true,
                    Ansi::Auto => {
                        io::stdout().is_terminal()
                            && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
                    }
                },
            width: AtomicUsize::new(0),
        };
        let mut known = BTreeSet::new();
        // A writer for each container that is new since the last call.
        let mut writers = || -> Result<Vec<(Container, Writer)>> {
            let mut members = self.members(store, loaded)?;
            members.retain(|member| !known.contains(&member.record.id));
            let first = known.len();
            let mut writers = Vec::new();
            for member in members {
                let name = member.short_name(&loaded.name).to_owned();
                known.insert(member.record.id.clone());
                if let Err(error) = member.record.log_config().check_readable() {
                    eprintln!(
                        "bocker: warning: can't show the logs of {}: {error:#}",
                        member.record.name
                    );
                    continue;
                }
                style.width.fetch_max(name.chars().count(), SeqCst);
                let color = COLORS[(first + writers.len()) % COLORS.len()];
                let pending = Default::default();
                let style = &style;
                writers.push((
                    member.record,
                    Writer {
                        style,
                        name,
                        color,
                        pending,
                    },
                ));
            }
            Ok(writers)
        };
        if !self.follow {
            for (record, mut writer) in writers()? {
                writer.show(store, &record.key, &query)?;
            }
            return Ok(());
        }

        let over = AtomicBool::new(false);
        let (over, query) = (&over, &query);
        thread::scope(|scope| {
            let mut follow = || -> Result<()> {
                let mut seen = false;
                loop {
                    for (record, mut writer) in writers()? {
                        let query = query.clone();
                        scope.spawn(move || {
                            if let Err(error) = writer.follow(store, &record, query, over)
                                // Nothing is left of a container that is removed.
                                && store.container_at(&record.key).is_ok()
                            {
                                eprintln!("bocker: logs of {}: {error:#}", record.name);
                            }
                        });
                    }
                    // As in Docker, it ends with the last container that runs,
                    // and waits for one if none does yet.
                    let mut alive = false;
                    for member in self.members(store, loaded)? {
                        alive |= is_alive(store, &member.record);
                    }
                    seen |= alive;
                    if seen && !alive
                        || query
                            .until
                            .is_some_and(|until| Some(until) < limit(Some(SystemTime::now())))
                    {
                        return Ok(());
                    }
                    thread::sleep(POLL_INTERVAL);
                }
            };
            let result = follow();
            over.store(true, SeqCst);
            result
        })
    }
}

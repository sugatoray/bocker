//! The stored output of a container as lines, for `logs` and the Engine API.

use std::{
    collections::VecDeque,
    io::{self, BufWriter, Write},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use chrono::{DateTime, Utc};

use super::execution::{self, Follower, Piece, STDERR};
use crate::store::Store;

/// The longest line that is kept whole, as in Docker.
const LONGEST: usize = 16 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Which lines to show, and how. The default is all of them as they are.
#[derive(Clone, Default)]
pub(crate) struct LogQuery {
    /// Wait for more until the container stops.
    pub follow: bool,
    /// Only this many of the last lines that are there.
    pub tail: Option<usize>,
    /// From and up to these times, made with `limit`.
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub timestamps: bool,
    pub details: bool,
}

/// Reads `--tail` as Docker does: what isn't a number from 0 means all.
pub(crate) fn tail(text: &str) -> Option<usize> {
    text.parse().ok()
}

/// Nanoseconds since 1970. Docker takes 0 as no limit.
pub(crate) fn limit(time: Option<SystemTime>) -> Option<u64> {
    time.map(|time| time.duration_since(UNIX_EPOCH).unwrap_or_default())
        .map(|time| time.as_nanos() as u64)
        .filter(|nanos| *nanos > 0)
}

impl LogQuery {
    fn ended(&self) -> bool {
        self.until.is_some() && self.until < limit(Some(SystemTime::now()))
    }

    /// Hands over a line, unless its time is not chosen.
    fn show(&self, line: Line, each: &mut impl FnMut(Log) -> io::Result<()>) -> io::Result<()> {
        // A line without a time can be of any time.
        let before = |limit: u64| line.time.is_some_and(|time| time < limit);
        let after = |limit: u64| line.time.is_some_and(|time| time > limit);
        if self.since.is_some_and(before) || self.until.is_some_and(after) {
            return Ok(());
        }
        let stream = line.stream;
        each(Log::Line(stream, &self.text(line)))
    }

    /// The line with what goes before it.
    fn text(&self, line: Line) -> Vec<u8> {
        if !self.timestamps && !self.details {
            return line.bytes;
        }
        let mut text = Vec::with_capacity(line.bytes.len() + 32);
        if self.timestamps {
            match line.time {
                Some(nanos) => {
                    let time = DateTime::<Utc>::from(UNIX_EPOCH + Duration::from_nanos(nanos));
                    text.extend(time.format("%Y-%m-%dT%H:%M:%S%.9fZ ").to_string().bytes());
                }
                // Docker's time for what has none.
                None => text.extend(b"0001-01-01T00:00:00.000000000Z "),
            }
        }
        if self.details {
            // The list of attributes, which is always empty, and its space.
            text.push(b' ');
        }
        text.extend(line.bytes);
        text
    }
}

/// A line with its end, or a part without one.
struct Line {
    stream: u8,
    time: Option<u64>,
    bytes: Vec<u8>,
}

/// Makes lines of the pieces that the workload wrote.
#[derive(Default)]
struct Lines {
    stdout: Started,
    stderr: Started,
}

/// The line of a stream that has no end yet.
#[derive(Default)]
struct Started {
    time: Option<u64>,
    bytes: Vec<u8>,
}

impl Lines {
    fn add(
        &mut self,
        piece: Piece,
        mut each: impl FnMut(Line) -> io::Result<()>,
    ) -> io::Result<()> {
        let Piece { stream, time, .. } = piece;
        let started = match stream {
            STDERR => &mut self.stderr,
            _ => &mut self.stdout,
        };
        let mut take = |started: &mut Started| {
            each(Line {
                stream,
                time,
                bytes: std::mem::take(&mut started.bytes),
            })
        };
        if piece.bytes.is_empty() && !started.bytes.is_empty() {
            take(started)?;
        }
        for part in piece.bytes.split_inclusive(|byte| *byte == b'\n') {
            let mut rest = part;
            while !rest.is_empty() {
                let (now, later) = rest.split_at(rest.len().min(LONGEST - started.bytes.len()));
                started.bytes.extend(now);
                rest = later;
                if now.ends_with(b"\n") || started.bytes.len() == LONGEST {
                    take(started)?;
                }
            }
        }
        started.time = time;
        Ok(())
    }

    /// The parts that got no end.
    fn rest(&mut self) -> impl Iterator<Item = Line> {
        let Self { stdout, stderr } = std::mem::take(self);
        [(1, stdout), (STDERR, stderr)]
            .into_iter()
            .filter(|(_, started)| !started.bytes.is_empty())
            .map(|(stream, started)| Line {
                stream,
                time: started.time,
                bytes: started.bytes,
            })
    }
}

/// What a reader of logs gets.
pub(crate) enum Log<'a> {
    /// A line of a stream.
    Line(u8, &'a [u8]),
    /// Nothing more is there now.
    Pause,
}

impl Store {
    /// Shows the stored output of a container on stdout and stderr.
    pub(crate) fn logs(&self, name: &str, query: &LogQuery) -> Result<()> {
        let container = self.resolve_container(name)?;
        container.log_config().check_readable()?;
        let key = container.key;
        let mut stdout = BufWriter::new(io::stdout().lock());
        let mut stderr = BufWriter::new(io::stderr().lock());
        self.read_logs(&key, query, |log| match log {
            Log::Line(STDERR, text) => {
                // Keep the order where both go to one terminal.
                stdout.flush()?;
                stderr.write_all(text)
            }
            Log::Line(_, text) => {
                stderr.flush()?;
                stdout.write_all(text)
            }
            Log::Pause => stdout.flush().and_then(|()| stderr.flush()),
        })
    }

    /// Hands over the lines of a container's stored output that the query
    /// chooses, and with `follow` those that come until the container stops.
    pub(crate) fn read_logs(
        &self,
        key: &str,
        query: &LogQuery,
        mut each: impl FnMut(Log) -> io::Result<()>,
    ) -> Result<()> {
        let bundle = self.bundle(key)?;
        let Some(mut log) = Follower::open(&bundle)? else {
            return Ok(());
        };
        let mut show = |line: Line| query.show(line, &mut each);
        let mut lines = Lines::default();
        // What was written before this look at the state is in the file.
        let mut running = query.follow && self.is_active(key)?;
        if let Some(count) = query.tail {
            let mut last = VecDeque::new();
            let mut keep = |line| {
                last.push_back(line);
                if last.len() > count {
                    last.pop_front();
                }
                Ok(())
            };
            log.read(|piece| lines.add(piece, &mut keep))?;
            if !running {
                lines.rest().try_for_each(&mut keep)?;
            }
            last.into_iter().try_for_each(&mut show)?;
        } else {
            log.read(|piece| lines.add(piece, &mut show))?;
        }
        while running && !query.ended() {
            each(Log::Pause)?;
            thread::sleep(POLL_INTERVAL);
            running = self.is_active(key)?;
            if !running {
                // The monitor writes the exit code after the last output.
                let _ = execution::run_times(&bundle, true);
            }
            log.read(|piece| lines.add(piece, |line| query.show(line, &mut each)))?;
        }
        lines
            .rest()
            .try_for_each(|line| query.show(line, &mut each))?;
        each(Log::Pause)?;
        Ok(())
    }

    pub(crate) fn is_active(&self, key: &str) -> Result<bool> {
        Ok(matches!(
            self.state(key)?["status"].as_str(),
            Some("running" | "paused" | "pausing")
        ))
    }
}

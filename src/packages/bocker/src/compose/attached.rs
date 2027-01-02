//! An attached `compose up`: it shows the output of the services while they
//! start and run, and stops them when it is interrupted.

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, ensure};

use super::{
    up::Hooks,
    watch::{Surroundings, Watcher},
};
use crate::{
    containers::{Follower, Progress},
    store::Store,
};

const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// The status of an up that was interrupted, as in Docker.
pub const INTERRUPTED: i32 = 130;

/// The start was given up because the up is about to stop everything.
#[derive(Debug)]
pub struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("interrupted")
    }
}

impl std::error::Error for Interrupted {}

/// When one container's end stops the others.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    Never,
    OnExit,
    OnFailure,
}

/// A container that the up lasts as long as.
pub struct Watched {
    pub service: String,
    pub container: String,
    /// The name shown before its output.
    pub label: String,
    pub shown: bool,
}

pub struct Options {
    pub services: Vec<Watched>,
    /// The containers to stop at the end, in this order.
    pub stop: Vec<String>,
    pub abort: Abort,
    pub exit_code_from: Option<String>,
    pub prefix: bool,
    pub timeout: Option<i64>,
}

static SIGNALS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn record_signal(_: i32) {
    SIGNALS.fetch_add(1, SeqCst);
}

/// Counts the requests to end from now on, instead of ending at once.
pub fn catch_signals() -> io::Result<()> {
    for number in [libc::SIGINT, libc::SIGTERM] {
        let handler = record_signal as *const () as libc::sighandler_t;
        let previous = unsafe { libc::signal(number, handler) };
        if previous == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
        if previous == libc::SIG_IGN {
            // The caller keeps the signal away from us, as nohup and `&` do.
            unsafe { libc::signal(number, libc::SIG_IGN) };
        }
    }
    Ok(())
}

/// Whether one came since `catch_signals`.
pub fn interrupted() -> bool {
    SIGNALS.load(SeqCst) > 0
}

/// Whether another one came, so that the user doesn't want to wait.
pub fn interrupted_again() -> bool {
    SIGNALS.load(SeqCst) > 1
}

/// Output as whole lines with a prefix.
struct Lines {
    prefix: String,
    pending: Vec<u8>,
}

impl Lines {
    /// Writes the lines that are complete, and with `all` the rest too.
    fn write(&mut self, out: &mut impl Write, all: bool) -> io::Result<()> {
        if all && !self.pending.is_empty() && !self.pending.ends_with(b"\n") {
            self.pending.push(b'\n');
        }
        let Some(end) = self.pending.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(());
        };
        let mut text = Vec::with_capacity(end + 1);
        for line in self.pending[..=end].split_inclusive(|byte| *byte == b'\n') {
            text.extend_from_slice(self.prefix.as_bytes());
            text.extend_from_slice(line);
        }
        self.pending.drain(..=end);
        out.write_all(&text)?;
        out.flush()
    }
}

enum State {
    /// The start hasn't run it yet.
    Waiting,
    Running,
    Restarting,
    Ended,
    Removed,
}

/// A container that the up follows.
struct Stream {
    service: String,
    label: String,
    shown: bool,
    key: String,
    bundle: PathBuf,
    /// Tells its folder from that of a later container with the same name.
    folder: (u64, u64),
    log: Follower,
    stdout: Lines,
    stderr: Lines,
    /// The last run seen, and whether its end was too.
    run: Option<(String, bool)>,
    state: State,
    /// It ends because the up replaces or restarts it itself.
    disturbed: bool,
}

fn folder(bundle: &Path) -> io::Result<(u64, u64)> {
    fs::metadata(bundle).map(|folder| (folder.dev(), folder.ino()))
}

impl Stream {
    fn new(store: &Store, watched: &Watched, prefix: &str) -> Result<Self> {
        let key = store.resolve_container(&watched.container)?.key;
        let bundle = store.bundle(&key)?;
        let lines = || Lines {
            prefix: prefix.to_owned(),
            pending: Vec::new(),
        };
        Ok(Self {
            service: watched.service.clone(),
            label: watched.label.clone(),
            shown: watched.shown,
            folder: folder(&bundle)?,
            log: Follower::at_end(&bundle)?,
            stdout: lines(),
            stderr: lines(),
            // An earlier run that has ended isn't part of this up.
            run: store
                .current_run(&key)?
                .and_then(|(run, code)| code.map(|_| (run, true))),
            state: State::Waiting,
            disturbed: false,
            key,
            bundle,
        })
    }

    /// Shows new output, and returns the status of each run that ended.
    fn poll(&mut self, store: &Store) -> Result<Vec<i32>> {
        let mut ended = Vec::new();
        if matches!(self.state, State::Removed) {
            return Ok(ended);
        }
        // Read before the output, all of which comes before the exit status.
        let current = store.current_run(&self.key);
        if !folder(&self.bundle).is_ok_and(|folder| folder == self.folder) {
            self.show(true)?;
            self.state = State::Removed;
            return Ok(ended);
        }
        let Some((run, code)) = current? else {
            return Ok(ended);
        };
        match self.run.take() {
            Some((last, true)) if last == run => {
                self.run = Some((last, true));
                if matches!(self.state, State::Restarting) && !self.again(store, &run)? {
                    self.state = State::Ended;
                }
                return Ok(ended);
            }
            // A run that ended and was followed by the next one since.
            Some((last, false)) if last != run => {
                if let Some(code) = store.run_exit(&self.key, &last)? {
                    self.show(true)?;
                    self.report(code, true)?;
                    ended.push(code);
                }
            }
            _ => {}
        }
        self.state = State::Running;
        self.show(code.is_some())?;
        if let Some(code) = code {
            let again = self.again(store, &run)?;
            self.report(code, again)?;
            ended.push(code);
            if again {
                self.state = State::Restarting;
            } else {
                self.state = State::Ended;
            }
        }
        self.run = Some((run, code.is_some()));
        Ok(ended)
    }

    /// Whether another run follows the one that ended, or has already.
    fn again(&self, store: &Store, ended: &str) -> Result<bool> {
        if crate::containers::restarting_by_user(&self.bundle)?
            || matches!(
                store.progress(&self.key)?,
                Some(Progress::Restarting(_) | Progress::Running { .. })
            )
        {
            return Ok(true);
        }
        // Last, because the next run can start and end between two checks.
        Ok(store
            .current_run(&self.key)
            .is_ok_and(|current| current.is_some_and(|(run, _)| run != ended)))
    }

    fn show(&mut self, all: bool) -> io::Result<()> {
        if !self.shown {
            return Ok(());
        }
        self.log
            .drain(&mut self.stdout.pending, &mut self.stderr.pending)?;
        self.stdout.write(&mut io::stdout().lock(), all)?;
        self.stderr.write(&mut io::stderr().lock(), all)
    }

    fn report(&self, code: i32, again: bool) -> io::Result<()> {
        if !self.shown {
            return Ok(());
        }
        let again = if again { " (restarting)" } else { "" };
        writeln!(
            io::stdout(),
            "{} exited with code {code}{again}",
            self.label
        )
    }
}

#[derive(Default)]
struct Session {
    streams: Mutex<Vec<Stream>>,
    /// All containers are started, or won't be.
    settled: AtomicBool,
    /// The start failed, so nothing more is awaited.
    failed: AtomicBool,
    stopping: AtomicBool,
    /// A watcher replaces or restarts containers. Changes only while
    /// `streams` is locked.
    disturbed: AtomicBool,
    /// Held while containers are replaced, restarted or stopped.
    working: Mutex<()>,
    /// Nothing more is shown.
    over: AtomicBool,
    /// The status of the first container whose end stops the others.
    aborted: Mutex<Option<i32>>,
    /// The status of the service that `--exit-code-from` names.
    chosen: Mutex<Option<i32>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Session {
    fn ending(&self) -> bool {
        interrupted() || lock(&self.aborted).is_some()
    }

    /// Shows the output until every container has ended.
    fn print(&self, store: &Store, options: &Options) -> Result<()> {
        loop {
            let failed = self.failed.load(SeqCst);
            let settled = self.settled.load(SeqCst);
            let mut over = settled;
            let mut streams = lock(&self.streams);
            for stream in streams.iter_mut() {
                for code in stream.poll(store)? {
                    if stream.disturbed {
                        continue;
                    }
                    let mut chosen = lock(&self.chosen);
                    if options.exit_code_from.as_ref() == Some(&stream.service) && chosen.is_none()
                    {
                        *chosen = Some(code);
                    }
                    if options.abort == Abort::OnExit
                        || (options.abort == Abort::OnFailure && code != 0)
                    {
                        lock(&self.aborted).get_or_insert(code);
                    }
                }
                over &= match stream.state {
                    State::Waiting => settled,
                    State::Running | State::Restarting => false,
                    State::Ended | State::Removed => true,
                };
            }
            over &= !self.disturbed.load(SeqCst);
            drop(streams);
            if over || failed {
                return Ok(());
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// Runs `work`, which replaces or restarts containers of a service. Their
    /// end is not one that stops the up.
    fn disturb(
        &self,
        store: &Store,
        service: &str,
        work: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let _working = lock(&self.working);
        ensure!(!self.ending(), Interrupted);
        let mut streams = lock(&self.streams);
        self.disturbed.store(true, SeqCst);
        for stream in streams.iter_mut() {
            stream.disturbed = stream.service == service;
        }
        drop(streams);
        let result = work();
        let mut streams = lock(&self.streams);
        for stream in streams.iter_mut().filter(|stream| stream.disturbed) {
            // Sees what has ended by now. An error comes again when it is
            // looked at the next time.
            let _ = stream.poll(store);
            stream.disturbed = false;
        }
        streams
            .retain(|stream| stream.service != service || !matches!(stream.state, State::Removed));
        self.disturbed.store(false, SeqCst);
        result
    }
}

/// Stops the containers one after the other.
fn stop(store: &Store, options: &Options) {
    for container in &options.stop {
        let mut attempts = 0;
        while store.resolve_container(container).is_ok()
            && let Err(error) = store.stop_or_restart(container, None, options.timeout, false)
        {
            // Ctrl+C reaches the runtime commands that run at the time too.
            attempts += 1;
            if attempts == 3 {
                eprintln!("bocker: could not stop {container}: {error:#}");
                break;
            }
            thread::sleep(POLL_INTERVAL);
        }
    }
}

/// Runs `start` and shows the output of the services until they have ended.
/// Meanwhile the watcher, if there is one, follows the files.
/// Returns the exit status of the command.
pub fn follow(
    store: &Store,
    options: Options,
    start: impl FnOnce(&Hooks) -> Result<()>,
    watcher: Option<&mut Watcher>,
) -> Result<i32> {
    catch_signals()?;
    let labels: Vec<&str> = options
        .services
        .iter()
        .filter(|service| service.shown)
        .map(|service| service.label.as_str())
        .collect();
    let width = labels
        .iter()
        .map(|label| label.chars().count())
        .max()
        .unwrap_or(0);
    eprintln!("Attaching to {}", labels.join(", "));
    let session = Session::default();
    let starting = |container: &str| -> Result<()> {
        if let Some(watched) = options
            .services
            .iter()
            .find(|one| one.container == container)
        {
            let prefix = if options.prefix {
                format!("{:width$}  | ", watched.label)
            } else {
                String::new()
            };
            let stream = Stream::new(store, watched, &prefix)?;
            lock(&session.streams).push(stream);
        }
        Ok(())
    };
    thread::scope(|scope| {
        let session = &session;
        let printer = scope.spawn(|| session.print(store, &options));
        let hooks = Hooks {
            cancelled: &|| session.ending(),
            starting: &starting,
            started: &|container, _| eprintln!("Container {container} Started"),
        };
        let started = start(&hooks);
        let started = match started {
            Err(error) if error.is::<Interrupted>() => Ok(()),
            result => result,
        };
        session.failed.store(started.is_err(), SeqCst);
        session.settled.store(true, SeqCst);
        let options = &options;
        let ender = scope.spawn(move || {
            let mut killed = false;
            while !printer.is_finished() {
                if session.ending() && !session.stopping.swap(true, SeqCst) {
                    eprintln!(
                        "{}",
                        if interrupted() {
                            "Gracefully stopping... (press Ctrl+C again to force)"
                        } else {
                            "Aborting on container exit..."
                        }
                    );
                    scope.spawn(|| {
                        // A container that is being replaced would be missed.
                        let _working = lock(&session.working);
                        stop(store, options);
                    });
                }
                if interrupted_again() && !killed {
                    killed = true;
                    for container in &options.stop {
                        // One that has stopped already can't be killed.
                        let _ = store.kill(container, "KILL");
                    }
                }
                thread::sleep(POLL_INTERVAL);
            }
            session.over.store(true, SeqCst);
            printer.join()
        });
        // On this thread, because it shares the project's settings.
        if started.is_ok()
            && let Some(watcher) = watcher
        {
            watcher.run(&Surroundings {
                cancelled: &|| session.ending() || session.over.load(SeqCst),
                disturb: &|service, work| session.disturb(store, service, || work(&hooks)),
            });
            if !interrupted() {
                watcher.say("Watch disabled");
            }
        }
        let printed = ender
            .join()
            .and_then(|printed| printed)
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        started?;
        printed?;
        Ok(if interrupted() {
            INTERRUPTED
        } else {
            lock(&session.chosen)
                .or(*lock(&session.aborted))
                .unwrap_or(0)
        })
    })
}

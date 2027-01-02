//! `compose watch` and `up --watch`: copies files into the containers, builds
//! again or restarts services when files of `develop.watch` change.
//!
//! It compares the files again and again instead of asking the kernel for
//! events, because those don't pass from macOS or Windows into the VM.

use std::{
    collections::BTreeMap,
    fs::{self, Metadata},
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use clap::{ArgAction, Args};

use super::{
    attached::{self, INTERRUPTED},
    build,
    develop::{Action, Filter, Hook, Rule},
    dry_run,
    owned::active,
    project::Loaded,
    say,
    up::{Hooks, Images, Plan, Recreate, Start, lock_project, selection},
};
use crate::{
    builder,
    containers::{ExecSpec, files},
    registry::PullPolicy,
    status_code,
    store::Store,
};

/// The shortest time between two looks at the files.
const INTERVAL: Duration = Duration::from_millis(300);
/// A look at the files takes at most this part of the time.
const SHARE: u32 = 10;
/// How long changes are collected while there are always new ones.
const PATIENCE: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(50);

#[derive(Args)]
pub struct Watch {
    /// Don't build and start the services first
    #[arg(long)]
    no_up: bool,
    /// Remove an image when a new build takes its name and nothing uses it
    #[arg(
        long,
        value_name = "BOOL",
        default_value_t = true,
        action = ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true",
        hide_possible_values = true
    )]
    prune: bool,
    /// Print nothing of a build, except the output of a step that fails
    #[arg(long)]
    quiet: bool,
    pub(super) services: Vec<String>,
}

/// What a file looked like.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    mode: u32,
    /// These are 0 for a folder: what is in it has its own stamps.
    size: u64,
    modified: (i64, i64),
}

impl Stamp {
    /// None for a socket or a device.
    fn new(file: &Metadata) -> Option<Self> {
        let kind = file.file_type();
        let folder = file.is_dir();
        (folder || file.is_file() || kind.is_symlink()).then(|| Self {
            mode: file.mode(),
            size: if folder { 0 } else { file.size() },
            modified: if folder {
                (0, 0)
            } else {
                (file.mtime(), file.mtime_nsec())
            },
        })
    }
}

impl Stamp {
    fn folder(&self) -> bool {
        self.mode & libc::S_IFMT == libc::S_IFDIR
    }
}

/// The files of a rule, with their paths from its own, which is the empty one.
type Snapshot = BTreeMap<PathBuf, Stamp>;

fn snapshot(root: &Path, filter: &Filter) -> io::Result<Snapshot> {
    let mut found = Snapshot::new();
    let file = match fs::metadata(root) {
        Err(error) if missing(&error) => return Ok(found),
        file => file?,
    };
    let mut folders = Vec::new();
    let mut add = |path: PathBuf, file: &Metadata, folders: &mut Vec<PathBuf>| {
        let Some(stamp) = Stamp::new(file) else {
            return;
        };
        if file.is_dir() && !filter.skips(&path) {
            folders.push(path.clone());
        }
        if filter.takes(&path, file.is_dir()) {
            found.insert(path, stamp);
        }
    };
    add(PathBuf::new(), &file, &mut folders);
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(root.join(&folder)) {
            Err(error) if missing(&error) => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            match entry.metadata() {
                Err(error) if missing(&error) => {}
                file => add(folder.join(entry.file_name()), &file?, &mut folders),
            }
        }
    }
    Ok(found)
}

/// Whether the error says that there is nothing to see. Others can pass, and
/// don't mean that the files are gone.
fn missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::NotADirectory
    )
}

/// The paths that are new, changed or gone, each folder before what is in it.
/// Of a folder that is gone, only itself.
fn changes(before: &Snapshot, now: &Snapshot) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = now
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.clone())
        .collect();
    // The last path that is no folder any more, if it was one.
    let mut gone: Option<&Path> = None;
    for path in before.keys() {
        if gone.is_some_and(|folder| path.starts_with(folder)) {
            continue;
        }
        match now.get(path) {
            Some(stamp) if stamp.folder() => {}
            Some(_) => gone = Some(path),
            None => {
                gone = Some(path);
                paths.push(path.clone());
            }
        }
    }
    paths.sort();
    paths
}

/// A rule of a service, and what its files were when it was last followed.
struct Watched<'a> {
    service: &'a str,
    rule: &'a Rule,
    root: PathBuf,
    filter: Filter,
    files: Snapshot,
}

impl Watched<'_> {
    /// Each path with its place in the containers.
    fn places(&self, paths: Vec<PathBuf>) -> Vec<files::Update> {
        let target = self.rule.target.as_deref().unwrap_or_default();
        let target = builder::clean(Path::new(target));
        paths
            .into_iter()
            .map(|path| {
                let whole = path.as_os_str().is_empty();
                files::Update {
                    // With a `/` at the end, it would be looked for in a file.
                    source: if whole {
                        self.root.clone()
                    } else {
                        self.root.join(&path)
                    },
                    target: if whole {
                        target.clone()
                    } else {
                        target.join(&path)
                    },
                    whole,
                }
            })
            .collect()
    }
}

/// What the changes of one look ask for, for one service.
#[derive(Default)]
struct Work<'a> {
    updates: Vec<files::Update>,
    restart: bool,
    rebuild: bool,
    hooks: Vec<&'a Hook>,
}

/// Something that ends and starts containers.
type Disturbance<'a> = &'a dyn Fn(&Hooks) -> Result<()>;

/// What a watcher works in.
pub struct Surroundings<'a> {
    pub cancelled: &'a dyn Fn() -> bool,
    /// Runs something that ends containers of a service and starts them, or
    /// others instead of them.
    pub disturb: &'a dyn Fn(&str, Disturbance) -> Result<()>,
}

pub struct Watcher<'a> {
    store: &'a Store,
    loaded: &'a Loaded,
    rules: Vec<Watched<'a>>,
    /// Whether to remove the images that a build leaves without a name.
    prune: bool,
    quiet: bool,
    /// What comes before the messages.
    mark: &'static str,
}

impl<'a> Watcher<'a> {
    /// Finds the rules of the services. What changes from now on counts.
    pub fn new(store: &'a Store, loaded: &'a Loaded, services: &'a [String]) -> Result<Self> {
        let mut rules = Vec::new();
        for service in services {
            let config = &loaded.project.services[service];
            for rule in config.develop.iter().flat_map(|develop| &develop.watch) {
                ensure!(
                    rule.action != Action::Rebuild || config.build.is_some(),
                    "can't watch service {service:?} with action rebuild without a build context"
                );
                let root = PathBuf::from(loaded.full_path(&rule.path));
                let filter = rule.filter(&root, loaded.build_filter(service)?)?;
                rules.push(Watched {
                    service,
                    rule,
                    files: snapshot(&root, &filter)?,
                    root,
                    filter,
                });
            }
        }
        ensure!(
            !rules.is_empty(),
            "none of the selected services is configured for watch, consider setting a 'develop' section"
        );
        Ok(Self {
            store,
            loaded,
            rules,
            prune: true,
            quiet: false,
            mark: "",
        })
    }

    /// For an attached `up`, whose own output is between the messages.
    pub fn marked(self, quiet: bool) -> Self {
        Self {
            mark: "⦿ ",
            quiet,
            ..self
        }
    }

    pub fn say(&self, message: &str) {
        say(format_args!("{}{message}", self.mark));
    }

    /// Follows the rules until it is cancelled.
    pub fn run(&mut self, around: &Surroundings) {
        self.say("Watch enabled");
        for watched in &self.rules {
            if watched.rule.initial_sync && watched.rule.action.syncs() {
                let all = watched.files.keys().cloned().collect();
                self.copy(watched.service, &watched.places(all));
            }
        }
        // The files at the last look, and when it first saw a change.
        let mut last: Option<(Vec<Snapshot>, Instant)> = None;
        let mut pause = INTERVAL;
        loop {
            let began = Instant::now();
            while began.elapsed() < pause {
                if (around.cancelled)() {
                    return;
                }
                thread::sleep(TICK);
            }
            let began = Instant::now();
            let rules = self.rules.iter();
            let looked: io::Result<Vec<_>> = rules
                .map(|watched| snapshot(&watched.root, &watched.filter))
                .collect();
            pause = INTERVAL.max(began.elapsed() * SHARE);
            // A file that can't be read now is looked at again later.
            let Ok(now) = looked else {
                continue;
            };
            let same = |files: &[Snapshot]| files.iter().eq(now.iter());
            if self.rules.iter().map(|rule| &rule.files).eq(now.iter()) {
                last = None;
                continue;
            }
            // Something may still write, so they must be the same twice.
            let since = match &last {
                Some((_, since)) => *since,
                None => began,
            };
            let settled = last.as_ref().is_some_and(|(files, _)| same(files));
            if settled || since.elapsed() >= PATIENCE {
                self.follow(now, around);
                last = None;
            } else {
                last = Some((now, since));
            }
        }
    }

    /// Does what the rules say about the files that changed.
    fn follow(&mut self, now: Vec<Snapshot>, around: &Surroundings) {
        let mut all: Vec<(&str, Work)> = Vec::new();
        for (watched, now) in self.rules.iter_mut().zip(now) {
            let paths = changes(&watched.files, &now);
            watched.files = now;
            if paths.is_empty() {
                continue;
            }
            if all
                .last()
                .is_none_or(|(service, _)| *service != watched.service)
            {
                all.push((watched.service, Work::default()));
            }
            let Some((_, work)) = all.last_mut() else {
                continue;
            };
            let Rule { action, exec, .. } = watched.rule;
            work.rebuild |= *action == Action::Rebuild;
            work.restart |= action.restarts();
            if *action == Action::SyncExec {
                work.hooks.extend(exec);
            }
            if action.syncs() {
                work.updates.extend(watched.places(paths));
            }
        }
        for (service, work) in &all {
            if !work.updates.is_empty() {
                let number = work.updates.len();
                self.say(&format!(
                    "Syncing service {service:?} after {number} changes were detected"
                ));
                self.copy(service, &work.updates);
            }
        }
        for (service, _) in all.iter().filter(|(_, work)| work.rebuild) {
            if (around.cancelled)() {
                return;
            }
            self.say(&format!(
                "Rebuilding service(s) [{service:?}] after changes were detected..."
            ));
            self.warn(service, self.rebuild(service, around));
        }
        // A container that was replaced has started just now.
        for (service, _) in all.iter().filter(|(_, work)| work.restart && !work.rebuild) {
            if (around.cancelled)() {
                return;
            }
            let restarted = (around.disturb)(service, &|_| self.restart(service));
            self.warn(service, restarted);
        }
        for (service, work) in &all {
            for hook in &work.hooks {
                self.warn(service, self.call(service, hook));
            }
        }
    }

    /// Goes on after an error, as the next change can be right.
    fn warn(&self, service: &str, result: Result<()>) {
        if let Err(error) = result
            && !error.is::<attached::Interrupted>()
        {
            eprintln!("{}service {service:?}: {error:#}", self.mark);
        }
    }

    /// The running containers of a service.
    fn containers(&self, service: &str) -> Result<Vec<String>> {
        let mut existing = self.loaded.service_containers(self.store)?;
        let mut names = Vec::new();
        for container in existing.remove(service).unwrap_or_default() {
            if active(self.store, &container.record)? {
                names.push(container.record.name);
            }
        }
        Ok(names)
    }

    fn copy(&self, service: &str, updates: &[files::Update]) {
        let copied = self.containers(service).map(|containers| {
            for container in containers {
                self.warn(service, files::update(self.store, &container, updates));
            }
        });
        self.warn(service, copied);
    }

    fn restart(&self, service: &str) -> Result<()> {
        for container in self.containers(service)? {
            self.store.stop_or_restart(&container, None, None, true)?;
        }
        self.say(&format!("service(s) [{service:?}] restarted"));
        Ok(())
    }

    /// Builds the image of a service, and replaces its containers.
    fn rebuild(&self, service: &str, around: &Surroundings) -> Result<()> {
        let Self { store, loaded, .. } = self;
        let image = loaded.project.services[service].image(&loaded.name, service);
        let id = || -> Result<Option<String>> {
            let index = store.index()?;
            Ok(index.lookup(&image)?.map(|found| found.image.id.clone()))
        };
        let old = id()?;
        if let Err(error) = loaded.build(store, service, &build::Options::quiet(self.quiet)) {
            self.say(&format!("Build failed. Error: {error:#}"));
            return Ok(());
        }
        self.say(&format!("service(s) [{service:?}] successfully built"));
        (around.disturb)(service, &|hooks| {
            let _lock = lock_project(store, &loaded.name)?;
            let services = [service.to_owned()];
            let plan = Plan {
                images: Images {
                    build: Some(false),
                    pull: Some(PullPolicy::Never),
                    ..Images::default()
                },
                recreate: Recreate::Always,
                ..Plan::default()
            };
            let mut start = Start::new(store, loaded, &services, &services, plan)?;
            start.prepare()?;
            start.run(hooks)
        })?;
        if self.prune
            && let Some(old) = old
            && id()?.is_some_and(|new| new != old)
            && !store.index()?.tags.values().any(|id| *id == old)
        {
            // Something else may use it, and then it stays.
            let _ = store.remove_images(&[old], &[], false)?;
        }
        Ok(())
    }

    /// Runs the command of a rule in the containers.
    fn call(&self, service: &str, hook: &Hook) -> Result<()> {
        let spec = ExecSpec {
            args: match &hook.command {
                Some(command) => command.argv()?,
                None => return Ok(()),
            },
            tty: false,
            user: super::model::scalar(&hook.user, "user")?,
            env: hook
                .environment
                .entries(&self.loaded.variables)?
                .into_iter()
                .filter_map(|(name, value)| Some(format!("{name}={}", value?)))
                .collect(),
            workdir: hook.working_dir.clone(),
            privileged: hook.privileged,
        };
        for container in self.containers(service)? {
            let (mut command, files) = self.store.exec_command(&container, &spec)?;
            let code = status_code(command.stdin(Stdio::null()).status()?);
            if let Some(failure) = files.failure(code) {
                self.warn(service, Err(failure.into()));
            } else if code != 0 {
                let program = &spec.args[0];
                self.say(&format!(
                    "{program} in container {container} exited with code {code}"
                ));
            }
        }
        Ok(())
    }
}

/// Says where a dry run ends, because nothing follows that it could show.
pub fn end_dry_run(command: &str) {
    say(format_args!(
        "end of 'compose {command}' output, interactive run is not supported in dry-run mode"
    ));
}

pub fn run(store: &Store, mut loaded: Loaded, options: &Watch) -> Result<i32> {
    let selected = selection(&mut loaded, &options.services)?;
    let mut watcher = Watcher {
        prune: options.prune,
        quiet: options.quiet,
        ..Watcher::new(store, &loaded, &selected)?
    };
    if !options.no_up {
        let _lock = lock_project(store, &loaded.name)?;
        let plan = Plan {
            images: Images {
                build: Some(true),
                quiet_build: options.quiet,
                ..Images::default()
            },
            ..Plan::default()
        };
        let mut start = Start::new(store, &loaded, &selected, &options.services, plan)?;
        start.prepare()?;
        loaded.settle_orphans(store, false, None)?;
        start.run(&Hooks {
            started: &|container, started| {
                let state = if started { "Started" } else { "Running" };
                say(format_args!("Container {container} {state}"));
            },
            ..Hooks::none()
        })?;
    }
    if dry_run() {
        end_dry_run("watch");
        return Ok(0);
    }
    attached::catch_signals()?;
    watcher.run(&Surroundings {
        cancelled: &attached::interrupted,
        disturb: &|_, work| {
            // The containers go on after the end, so none may be missing.
            work(&Hooks {
                cancelled: &attached::interrupted_again,
                started: &|container, _| say(format_args!("Container {container} Started")),
                ..Hooks::none()
            })
        },
    });
    Ok(INTERRUPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[(&str, u32, u64)]) -> Snapshot {
        names
            .iter()
            .map(|(name, mode, size)| {
                let stamp = Stamp {
                    mode: *mode,
                    size: *size,
                    modified: (1, 0),
                };
                (PathBuf::from(name), stamp)
            })
            .collect()
    }

    #[test]
    fn changes_are_what_is_new_or_different_and_the_top_of_what_is_gone() {
        let dir = libc::S_IFDIR;
        let before = files(&[
            ("", dir, 0),
            ("a", 1, 1),
            ("b", dir, 0),
            ("b/c", dir, 0),
            ("b/c/d", 1, 1),
            ("bc", 1, 1),
            ("same", 1, 1),
            ("turned", dir, 0),
            ("turned/x", 1, 1),
        ]);
        let now = files(&[
            ("", dir, 0),
            ("a", 2, 1),
            ("new", 1, 1),
            ("same", 1, 1),
            ("turned", 1, 1),
        ]);
        let found = changes(&before, &now);
        assert_eq!(found, ["a", "b", "bc", "new", "turned"].map(PathBuf::from));
        assert!(changes(&now, &now).is_empty());
        assert_eq!(changes(&now, &Snapshot::new()), [PathBuf::new()]);
    }
}

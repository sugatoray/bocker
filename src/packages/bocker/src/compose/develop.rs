//! `develop.watch`: what to do when files of a service change.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::model::{Arguments, Environment, OneOrMany};
use crate::builder::Patterns;

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Develop {
    pub watch: Vec<Rule>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
pub enum Action {
    #[serde(rename = "rebuild")]
    Rebuild,
    #[serde(rename = "sync")]
    Sync,
    #[serde(rename = "restart")]
    Restart,
    #[serde(rename = "sync+restart")]
    SyncRestart,
    #[serde(rename = "sync+exec")]
    SyncExec,
}

impl Action {
    pub fn syncs(self) -> bool {
        matches!(self, Self::Sync | Self::SyncRestart | Self::SyncExec)
    }

    pub fn restarts(self) -> bool {
        matches!(self, Self::Restart | Self::SyncRestart)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub path: String,
    pub action: Action,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub exec: Option<Hook>,
    #[serde(default)]
    include: Option<OneOrMany>,
    #[serde(default)]
    ignore: Option<OneOrMany>,
    #[serde(default)]
    pub initial_sync: bool,
}

/// A command that `sync+exec` runs in the containers.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hook {
    pub command: Option<Arguments>,
    pub user: Option<Value>,
    pub privileged: bool,
    pub working_dir: Option<String>,
    pub environment: Environment,
}

impl Develop {
    /// Checks the rules of the service `name`.
    pub fn check(&self, name: &str) -> Result<()> {
        for rule in &self.watch {
            let place = || format!("services.{name}.develop.watch");
            ensure!(
                !rule.action.syncs() || rule.target.as_ref().is_some_and(|path| !path.is_empty()),
                "{}: target is required for non-rebuild actions",
                place()
            );
            rule.patterns().with_context(place)?;
            if let Some(Arguments::String(text)) =
                rule.exec.as_ref().and_then(|hook| hook.command.as_ref())
            {
                shell_words::split(text).with_context(place)?;
            }
        }
        Ok(())
    }
}

impl Rule {
    fn patterns(&self) -> Result<[Patterns; 2]> {
        let read = |given| {
            let list = OneOrMany::values(given);
            Patterns::new(list.iter().map(String::as_str))
        };
        Ok([read(&self.include)?, read(&self.ignore)?])
    }

    /// Which files below `root` count. `context` is the folder that the
    /// service is built from, with what its build leaves out.
    pub fn filter(&self, root: &Path, context: Option<(PathBuf, Patterns)>) -> Result<Filter> {
        let [include, ignore] = self.patterns()?;
        let context = context.and_then(|(folder, patterns)| {
            let below = root.strip_prefix(&folder).ok()?.to_owned();
            Some((below, patterns))
        });
        Ok(Filter {
            include,
            ignore,
            context,
        })
    }
}

pub struct Filter {
    /// If there are any, only what they name counts.
    include: Patterns,
    ignore: Patterns,
    /// The place of the rule's path in the build context, and the patterns of
    /// `.dockerignore`.
    context: Option<(PathBuf, Patterns)>,
}

impl Filter {
    /// Whether the path, which starts from the rule's, counts.
    pub fn takes(&self, path: &Path, folder: bool) -> bool {
        let whole = path.as_os_str().is_empty();
        !self.ignores(path)
            && (folder || !temporary(path))
            && (whole || self.include.is_empty() || self.include.excludes(path))
    }

    fn ignores(&self, path: &Path) -> bool {
        path.starts_with(".git")
            || self.ignore.excludes(path)
            || self
                .context
                .as_ref()
                .is_some_and(|(below, patterns)| patterns.excludes(&below.join(path)))
    }

    /// Whether nothing below the folder counts.
    pub fn skips(&self, folder: &Path) -> bool {
        let takes_back = self.ignore.takes_back()
            || self
                .context
                .as_ref()
                .is_some_and(|(_, patterns)| patterns.takes_back());
        folder.starts_with(".git") || (!takes_back && self.ignores(folder))
    }
}

/// Whether an editor made the file only while it saves another one. The same
/// names as in Docker.
fn temporary(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
        return false;
    };
    let swap = [".swp", ".swx", ".swo", ".swn"];
    name == "4913"
        || name.ends_with('~')
        || name.ends_with("___jb_tmp___")
        || name.ends_with("___jb_old___")
        || name.starts_with(".#")
        || (name.len() > 1 && name.starts_with('#') && name.ends_with('#'))
        || (name.starts_with('.') && swap.iter().any(|end| name.ends_with(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_editors_are_temporary() {
        for name in [
            "4913",
            "a~",
            ".a.swp",
            ".#a",
            "#a#",
            "a___jb_tmp___",
            "sub/a~",
        ] {
            assert!(temporary(Path::new(name)), "{name}");
        }
        for name in ["a", "a.swp", ".gitignore", "a.tmp", "#", "49130", ""] {
            assert!(!temporary(Path::new(name)), "{name}");
        }
    }
}

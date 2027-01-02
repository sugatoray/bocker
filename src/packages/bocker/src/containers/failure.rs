//! Why a container or an `exec` could not start, with Docker's exit status.

use std::fmt;

use anyhow::Result;
use serde_json::Value;

/// The exit status of youki when it can't start a program. A program can also
/// return it, so youki's own messages decide.
pub(super) const RUNTIME_FAILED: i32 = 255;

/// An error with an exit status of its own. Only some commands return it:
/// with `bocker start`, a missing program is an error as any other.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub code: i32,
    message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

impl Failure {
    pub(crate) fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// An error in how options go together, which a client finds itself.
    pub(crate) fn usage(error: anyhow::Error) -> anyhow::Error {
        Self::new(125, format!("{error:#}")).into()
    }

    /// Whether the program is the cause, and not Bocker or the computer.
    pub(super) fn is_of_program(&self) -> bool {
        matches!(self.code, 126 | 127)
    }

    /// Adds what failed.
    pub(super) fn context(self, what: &str) -> Self {
        Self::new(self.code, format!("{what}: {}", self.message))
    }

    /// What `text`, youki's messages, say about a program that can't start.
    /// The wording is that of Docker, whose clients look for it.
    fn of_program(text: &str, program: &str) -> Option<Self> {
        if text.contains("not found in $PATH") || text.contains("not found in PATH") {
            let message = format!("exec: {program:?}: executable file not found in $PATH");
            return Some(Self::new(127, message));
        }
        // A setting of `--sysctl`.
        if let Some((_, rest)) = text.split_once("open subpath in procfs failed")
            && let Some(key) = rest
                .split("\"sys/")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
        {
            let key = key.replace('/', ".");
            return Some(if rest.contains("No such file") {
                Self::new(127, format!("sysctl {key}: there is no such setting"))
            } else {
                Self::new(
                    126,
                    format!("sysctl {key}: permission denied, only root can change it"),
                )
            });
        }
        // A file without the permission, or a folder.
        [
            "not have correct permissions",
            "not have the correct permission",
        ]
        .iter()
        .any(|part| text.contains(part))
        .then(|| Self::new(126, format!("exec: {program:?}: permission denied")))
    }

    /// Why a container did not start, from what youki wrote to its standard
    /// error. None if youki did start it.
    pub(super) fn of_run(errors: &str, program: &str) -> Option<Self> {
        let (_, reason) = errors.rsplit_once("youki: error in executing command: ")?;
        Self::of_program(errors, program).or_else(|| {
            let reason = reason.lines().next().unwrap_or_default();
            Some(Self::new(125, reason))
        })
    }

    /// Why an `exec` did not start, from youki's log in JSON. None if the log
    /// is empty, which means that the command started.
    pub(super) fn of_exec(log: &str, program: &str, folder: &str) -> Option<Self> {
        let messages: Vec<String> = log
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|entry| entry["level"] == "error")
            .filter_map(|entry| entry["msg"].as_str().map(str::to_owned))
            .collect();
        let last = messages.last()?;
        let text = messages.join("\n");
        Self::of_program(&text, program).or_else(|| {
            if text.contains("failed to chdir") {
                let message =
                    format!("can't use the working directory {folder:?} of the container");
                return Some(Self::new(127, message));
            }
            let reason = last.trim_start_matches("error in executing command: ");
            Some(Self::new(128, reason))
        })
    }
}

/// For the commands that return the status of a [`Failure`]: shows it and
/// returns the status. Other errors stay as they are.
pub(crate) fn exit_status(result: Result<i32>) -> Result<i32> {
    match result {
        Err(error) => match error.downcast_ref::<Failure>() {
            Some(failure) => {
                eprintln!("bocker: {error:#}");
                Ok(failure.code)
            }
            None => Err(error),
        },
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::Failure;

    const MISSING: &str = "ERROR libcontainer::workload::default: executable for container process not found in PATH executable=\"nosuch\"
ERROR youki: error in executing command: failed to create container: exec process failed with error executable 'nosuch' not found in $PATH\n";

    fn status(failure: Option<Failure>) -> (i32, String) {
        let failure = failure.expect("a failure");
        (failure.code, failure.to_string())
    }

    #[test]
    fn a_run_has_the_status_of_docker() {
        assert_eq!(
            status(Failure::of_run(MISSING, "nosuch")),
            (
                127,
                "exec: \"nosuch\": executable file not found in $PATH".into()
            )
        );
        let denied = "ERROR youki: error in executing command: failed to create container: exec process failed with error executable '/etc' at path '\"/etc\"' does not have correct permissions";
        assert_eq!(
            status(Failure::of_run(denied, "/etc")),
            (126, "exec: \"/etc\": permission denied".into())
        );
        let other =
            "ERROR youki: error in executing command: failed to create container: no cgroup\nmore";
        assert_eq!(
            status(Failure::of_run(other, "sh")),
            (125, "failed to create container: no cgroup".into())
        );
        // The words of a workload are not those of youki.
        for own in ["", "sh: nosuch: not found in $PATH\n"] {
            assert!(Failure::of_run(own, "sh").is_none(), "{own}");
        }
    }

    #[test]
    fn an_exec_has_the_status_of_docker() {
        let log = |messages: &[&str]| {
            messages
                .iter()
                .map(|msg| serde_json::json!({"level": "error", "msg": msg}).to_string() + "\n")
                .collect::<String>()
        };
        let of = |messages: &[&str]| status(Failure::of_exec(&log(messages), "nosuch", "/gone"));
        // With a terminal, only the first message names the reason.
        let terminal = [
            "executable for container process not found in PATH, executable=\"nosuch\"",
            "error in executing command: failed to create container: failed to receive",
        ];
        assert_eq!(of(&terminal).0, 127);
        let denied = ["executable does not have the correct permission set, executable=\"/etc\""];
        assert_eq!(of(&denied).0, 126);
        let folder = [
            "failed to chdir, e=ENOENT",
            "error in executing command: failed",
        ];
        assert_eq!(
            of(&folder),
            (
                127,
                "can't use the working directory \"/gone\" of the container".into()
            )
        );
        assert_eq!(
            of(&["error in executing command: no such process"]),
            (128, "no such process".into())
        );
        assert!(Failure::of_exec("", "sh", "/").is_none());
    }
}

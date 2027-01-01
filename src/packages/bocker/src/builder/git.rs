//! `ADD` of a Git repository. The `git` program fetches one commit, without
//! the user's configuration, as in Docker.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::patterns::clean;
use crate::image::layers;

/// What a source such as `https://host/app.git#REF:FOLDER` names.
#[derive(Debug, Default, PartialEq)]
pub struct Source {
    remote: String,
    /// A branch, a tag, a name that starts with `refs/` or a whole commit ID.
    reference: Option<String>,
    subdir: Option<String>,
    /// The start of a commit ID.
    checksum: Option<String>,
    keep_git_dir: bool,
    no_submodules: bool,
}

/// The files of a repository.
pub struct Checkout {
    pub path: PathBuf,
    /// What the files depend on, for the layer cache.
    pub key: Value,
    _directory: layers::Staging,
}

/// `user@host:path`
fn is_scp(source: &str) -> bool {
    let word = |text: &str| {
        !text.is_empty()
            && !text.starts_with('-')
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    source
        .split_once(':')
        .and_then(|(host, _)| host.split_once('@'))
        .is_some_and(|(user, host)| word(user) && word(host))
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Source {
    /// Reads a source of `ADD`, or `None` if it isn't a repository.
    pub fn parse(source: &str) -> Result<Option<Self>> {
        let (address, fragment) = source.split_once('#').unwrap_or((source, ""));
        let scp = !source.contains("://") && is_scp(address);
        let (remote, query) = match address.split_once('?') {
            Some(parts) if !scp => parts,
            _ => (address, ""),
        };
        let web = ["http://", "https://"]
            .iter()
            .any(|s| remote.starts_with(s));
        let git = ["git://", "ssh://"].iter().any(|s| remote.starts_with(s));
        if !(scp || git || web && remote.ends_with(".git")) {
            return Ok(None);
        }
        let mut found = Self {
            remote: remote.to_owned(),
            ..Self::default()
        };
        fn set(field: &mut Option<String>, name: &str, value: &str) -> Result<()> {
            if let Some(old) = field.as_deref().filter(|old| *old != value) {
                bail!("{name} conflicts: {value:?} vs {old:?}");
            }
            *field = Some(value.to_owned()).filter(|value| !value.is_empty());
            Ok(())
        }
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let switch = || match &*value {
                "" | "1" | "true" => Ok(true),
                "0" | "false" => Ok(false),
                _ => bail!("invalid value {value:?} for {key}"),
            };
            match &*key {
                "ref" => set(&mut found.reference, "ref", &value)?,
                "branch" => set(&mut found.reference, "ref", &format!("refs/heads/{value}"))?,
                "tag" => set(&mut found.reference, "ref", &format!("refs/tags/{value}"))?,
                "subdir" => set(&mut found.subdir, "subdir", &value)?,
                "checksum" | "commit" => set(&mut found.checksum, "checksum", &value)?,
                "keep-git-dir" => found.keep_git_dir = switch()?,
                "submodules" => found.no_submodules = !switch()?,
                _ => bail!("unexpected query {key:?}"),
            }
        }
        let (reference, subdir) = fragment.split_once(':').unwrap_or((fragment, ""));
        if !reference.is_empty() {
            set(&mut found.reference, "ref", reference)?;
        }
        if !subdir.is_empty() {
            set(&mut found.subdir, "subdir", subdir)?;
        }
        Ok(Some(found))
    }

    /// Adds what the options of `ADD` say.
    pub fn with_options(mut self, checksum: Option<&str>, keep_git_dir: bool) -> Result<Self> {
        if let Some(sum) = checksum {
            if let Some(old) = self.checksum.as_deref().filter(|old| *old != sum) {
                bail!("checksum conflicts: {sum:?} vs {old:?}");
            }
            self.checksum = Some(sum.to_owned());
        }
        if let Some(sum) = &self.checksum {
            ensure!(
                is_hex(sum) && (7..=64).contains(&sum.len()),
                "invalid checksum {sum} for Git URL, expected hex commit hash"
            );
        }
        self.keep_git_dir |= keep_git_dir;
        Ok(self)
    }

    fn uses_ssh(&self) -> bool {
        self.remote.starts_with("ssh://") || !self.remote.contains("://")
    }

    /// Runs `git` in `folder`, and returns what it prints.
    fn git(&self, folder: &Path, agent: Option<&Path>, args: &[&str]) -> Result<String> {
        let mut command = Command::new("git");
        for (name, _) in std::env::vars_os() {
            // Such as GIT_DIR in a hook that runs the build. The certificates
            // and the proxy of the user still count.
            let text = name.to_string_lossy();
            if text.starts_with("GIT_") && !text.starts_with("GIT_SSL_") {
                command.env_remove(&name);
            }
        }
        command
            .current_dir(folder)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            // A repository can't name a local path or a program as a submodule.
            .env("GIT_ALLOW_PROTOCOL", "git:http:https:ssh")
            .env("GIT_SSH_COMMAND", "ssh -F /dev/null -o BatchMode=yes")
            .env("LC_ALL", "C")
            .args(args);
        match agent {
            Some(agent) => command.env("SSH_AUTH_SOCK", agent),
            None => command.env_remove("SSH_AUTH_SOCK"),
        };
        let output = command.output().map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => {
                anyhow::anyhow!("ADD of a Git repository needs the git program: install git")
            }
            _ => error.into(),
        })?;
        ensure!(
            output.status.success(),
            "git {} {}: {}",
            args[0],
            without_password(&self.remote),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The commit to fetch, by its name on the remote or its ID, and the ID of
    /// an annotated tag. A branch wins over a tag.
    fn find(&self, folder: &Path, agent: Option<&Path>) -> Result<String> {
        let Some(reference) = &self.reference else {
            return Ok("HEAD".into());
        };
        if is_hex(reference) && matches!(reference.len(), 40 | 64) {
            return Ok(reference.clone());
        }
        let names = match reference.starts_with("refs/") {
            true => vec![reference.clone()],
            false => vec![
                format!("refs/heads/{reference}"),
                format!("refs/tags/{reference}"),
            ],
        };
        let mut args = vec!["ls-remote", "--", &self.remote];
        args.extend(names.iter().map(String::as_str));
        let listed = self.git(folder, agent, &args)?;
        names
            .iter()
            .find(|name| {
                listed
                    .lines()
                    .filter_map(|line| line.split_once('\t'))
                    .any(|(_, listed)| listed == *name)
            })
            .cloned()
            .with_context(|| format!("repository does not contain ref {reference}"))
    }

    /// Fetches the files to a folder in `temp`. `agent` is the socket of
    /// `--ssh default`.
    pub fn fetch(&self, temp: &Path, agent: Option<&Path>) -> Result<Checkout> {
        ensure!(
            !self.uses_ssh() || agent.is_some(),
            "ADD from a Git repository over SSH needs bocker build --ssh default"
        );
        let directory: layers::Staging = tempfile::Builder::new()
            .prefix("git-")
            .tempdir_in(temp)?
            .into();
        let work = directory.path().join("files");
        fs::create_dir(&work)?;
        let git = |args: &[&str]| self.git(&work, agent, args);
        git(&["init", "-q"])?;
        // Submodules can have an address relative to this one.
        let shown = without_password(&self.remote);
        git(&["remote", "add", "origin", &shown])?;
        let name = self.find(&work, agent)?;
        let remote = &self.remote;
        git(&["fetch", "-q", "--depth=1", "--no-tags", "--", remote, &name])?;
        // That of the tag, if it is an annotated one.
        let object = git(&["rev-parse", "FETCH_HEAD"])?;
        let commit = git(&["rev-parse", "FETCH_HEAD^{commit}"])?;
        let (object, commit) = (object.trim(), commit.trim());
        if let Some(sum) = &self.checksum {
            ensure!(
                commit.starts_with(sum) || object.starts_with(sum),
                "expected checksum to match {sum}, got {commit}"
            );
        }
        git(&["checkout", "-q", "--detach", commit])?;
        if !self.no_submodules {
            git(&[
                "submodule",
                "--quiet",
                "update",
                "--init",
                "--recursive",
                "--depth=1",
            ])?;
        }
        let _ = fs::remove_file(work.join(".git/FETCH_HEAD"));
        usual_modes(&work)?;
        let path = match &self.subdir {
            Some(subdir) => {
                let relative = clean(Path::new(subdir));
                let mut path = work.clone();
                for part in &relative {
                    path.push(part);
                    // A link could lead out of the repository.
                    ensure!(
                        fs::symlink_metadata(&path).is_ok_and(|found| found.is_dir()),
                        "invalid subdir {subdir}: it is not a folder of the repository"
                    );
                }
                path
            }
            None => work.clone(),
        };
        let keep = self.keep_git_dir && path == work;
        if !keep {
            layers::remove_tree(&work.join(".git"))?;
        }
        Ok(Checkout {
            key: json!([commit, self.subdir, keep, self.no_submodules]),
            path,
            _directory: directory,
        })
    }
}

/// Gives files the modes that Git knows, whatever the umask of the user.
fn usual_modes(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_symlink() {
        return Ok(());
    }
    let mode = match metadata.is_dir() || metadata.permissions().mode() & 0o100 != 0 {
        true => 0o755,
        false => 0o644,
    };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    if metadata.is_dir() {
        for entry in path.read_dir()? {
            usual_modes(&entry?.path())?;
        }
    }
    Ok(())
}

/// A URL without the password or token that it may have.
fn without_password(remote: &str) -> String {
    match url::Url::parse(remote) {
        Ok(mut url) if url.password().is_some() || url.scheme().starts_with("http") => {
            let _ = url.set_password(None);
            if url.scheme().starts_with("http") {
                let _ = url.set_username("");
            }
            url.to_string()
        }
        _ => remote.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_repositories_from_other_sources() {
        for source in [
            "a.git",
            "./a.git",
            "github.com/a/b.git",
            "https://host/file",
            "https://host/a.git/",
            "https://host/a#b.git",
            "a:b",
            "-o@host:b",
            "dir/a@b:c",
        ] {
            assert_eq!(Source::parse(source).unwrap(), None, "{source}");
        }
        for source in ["git@host.org:a/b.git", "git@host:b", "ssh://git@host/b"] {
            assert!(Source::parse(source).unwrap().unwrap().uses_ssh());
        }
        let source = "https://h/a.git?branch=x&subdir=d&commit=abcdef0&submodules=0";
        assert_eq!(
            Source::parse(source).unwrap().unwrap(),
            Source {
                remote: "https://h/a.git".into(),
                reference: Some("refs/heads/x".into()),
                subdir: Some("d".into()),
                checksum: Some("abcdef0".into()),
                keep_git_dir: false,
                no_submodules: true,
            }
        );
        assert!(Source::parse("https://h/a.git?ref=a&subdir=b#a:c").is_err());
    }

    #[test]
    fn passwords_stay_out_of_messages_and_images() {
        for (remote, shown) in [
            ("https://me:secret@h/a.git", "https://h/a.git"),
            ("https://token@h/a.git", "https://h/a.git"),
            ("ssh://git@h/a.git", "ssh://git@h/a.git"),
            ("git@h:a.git", "git@h:a.git"),
        ] {
            assert_eq!(without_password(remote), shown);
        }
    }
}

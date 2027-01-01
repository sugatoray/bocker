//! The build context: what `.dockerignore` hides from the build, and a
//! Dockerfile or an archive from stdin.
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

use super::{
    Build,
    copy::{Entry, Filter, is_dir, names, resolve},
    patterns::Patterns,
};
use crate::{image::layers, store::Store};

/// Replaces a `-` in `options` by what stdin has: a Dockerfile, or a tar
/// archive of the context. What it returns holds the files for the build.
pub fn read_stdin(
    store: &Store,
    options: &mut Build,
    mut stdin: impl Read,
) -> Result<Option<layers::Staging>> {
    let given = options.file.as_deref() == Some(Path::new("-"));
    if options.context != Path::new("-") {
        if given {
            options.dockerfile = Some(text(stdin)?);
            options.file = None;
        }
        return Ok(None);
    }
    ensure!(
        !given,
        "can't use stdin for both build context and dockerfile"
    );
    let directory: layers::Staging = tempfile::Builder::new()
        .prefix("build-context-")
        .tempdir_in(&store.root)?
        .into();
    options.context = directory.path().join("context");
    fs::create_dir(&options.context)?;
    let mut start = Vec::new();
    stdin.by_ref().take(512).read_to_end(&mut start)?;
    let archive = is_archive(&start)?;
    let stdin = Cursor::new(start).chain(stdin);
    if archive {
        let input = layers::decoded(stdin)?;
        tar::Archive::new(input)
            .unpack(&options.context)
            .context("read the build context from stdin")?;
        if let Some(file) = &options.file {
            // It names a file of the archive, and no link leads out of that.
            let found = options.context.join(resolve(&options.context, file, true)?);
            ensure!(
                found.is_file(),
                "read {}: no such file in the archive",
                file.display()
            );
            options.file = Some(found);
        }
    } else {
        ensure!(
            options.file.is_none(),
            "ambiguous Dockerfile source: both stdin and flag correspond to Dockerfiles"
        );
        options.dockerfile = Some(text(stdin)?);
    }
    Ok(Some(directory))
}

fn text(mut input: impl Read) -> Result<String> {
    let mut text = String::new();
    input
        .read_to_string(&mut text)
        .context("read the Dockerfile from stdin")?;
    Ok(text)
}

/// Whether what starts with `start` is a tar archive, compressed or not.
fn is_archive(start: &[u8]) -> Result<bool> {
    for (magic, name) in [(&b"\xfd7zXZ\0"[..], "xz"), (b"BZh", "bzip2")] {
        if start.starts_with(magic) {
            bail!("the build context is compressed with {name}: use gzip or zstd");
        }
    }
    let compressed = [&b"\x1f\x8b"[..], b"\x28\xb5\x2f\xfd"];
    Ok(compressed.iter().any(|magic| start.starts_with(magic))
        || matches!(tar::Archive::new(start).entries()?.next(), Some(Ok(_))))
}

/// The files of the build context that the build can't see: those in
/// `NAME.dockerignore` beside the Dockerfile `NAME`, or else in
/// `.dockerignore`.
pub(super) fn filter(context: &Path, dockerfile: Option<&Path>) -> Result<Patterns> {
    let beside = dockerfile.map(|file| {
        let mut name = file.as_os_str().to_owned();
        name.push(".dockerignore");
        PathBuf::from(name)
    });
    for file in beside.into_iter().chain([context.join(".dockerignore")]) {
        if file.is_file() {
            return fs::read(&file)
                .map_err(Into::into)
                .and_then(|content| Patterns::read(&content))
                .with_context(|| format!("read {}", file.display()));
        }
    }
    Ok(Patterns::default())
}

/// Copies what the build can see of `source`, which is `relative` to the
/// context, to `target`. `None` if that is all of it, so that no copy is
/// needed. The files are links where possible, so nothing may write to them.
pub(super) fn visible(
    source: &Path,
    relative: &Path,
    ignore: &Patterns,
    target: &Path,
) -> Result<Option<()>> {
    fn hides(path: &Path, relative: &Path, ignore: &Patterns) -> Result<bool> {
        Ok(ignore.excludes(relative)
            || is_dir(path)
                && names(path)?.iter().try_fold(false, |found, name| {
                    Ok::<_, anyhow::Error>(
                        found || hides(&path.join(name), &relative.join(name), ignore)?,
                    )
                })?)
    }
    if ignore.is_empty() || !hides(source, relative, ignore)? {
        return Ok(None);
    }
    let mut entries = Vec::new();
    let filter = Filter {
        ignore: Some(ignore),
        exclude: &Patterns::default(),
    };
    let entry = Entry {
        path: source.to_owned(),
        to: PathBuf::new(),
        relative: relative.to_owned(),
        metadata: fs::symlink_metadata(source)?,
    };
    filter.walk(entry, &mut entries)?;
    ensure!(!entries.is_empty(), "it is excluded by .dockerignore");
    let mut folders = Vec::new();
    for entry in entries {
        let to = match entry.to.as_os_str().is_empty() {
            true => target.to_owned(),
            false => target.join(&entry.to),
        };
        if entry.metadata.is_dir() {
            fs::create_dir(&to)?;
            folders.push((to, entry.metadata.permissions()));
        } else if entry.metadata.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&entry.path)?, &to)?;
        } else if fs::hard_link(&entry.path, &to).is_err() {
            fs::copy(&entry.path, &to)?;
        }
    }
    for (folder, permissions) in folders.into_iter().rev() {
        fs::set_permissions(folder, permissions)?;
    }
    Ok(Some(()))
}

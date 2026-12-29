//! Deletes files that belong to other container users. The invoking user
//! can't, but root of a user namespace that maps those users can.

use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};

use crate::networks::holder::map_user;

/// Like `fs::remove_dir_all`, also for closed folders and for files of other
/// container users.
pub(crate) fn remove_tree(path: &Path) -> Result<()> {
    match crate::image::layers::remove_tree(path) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            remove_as_container_root(path).with_context(|| error.to_string())
        }
        result => Ok(result?),
    }
}

/// A helper process does the work, because only a process with a single
/// thread can enter a user namespace.
fn remove_as_container_root(path: &Path) -> Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("internal-remove-tree")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mapped = (|| {
        let mut line = String::new();
        BufReader::new(child.stdout.take().context("missing stdout pipe")?).read_line(&mut line)?;
        ensure!(
            line.trim() == "unshared",
            "could not create a user namespace"
        );
        map_user(child.id())?;
        let mut input = child.stdin.take().context("missing stdin pipe")?;
        Ok(writeln!(input, "mapped")?)
    })();
    // Without the reply, the helper reads the end of its input and stops.
    drop(child.stdin.take());
    let status = child.wait()?;
    mapped?;
    ensure!(status.success(), "could not delete {}", path.display());
    Ok(())
}

/// The helper process (`bocker internal-remove-tree`).
pub fn serve(path: &Path) -> Result<()> {
    // SAFETY: unshare takes no pointers and changes only this process.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return Err(std::io::Error::last_os_error()).context("create a user namespace");
    }
    println!("unshared");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    ensure!(line.trim() == "mapped", "the user namespace was not mapped");
    fs::remove_dir_all(path).with_context(|| format!("delete {}", path.display()))
}

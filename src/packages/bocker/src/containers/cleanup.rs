//! Deletes files that belong to other container users. The invoking user
//! can't, but root of a user namespace that maps those users can.

use std::{io::ErrorKind, path::Path};

use anyhow::{Context, Result, ensure};

use super::user_namespace::Task;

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

fn remove_as_container_root(path: &Path) -> Result<()> {
    ensure!(
        Task::Remove(path.into()).run_as_container_root()?,
        "could not create a user namespace"
    );
    Ok(())
}

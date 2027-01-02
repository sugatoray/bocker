//! Removing images and tags, for `bocker rmi` and the Engine API's
//! `DELETE /images/{name}`, with Docker's checks for images in use.

use std::{collections::BTreeSet, fmt};

use anyhow::{Result, bail};

use crate::{
    image::reference::{normalized_name, repository_name},
    store::{Index, Store},
};

/// Why an image was left alone.
#[derive(Debug)]
pub enum Refusal {
    NotLoaded(String),
    Conflict(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLoaded(name) => write!(f, "image {name} is not loaded"),
            Self::Conflict(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Refusal {}

fn conflict(message: String) -> anyhow::Error {
    Refusal::Conflict(message).into()
}

/// What removing one reference takes away.
pub struct Removal {
    /// The image the reference names.
    id: String,
    /// Tags, then `repository@digest` names.
    pub untagged: Vec<String>,
    /// The image's ID, when no tag keeps it, and those of its other platforms.
    pub deleted: Vec<String>,
}

pub fn short(id: &str) -> &str {
    let hex = id.strip_prefix("sha256:").unwrap_or(id);
    &hex[..hex.len().min(12)]
}

/// Whether an image's references are at most one tag, all in one repository.
/// An ID alone removes only such an image, unless forced.
fn single_reference(index: &Index, id: &str) -> bool {
    let names: Vec<_> = index
        .tags
        .iter()
        .filter(|(_, value)| *value == id)
        .map(|(name, _)| name)
        .collect();
    let repositories: BTreeSet<_> = names.iter().map(|name| repository_name(name)).collect();
    repositories.len() <= 1 && names.iter().filter(|name| !name.contains('@')).count() <= 1
}

/// The images that no name keeps after `tags` of the image `id` are gone: this
/// image, and the other platforms that the tags name.
fn unreferenced(index: &Index, id: &str, tags: &[String]) -> Vec<String> {
    let (mut kept, mut candidates) = (BTreeSet::new(), vec![id]);
    for (tag, value) in &index.tags {
        let whole = index.tagged(tag).map(|(_, whole)| index.images_of(whole));
        let platforms = whole.into_iter().flatten().map(|image| image.id.as_str());
        if value == id && tags.contains(tag) {
            candidates.extend(platforms);
        } else {
            kept.insert(value.as_str());
            kept.extend(platforms);
        }
    }
    // An index can have an image twice.
    let mut seen = BTreeSet::new();
    candidates.retain(|id| !kept.contains(id) && seen.insert(*id));
    candidates.into_iter().map(str::to_owned).collect()
}

impl Store {
    /// Removes tags, or images with their last tag, as Docker does: an image
    /// that a stopped container uses goes only with `force`, and one that a
    /// running container uses never. Each name has its own result, and a
    /// refused one changes nothing. Takes the store lock.
    pub fn remove_images(&self, names: &[String], force: bool) -> Result<Vec<Result<Removal>>> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let results: Vec<_> = names
            .iter()
            .map(|name| {
                let removal = self.plan_removal(&index, name, force)?;
                index
                    .tags
                    .retain(|tag, id| *id != removal.id || !removal.untagged.contains(tag));
                for id in &removal.deleted {
                    index.images.remove(id);
                }
                if let Some(digests) = index.digests.get_mut(&removal.id) {
                    digests.retain(|name| !removal.untagged.contains(name));
                }
                Ok(removal)
            })
            .collect();
        if results
            .iter()
            .flatten()
            .any(|removal: &Removal| !removal.deleted.is_empty())
        {
            self.save_after_image_removal(&index)?;
        } else if results.iter().any(Result::is_ok) {
            self.save_index(&index)?;
        }
        Ok(results)
    }

    /// Finds what removing `name` takes away, or refuses.
    fn plan_removal(&self, index: &Index, name: &str, force: bool) -> Result<Removal> {
        let resolved = match index.lookup(name) {
            Ok(Some(resolved)) => resolved,
            Ok(None) => bail!(Refusal::NotLoaded(name.to_owned())),
            Err(error) => return Err(conflict(format!("{error:#}"))),
        };
        let id = resolved.image.id.clone();
        let reference = resolved.reference.map(normalized_name);
        let is_platform =
            !index.tags.values().any(|value| *value == id) && index.members().contains(id.as_str());
        if is_platform && !force {
            return Err(conflict(format!(
                "conflict: unable to delete {} (must be forced) - it is one platform of an image that has a name",
                short(&id)
            )));
        }
        if reference.is_none() && !force && !single_reference(index, &id) {
            return Err(conflict(format!(
                "conflict: unable to delete {} (must be forced) - image is referenced in multiple repositories",
                short(&id)
            )));
        }
        let (mut untagged, kept): (Vec<_>, Vec<_>) = index
            .tags
            .iter()
            .filter(|(_, value)| **value == id)
            .map(|(tag, _)| tag.clone())
            .partition(|tag| {
                reference
                    .as_ref()
                    .is_none_or(|reference| normalized_name(tag) == *reference)
            });
        // A repository's digests go with the image's last reference there.
        let digests: Vec<_> = index
            .repo_digests(&id)
            .into_iter()
            .filter(|digest| {
                let repository = repository_name(digest);
                reference
                    .as_ref()
                    .is_none_or(|reference| repository_name(reference) == repository)
                    && !kept.iter().any(|tag| repository_name(tag) == repository)
                    && !untagged.iter().any(|tag| tag == digest)
            })
            .map(str::to_owned)
            .collect();
        let mut deleted = unreferenced(index, &id, &untagged);
        if is_platform {
            deleted.push(id.clone());
        }
        untagged.extend(digests);
        for container in self.container_records()? {
            if !deleted.contains(&container.image_id) {
                continue;
            }
            let state = self.state(&container.key)?;
            if matches!(state["status"].as_str(), Some("running" | "paused")) {
                return Err(conflict(format!(
                    "conflict: unable to delete {} (cannot be forced) - image is being used by running container {}",
                    short(&id),
                    short(&container.id)
                )));
            }
            if !force {
                return Err(conflict(
                    match untagged.first().filter(|_| reference.is_some()) {
                        Some(tag) => format!(
                            "conflict: unable to remove repository reference \"{tag}\" (must force) - container {} is using its referenced image {}",
                            short(&container.id),
                            short(&id)
                        ),
                        None => format!(
                            "conflict: unable to delete {} (must be forced) - image is being used by stopped container {}",
                            short(&id),
                            short(&container.id)
                        ),
                    },
                ));
            }
        }
        Ok(Removal {
            id,
            untagged,
            deleted,
        })
    }
}

#[derive(clap::Args)]
pub struct Options {
    /// Remove an image that has several tags or that stopped containers use
    #[arg(short, long)]
    force: bool,
    #[arg(required = true, value_name = "IMAGE")]
    images: Vec<String>,
}

/// `bocker rmi`: the exit status is 1 when any image stays. Like Docker,
/// `--force` reports missing images without failing.
pub fn remove(store: &Store, options: &Options) -> Result<i32> {
    let mut status = 0;
    for result in store.remove_images(&options.images, options.force)? {
        let Err(error) = result else { continue };
        eprintln!("bocker: {error:#}");
        let missing = matches!(error.downcast_ref(), Some(Refusal::NotLoaded(_)));
        if !(options.force && missing) {
            status = 1;
        }
    }
    Ok(status)
}

//! Removing images and tags, for `bocker rmi` and the Engine API's
//! `DELETE /images/{name}`, with Docker's checks for images in use.

use std::{collections::BTreeSet, fmt};

use anyhow::{Result, bail};

use crate::{
    image::index::is_for,
    image::platform::ImagePlatform,
    image::reference::{normalized_name, repository_name},
    store::{Index, Store},
};

/// Why an image was left alone.
#[derive(Debug)]
pub enum Refusal {
    NotLoaded(String),
    Conflict(String),
    /// The image doesn't have the platform that was to go.
    NoPlatform(String),
    /// One platform goes from all names of the image, which needs force.
    EveryName,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLoaded(name) => write!(f, "image {name} is not loaded"),
            Self::Conflict(message) | Self::NoPlatform(message) => f.write_str(message),
            Self::EveryName => f.write_str(
                "Content will be removed from all images referencing this variant. Use --force to force delete.",
            ),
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
    /// For a single platform, the digest of its manifest.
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
    /// refused one changes nothing. With `platforms`, only these go, each with
    /// its own result. Takes the store lock.
    pub fn remove_images(
        &self,
        names: &[String],
        platforms: &[ImagePlatform<'_>],
        force: bool,
    ) -> Result<Vec<Result<Removal>>> {
        let _lock = self.lock()?;
        let mut index = self.index()?;
        let mut results = Vec::new();
        if !platforms.is_empty() {
            for name in names {
                match platform_images(&index, name, platforms, force) {
                    Ok(found) => {
                        for target in found {
                            let result = self.remove_platform(&mut index, target);
                            let stop = result.is_err();
                            results.push(result);
                            if stop {
                                break;
                            }
                        }
                    }
                    Err(error) => results.push(Err(error)),
                }
            }
        } else {
            results.extend(names.iter().map(|name| {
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
            }));
        }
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

    /// Takes one platform from every name of its image, unless a running
    /// container uses it.
    fn remove_platform(&self, index: &mut Index, target: Result<Target>) -> Result<Removal> {
        let Target { id, digest } = target?;
        self.check_containers(std::slice::from_ref(&id), &id, None, true)?;
        Ok(Removal {
            untagged: index.remove_image(&id),
            deleted: vec![digest],
            id,
        })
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
        let name = untagged.first().filter(|_| reference.is_some());
        self.check_containers(&deleted, &id, name, force)?;
        Ok(Removal {
            id,
            untagged,
            deleted,
        })
    }

    /// Refuses to remove the images in `deleted` if containers use them.
    /// `id` and `name` are what the message calls the image.
    fn check_containers(
        &self,
        deleted: &[String],
        id: &str,
        name: Option<&String>,
        force: bool,
    ) -> Result<()> {
        for container in self.container_records()? {
            if !deleted.contains(&container.image_id) {
                continue;
            }
            let state = self.state(&container.key)?;
            if matches!(state["status"].as_str(), Some("running" | "paused")) {
                return Err(conflict(format!(
                    "conflict: unable to delete {} (cannot be forced) - image is being used by running container {}",
                    short(id),
                    short(&container.id)
                )));
            }
            if !force {
                return Err(conflict(match name {
                    Some(tag) => format!(
                        "conflict: unable to remove repository reference \"{tag}\" (must force) - container {} is using its referenced image {}",
                        short(&container.id),
                        short(id)
                    ),
                    None => format!(
                        "conflict: unable to delete {} (must be forced) - image is being used by stopped container {}",
                        short(id),
                        short(&container.id)
                    ),
                }));
            }
        }
        Ok(())
    }
}

/// One platform to remove: its image, and the digest that `images --tree`
/// shows.
struct Target {
    id: String,
    digest: String,
}

/// Finds the image of each platform under `name`.
fn platform_images(
    index: &Index,
    name: &str,
    platforms: &[ImagePlatform<'_>],
    force: bool,
) -> Result<Vec<Result<Target>>> {
    let found = match index.lookup(name) {
        Ok(Some(found)) => found,
        Ok(None) => bail!(Refusal::NotLoaded(name.to_owned())),
        Err(error) => return Err(conflict(format!("{error:#}"))),
    };
    if !force {
        bail!(Refusal::EveryName);
    }
    let whole = index.whole(&found).map(|(_, whole)| whole);
    let images = index.platforms(&found);
    let mut targets: Vec<Result<Target>> = platforms
        .iter()
        .map(|platform| {
            let Some(image) = images.iter().find(|image| is_for(image, platform)) else {
                let message = ImagePlatform::missing(name, [platform]).to_string();
                bail!(Refusal::NoPlatform(message));
            };
            let part = whole.and_then(|whole| whole.parts.iter().find(|part| part.is(&image.id)));
            Ok(Target {
                id: image.id.clone(),
                digest: part
                    .map_or(image.id.as_str(), |part| part.digest())
                    .to_owned(),
            })
        })
        .collect();
    // `linux/arm64,linux/arm64/v8` is one platform.
    let mut seen = BTreeSet::new();
    targets.retain(|target| {
        let target = target.as_ref();
        target.map_or(true, |target| seen.insert(target.id.clone()))
    });
    Ok(targets)
}

#[derive(clap::Args)]
pub struct Options {
    /// Remove an image that has several tags or that stopped containers use
    #[arg(short, long)]
    force: bool,
    /// Remove only these platforms of the image (OS/ARCH[/VARIANT], separated
    /// by commas)
    #[arg(long, value_delimiter = ',')]
    platform: Vec<String>,
    #[arg(required = true, value_name = "IMAGE")]
    images: Vec<String>,
}

/// `bocker rmi`: the exit status is 1 when any image stays. Like Docker,
/// `--force` reports missing images without failing.
pub fn remove(store: &Store, options: &Options) -> Result<i32> {
    // An empty one is an error here, and not the whole image.
    let platforms = options
        .platform
        .iter()
        .map(|name| ImagePlatform::parse(name))
        .collect::<Result<Vec<_>>>()?;
    let mut status = 0;
    for result in store.remove_images(&options.images, &platforms, options.force)? {
        let Err(error) = result else { continue };
        eprintln!("bocker: {error:#}");
        let missing = matches!(
            error.downcast_ref(),
            Some(Refusal::NotLoaded(_) | Refusal::NoPlatform(_))
        );
        if !(options.force && missing) {
            status = 1;
        }
    }
    Ok(status)
}

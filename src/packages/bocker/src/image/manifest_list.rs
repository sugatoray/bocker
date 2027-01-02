//! Local manifest lists for `bocker manifest`: assembled from manifests
//! already in a registry, annotated locally, then published as one image
//! index or Docker manifest list.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    image::load::{DOCKER_INDEX, DOCKER_MANIFEST, INDEX},
    image::platform::ImagePlatform,
    image::reference::Reference,
    registry::{self, RemoteManifest, index_entries},
    store::Store,
};

#[derive(Subcommand)]
pub enum ManifestAction {
    /// Create a local manifest list from manifests in a registry
    Create {
        /// Add to or replace entries of an existing local list
        #[arg(short, long)]
        amend: bool,
        /// Allow plain HTTP for a loopback registry
        #[arg(long)]
        insecure: bool,
        list: String,
        #[arg(required = true)]
        manifests: Vec<String>,
    },
    /// Show a local manifest list, one of its entries, or a registry manifest
    Inspect {
        /// Allow plain HTTP for a loopback registry
        #[arg(long)]
        insecure: bool,
        /// Also show the platform, the layers and the original bytes
        #[arg(short, long)]
        verbose: bool,
        #[arg(value_name = "[MANIFEST_LIST] MANIFEST", num_args = 1..=2, required = true)]
        names: Vec<String>,
    },
    /// Set the platform of an entry in a local manifest list
    Annotate {
        #[arg(long)]
        os: Option<String>,
        #[arg(long)]
        arch: Option<String>,
        #[arg(long)]
        variant: Option<String>,
        /// Set the version of the operating system
        #[arg(long)]
        os_version: Option<String>,
        /// Add features of the operating system, separated by commas
        #[arg(long, value_delimiter = ',')]
        os_features: Vec<String>,
        list: String,
        manifest: String,
    },
    /// Publish a local manifest list to its registry
    Push {
        /// Remove the local list after publishing it
        #[arg(short, long)]
        purge: bool,
        /// Allow plain HTTP for a loopback registry
        #[arg(long)]
        insecure: bool,
        list: String,
    },
    /// Delete local manifest lists
    Rm {
        #[arg(required = true)]
        lists: Vec<String>,
    },
}

#[derive(Deserialize, Serialize)]
struct List {
    name: String,
    entries: Vec<Entry>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    /// Normalized reference the entry was created from.
    reference: String,
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    size: u64,
    platform: Value,
    /// The manifest itself in base64. Older versions didn't save it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    raw: Option<String>,
}

impl Entry {
    /// The bytes of the manifest, from its registry if the list lacks them.
    fn bytes(&self, store: &Store, insecure: bool) -> Result<Vec<u8>> {
        if let Some(raw) = &self.raw {
            return STANDARD
                .decode(raw)
                .context("read the saved image manifest");
        }
        let source = Reference::parse(&self.reference)?;
        Ok(fetch_digest(store, &source, &self.digest, insecure)?.bytes)
    }

    fn details(&self, store: &Store, insecure: bool) -> Result<Value> {
        let name = Reference::parse(&self.reference)?.canonical();
        details(&name, self.descriptor(), &self.bytes(store, insecure)?)
    }

    fn descriptor(&self) -> Value {
        json!({
            "mediaType": self.media_type,
            "digest": self.digest,
            "size": self.size,
            "platform": self.platform,
        })
    }
}

impl List {
    fn media_type(&self) -> &'static str {
        if self
            .entries
            .iter()
            .all(|entry| entry.media_type == DOCKER_MANIFEST)
        {
            DOCKER_INDEX
        } else {
            INDEX
        }
    }

    fn index(&self) -> Value {
        json!({
            "schemaVersion": 2,
            "mediaType": self.media_type(),
            "manifests": self.entries.iter().map(Entry::descriptor).collect::<Vec<_>>(),
        })
    }

    fn entry_mut(&mut self, reference: &str) -> Result<&mut Entry> {
        let name = Reference::parse(reference)?.name;
        let list = self.name.clone();
        self.entries
            .iter_mut()
            .find(|entry| entry.reference == name)
            .with_context(|| format!("manifest for image {reference} does not exist in {list}"))
    }
}

fn fetch_digest(
    store: &Store,
    source: &Reference,
    digest: &str,
    insecure: bool,
) -> Result<RemoteManifest> {
    let name = format!("{}@{digest}", source.repository_name());
    registry::fetch_manifest(store, &name, insecure, false)
}

/// What `inspect --verbose` shows of an image manifest.
fn details(name: &str, descriptor: Value, bytes: &[u8]) -> Result<Value> {
    let kind = if descriptor["mediaType"] == DOCKER_MANIFEST {
        "SchemaV2Manifest"
    } else {
        "OCIManifest"
    };
    Ok(json!({
        "Ref": name,
        "Descriptor": descriptor,
        "Raw": STANDARD.encode(bytes),
        kind: serde_json::from_slice::<Value>(bytes)?,
    }))
}

/// The same for what a registry has under `name`: one image, or each of an
/// index.
fn remote_details(store: &Store, name: &str, insecure: bool) -> Result<Value> {
    let source = Reference::parse(name)?;
    let fetched = registry::fetch_manifest(store, name, insecure, true)?;
    if let Some(platform) = fetched.platform {
        let descriptor = json!({
            "mediaType": fetched.media_type,
            "digest": fetched.digest,
            "size": fetched.bytes.len(),
            "platform": platform,
        });
        return details(&source.canonical(), descriptor, &fetched.bytes);
    }
    let mut shown = Vec::new();
    for entry in index_entries(&fetched.bytes)? {
        let digest = entry["digest"]
            .as_str()
            .context("an entry of the index has no digest")?;
        let manifest = fetch_digest(store, &source, digest, insecure)?;
        let descriptor = json!({
            "mediaType": manifest.media_type,
            "digest": digest,
            "size": manifest.bytes.len(),
            "platform": entry["platform"],
        });
        let name = format!("{}@{digest}", source.canonical());
        shown.push(details(&name, descriptor, &manifest.bytes)?);
    }
    Ok(shown.into())
}

fn list_name(input: &str) -> Result<Reference> {
    let reference = Reference::parse(input)?;
    ensure!(
        !reference.selector.starts_with("sha256:"),
        "manifest list {input} must be a tag, not a digest"
    );
    Ok(reference)
}

fn path(store: &Store, name: &str) -> PathBuf {
    store
        .root
        .join("manifests")
        .join(format!("{:x}.json", Sha256::digest(name)))
}

fn read(store: &Store, input: &str) -> Result<Option<List>> {
    let name = list_name(input)?.name;
    match fs::read(path(store, &name)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn existing(store: &Store, input: &str) -> Result<List> {
    read(store, input)?.with_context(|| format!("No such manifest: {input}"))
}

fn write(store: &Store, list: &List) -> Result<()> {
    let target = path(store, &list.name);
    let directory = target.parent().unwrap();
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut file, list)?;
    file.persist(&target)?;
    Ok(())
}

fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub fn run(store: &Store, action: ManifestAction) -> Result<()> {
    match action {
        ManifestAction::Create {
            amend,
            insecure,
            list,
            manifests,
        } => {
            let name = list_name(&list)?.name;
            let _lock = store.lock()?;
            let mut local = match read(store, &list)? {
                Some(_) if !amend => {
                    bail!("refusing to amend an existing manifest list with no --amend flag")
                }
                Some(local) => local,
                None => List {
                    name: name.clone(),
                    entries: Vec::new(),
                },
            };
            for input in &manifests {
                let reference = Reference::parse(input)?.name;
                let fetched = registry::fetch_manifest(store, input, insecure, true)?;
                let platform = fetched
                    .platform
                    .with_context(|| format!("{input} is a manifest list"))?;
                local.entries.retain(|entry| entry.reference != reference);
                local.entries.push(Entry {
                    reference,
                    media_type: fetched.media_type,
                    digest: fetched.digest,
                    size: fetched.bytes.len() as u64,
                    platform,
                    raw: Some(STANDARD.encode(&fetched.bytes)),
                });
            }
            write(store, &local)?;
            println!("Created manifest list {name}");
        }
        ManifestAction::Inspect {
            insecure,
            verbose,
            names,
        } => match names.as_slice() {
            [list, manifest] => {
                let mut local = existing(store, list)?;
                let entry = local.entry_mut(manifest)?;
                print_json(&if verbose {
                    entry.details(store, insecure)?
                } else {
                    serde_json::from_slice(&entry.bytes(store, insecure)?)?
                })?;
            }
            [name] => match read(store, name).ok().flatten() {
                Some(local) if verbose => {
                    let entries = local.entries.iter();
                    let shown = entries.map(|entry| entry.details(store, insecure));
                    print_json(&shown.collect::<Result<_>>()?)?;
                }
                None if verbose => print_json(&remote_details(store, name, insecure)?)?,
                Some(local) => print_json(&local.index())?,
                None => {
                    let fetched = registry::fetch_manifest(store, name, insecure, false)?;
                    print_json(&serde_json::from_slice(&fetched.bytes)?)?;
                }
            },
            _ => unreachable!("clap limits inspect to one or two names"),
        },
        ManifestAction::Annotate {
            os,
            arch,
            variant,
            os_version,
            os_features,
            list,
            manifest,
        } => {
            let _lock = store.lock()?;
            let mut local = existing(store, &list)?;
            let entry = local.entry_mut(&manifest)?;
            let field = |key: &str| entry.platform[key].as_str().unwrap_or_default().to_owned();
            let os = os.unwrap_or_else(|| field("os"));
            let architecture = arch.unwrap_or_else(|| field("architecture"));
            let variant = variant.or_else(|| entry.platform["variant"].as_str().map(str::to_owned));
            let spelled = match &variant {
                Some(variant) if !variant.is_empty() => format!("{os}/{architecture}/{variant}"),
                _ => format!("{os}/{architecture}"),
            };
            let platform = ImagePlatform::parse(&spelled)?;
            entry.platform["os"] = platform.os.into();
            entry.platform["architecture"] = platform.architecture.into();
            match platform.variant {
                Some(variant) => entry.platform["variant"] = variant.into(),
                None => {
                    if let Some(fields) = entry.platform.as_object_mut() {
                        fields.remove("variant");
                    }
                }
            }
            if let Some(version) = os_version.filter(|version| !version.is_empty()) {
                entry.platform["os.version"] = version.into();
            }
            for feature in os_features.iter().filter(|feature| !feature.is_empty()) {
                let features = &mut entry.platform["os.features"];
                if features.is_null() {
                    *features = json!([]);
                }
                let features = features
                    .as_array_mut()
                    .context("the OS features of the entry are not a list")?;
                if !features.iter().any(|known| known == feature) {
                    features.push(feature.as_str().into());
                }
            }
            write(store, &local)?;
        }
        ManifestAction::Push {
            purge,
            insecure,
            list,
        } => {
            let target = list_name(&list)?;
            let local = existing(store, &list)?;
            ensure!(!local.entries.is_empty(), "manifest list {list} is empty");
            for entry in &local.entries {
                let source = Reference::parse(&entry.reference)?;
                ensure!(
                    source.registry == target.registry && source.repository == target.repository,
                    "{} is not in {}; Bocker pushes manifest lists only from images in the same repository",
                    entry.reference,
                    target.name
                );
            }
            let bytes = serde_json::to_vec(&local.index())?;
            let digest =
                registry::publish_manifest(store, &list, &bytes, local.media_type(), insecure)?;
            if purge {
                let _lock = store.lock()?;
                fs::remove_file(path(store, &local.name))?;
            }
            println!("{digest}");
        }
        ManifestAction::Rm { lists } => {
            let _lock = store.lock()?;
            let mut missing = Vec::new();
            for list in &lists {
                match read(store, list)? {
                    Some(local) => fs::remove_file(path(store, &local.name))?,
                    None => missing.push(list.as_str()),
                }
            }
            ensure!(
                missing.is_empty(),
                "No such manifest: {}",
                missing.join(", ")
            );
        }
    }
    Ok(())
}

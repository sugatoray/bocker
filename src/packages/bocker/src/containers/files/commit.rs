use std::{
    fs::{self, File},
    path::Path,
};

use anyhow::{Context, Result};
use clap::Args;
use serde_json::{Value, json};

use super::{Scope, container_scope, tree};
use crate::{
    containers::Container,
    image::config::{apply_changes, timestamp},
    image::layers,
    image::reference,
    store::{Store, digest, read_json},
};

#[derive(Args)]
pub struct Commit {
    #[command(flatten)]
    pub options: CommitOptions,
    /// Don't pause the container, so that it can change files meanwhile
    #[arg(long)]
    pub no_pause: bool,
    pub container: String,
    pub repository: Option<String>,
}

#[derive(Args)]
pub struct CommitOptions {
    #[arg(short, long, default_value = "")]
    author: String,
    #[arg(short, long, default_value = "")]
    message: String,
    #[arg(short = 'c', long = "change")]
    changes: Vec<String>,
    /// Pause a running container while capturing the new layer
    #[arg(short, long, default_value_t = true, action = clap::ArgAction::Set,
        num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    pause: bool,
}

fn process_config(mut config: Value, container: &Container, process: &Value) -> Result<Value> {
    let args = process["args"]
        .as_array()
        .context("missing process arguments")?;
    let args = crate::containers::init::command(container, args);
    if let Some(entry) = &container.entrypoint_override {
        config["Entrypoint"] = if entry.is_empty() {
            json!([])
        } else {
            json!([entry])
        };
    }
    let entry = config["Entrypoint"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    // Legacy containers did not save explicit entrypoint overrides.
    let command = if let Some(rest) = args.strip_prefix(entry) {
        rest
    } else {
        config["Entrypoint"] = json!([]);
        args
    };
    config["Cmd"] = json!(command);
    config["Env"] = match &container.requested {
        Some(requested) => requested.env(process),
        None => process["env"].clone(),
    };
    config["WorkingDir"] = process["cwd"].clone();
    if let Some(signal) = &container.stop_signal {
        config["StopSignal"] = json!(signal);
    }
    if !container.labels.is_empty() {
        config["Labels"] = json!(container.labels);
    }
    Ok(config)
}

pub fn commit(store: &Store, options: Commit) -> Result<String> {
    let Commit {
        options,
        no_pause,
        container,
        repository,
    } = options;
    let tag = repository
        .as_deref()
        .map(reference::parse_tag)
        .transpose()?;
    let guard = store.lock()?;
    let container = store.resolve_container(&container)?;
    let name = container.key.as_str();
    let current = container_scope(store, name)?;
    let bundle = store.bundle(name)?;

    let spec: Value = read_json(&bundle.join("config.json"))?;
    let index = store.index()?;
    let base = index
        .images
        .get(&container.image_id)
        .context("missing base image for commit")?;
    let mut config = base.config.clone();
    let effective = process_config(config["config"].take(), &container, &spec["process"])?;
    config["config"] =
        apply_changes(effective, &options.changes).context("invalid commit change")?;

    let stage = layers::Staging::new_in(&store.root)?;
    let baseline = stage.path().join("baseline");
    fs::create_dir(&baseline)?;
    store.apply_image_layers(base, &baseline)?;
    let before = Scope::container(&baseline)?.open(Path::new("/"), true)?;
    let layer = stage.path().join("delta.tar");
    let output = File::create(&layer)?;
    let pause = options.pause && !no_pause && store.state(name)?["status"] == "running";
    if pause {
        store
            .freeze(name, true)
            .context("cannot pause for commit, use --pause=false for a live snapshot")?;
    }
    let snapshot = tree::diff::layer(&before, &current, output);
    if pause {
        store
            .freeze(name, false)
            .context("could not resume container after commit")?;
    }
    snapshot?;

    // Pin shared blobs across the handoff to install_image's own store lock.
    let mut files = Vec::new();
    for (i, blob) in base.layers.iter().enumerate() {
        let path = stage.path().join(i.to_string());
        fs::hard_link(store.layer(blob), &path)?;
        files.push(path);
    }
    files.push(layer);
    drop(guard);

    let ids = files
        .iter()
        .map(|path| Ok(format!("sha256:{}", digest(layers::open(path)?)?)))
        .collect::<Result<Vec<_>>>()?;
    config["rootfs"] = json!({"type":"layers","diff_ids":ids});
    let created = timestamp();
    config["created"] = json!(created);
    config["author"] = json!(options.author);
    if config["history"].is_null() {
        config["history"] = json!([]);
    }
    let history = config["history"]
        .as_array_mut()
        .context("invalid image history")?;
    history.push(
        json!({"created":created,"author":options.author,"comment":options.message,
       "created_by":options.changes.join(" ")}),
    );
    store.install_image(tag.as_deref(), &serde_json::to_vec(&config)?, &files)
}

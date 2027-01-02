//! `bocker inspect`, `container inspect` and `image inspect`: the Engine
//! API's documents, printed as the Docker CLI prints them.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;
use serde_json::{Value, json};

use super::{ApiError, read};
use crate::{
    events::format::{parse_template, render, template_value},
    image::platform::ImagePlatform,
    store::Store,
};

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Container,
    Image,
    Network,
    Volume,
}

/// Docker's lookup order for a name without `--type`.
const KINDS: [(&str, Kind); 4] = [
    ("container", Kind::Container),
    ("image", Kind::Image),
    ("network", Kind::Network),
    ("volume", Kind::Volume),
];

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Output a Go template's text for each object, or compact JSON (json)
    #[arg(short, long)]
    format: Option<String>,
    /// Look only for this type: container, image, network or volume
    #[arg(long = "type", value_name = "TYPE")]
    kind: Option<String>,
    /// Show the sizes of containers' files (SizeRw and SizeRootFs)
    #[arg(short, long)]
    size: bool,
    #[arg(required = true, value_name = "NAME")]
    names: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct ContainerOptions {
    /// Output a Go template's text for each container, or compact JSON (json)
    #[arg(short, long)]
    format: Option<String>,
    /// Show the sizes of the container's files (SizeRw and SizeRootFs)
    #[arg(short, long)]
    size: bool,
    #[arg(required = true, value_name = "CONTAINER")]
    names: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct ImageOptions {
    /// Output a Go template's text for each image, or compact JSON (json)
    #[arg(short, long)]
    format: Option<String>,
    /// Show only images for this OS/ARCH[/VARIANT]
    #[arg(long)]
    platform: Option<String>,
    #[arg(required = true, value_name = "IMAGE")]
    names: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct NetworkOptions {
    /// Output a Go template's text for each network, or compact JSON (json)
    #[arg(short, long)]
    format: Option<String>,
    /// Accepted as in Docker, where it adds details only in a Swarm
    #[arg(short, long)]
    #[expect(dead_code)]
    verbose: bool,
    #[arg(required = true, value_name = "NETWORK")]
    names: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct VolumeOptions {
    /// Output a Go template's text for each volume, or compact JSON (json)
    #[arg(short, long)]
    format: Option<String>,
    #[arg(required = true, value_name = "VOLUME")]
    names: Vec<String>,
}

pub(crate) fn any(store: &Store, options: &Options) -> Result<i32> {
    let kind = match options.kind.as_deref() {
        None => None,
        Some(name) => match KINDS.iter().find(|(known, _)| *known == name) {
            Some((_, kind)) => Some(*kind),
            None => {
                let known = KINDS.map(|(name, _)| format!("{name:?}")).join(", ");
                eprintln!("bocker: unknown type: {name:?}: must be one of {known}");
                return Ok(1);
            }
        },
    };
    if let (true, Some(name)) = (options.size, options.kind.as_deref())
        && name != "container"
    {
        eprintln!("WARNING: --size ignored for {name}");
    }
    print(
        store,
        kind,
        &options.names,
        options.format.as_deref(),
        options.size,
    )
}

pub(crate) fn containers(store: &Store, options: &ContainerOptions) -> Result<i32> {
    let format = options.format.as_deref();
    print(
        store,
        Some(Kind::Container),
        &options.names,
        format,
        options.size,
    )
}

pub(crate) fn images(store: &Store, options: &ImageOptions) -> Result<i32> {
    let format = options.format.as_deref();
    let platform = options.platform.as_deref();
    let platform = platform.map(ImagePlatform::parse).transpose()?;
    print_with(&options.names, format, |name| {
        let document = read::image(&store.root, name, platform.as_ref())?;
        if let Some(platform) = &platform {
            let config = json!({
                "os": document["Os"],
                "architecture": document["Architecture"],
                "variant": document["Variant"],
            });
            ImagePlatform::require(&config, name, std::slice::from_ref(platform))?;
        }
        Ok(document)
    })
}

pub(crate) fn networks(store: &Store, options: &NetworkOptions) -> Result<i32> {
    let format = options.format.as_deref();
    print(store, Some(Kind::Network), &options.names, format, false)
}

pub(crate) fn volumes(store: &Store, options: &VolumeOptions) -> Result<i32> {
    let format = options.format.as_deref();
    print(store, Some(Kind::Volume), &options.names, format, false)
}

fn document(root: &Path, kind: Kind, name: &str, size: bool) -> Result<Value> {
    match kind {
        Kind::Container => read::container(root, name, size),
        Kind::Image => read::image(root, name, None),
        Kind::Network => read::network(root, name),
        Kind::Volume => read::volume(root, name),
    }
}

/// The first object of any type with this name.
fn search(root: &Path, name: &str, size: bool) -> Result<Value> {
    for (_, kind) in KINDS {
        match document(root, kind, name, size) {
            Err(error)
                if error
                    .downcast_ref::<ApiError>()
                    .is_some_and(|error| error.status == 404) => {}
            result => return result,
        }
    }
    Err(ApiError::new(404, format!("no such object: {name}")).into())
}

/// Collections that are null or left out when empty, which a template
/// can't range over.
const COLLECTIONS: [(&str, &str, bool); 18] = [
    ("Config", "Cmd", true),
    ("Config", "Entrypoint", true),
    ("Config", "Env", true),
    ("Config", "ExposedPorts", false),
    ("Config", "Labels", false),
    ("Config", "Volumes", false),
    ("HostConfig", "Binds", true),
    ("HostConfig", "CapAdd", true),
    ("HostConfig", "CapDrop", true),
    ("HostConfig", "Dns", true),
    ("HostConfig", "DnsOptions", true),
    ("HostConfig", "DnsSearch", true),
    ("HostConfig", "ExtraHosts", true),
    ("HostConfig", "GroupAdd", true),
    ("HostConfig", "PortBindings", false),
    ("HostConfig", "SecurityOpt", true),
    ("HostConfig", "Tmpfs", false),
    ("HostConfig", "Ulimits", true),
];

fn with_empty_collections(mut document: Value) -> Value {
    for (section, field, list) in COLLECTIONS {
        if document[section].is_object() && document[section][field].is_null() {
            document[section][field] = if list { json!([]) } else { json!({}) };
        }
    }
    document
}

fn print(
    store: &Store,
    kind: Option<Kind>,
    names: &[String],
    format: Option<&str>,
    size: bool,
) -> Result<i32> {
    print_with(names, format, |name| match kind {
        Some(kind) => document(&store.root, kind, name, size),
        None => search(&store.root, name, size),
    })
}

/// Prints every object found as one JSON array, or with a template as one
/// line each, and fails with status 1 if any was not found.
fn print_with(
    names: &[String],
    format: Option<&str>,
    find: impl Fn(&str) -> Result<Value>,
) -> Result<i32> {
    let format = format.unwrap_or_default();
    let template = match format {
        "" | "json" => None,
        body => match parse_template("inspect", body) {
            Ok(template) => Some(template),
            Err(error) => {
                eprintln!("bocker: template parsing error: {error:#}");
                // Docker's status for a template it can't parse.
                return Ok(64);
            }
        },
    };
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let mut printed = false;
    for name in names {
        let result = find(name).and_then(|document| {
            match &template {
                Some(template) => {
                    let mut document = with_empty_collections(document);
                    // Docker's templates know the field by its name in Go too.
                    if let (true, Some(id)) = (format.contains(".ID"), document.get("Id")) {
                        document["ID"] = id.clone();
                    }
                    println!("{}", render(template, template_value(&document))?);
                    printed = true;
                }
                None => found.push(document),
            }
            Ok(())
        });
        if let Err(error) = result {
            errors.push(error);
        }
    }
    match format {
        "" => {
            let indent = serde_json::ser::PrettyFormatter::with_indent(b"    ");
            let mut text = Vec::new();
            found.serialize(&mut serde_json::Serializer::with_formatter(
                &mut text, indent,
            ))?;
            println!("{}", String::from_utf8(text)?);
        }
        "json" => println!("{}", serde_json::to_string(&found)?),
        // As Docker does when no object has text to print.
        _ if !printed => println!(),
        _ => {}
    }
    for error in &errors {
        eprintln!("bocker: {error:#}");
    }
    Ok(i32::from(!errors.is_empty()))
}

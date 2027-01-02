//! `compose build`, and the settings of `build`.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::{
    dry_run,
    interpolate::key_text,
    model::{Environment, ExtraHosts, Project, order, scalar},
    project::Loaded,
    quiet,
    resources::Grant,
    say,
    settings::{Pairs, Ulimit, ulimits},
    variables::Variables,
};
use crate::{
    builder::{self, Build, Patterns},
    store::Store,
};

/// `build`: the folder alone, or all the settings.
#[derive(Deserialize, Serialize)]
#[serde(untagged, try_from = "Value")]
pub enum BuildSpec {
    Context(String),
    Options(Box<BuildSettings>),
}

impl TryFrom<Value> for BuildSpec {
    type Error = anyhow::Error;

    fn try_from(value: Value) -> Result<Self> {
        Ok(match value {
            Value::Mapping(_) => Self::Options(serde_yaml_ng::from_value(value)?),
            Value::String(context) => Self::Context(context),
            _ => bail!("expected a folder or a mapping"),
        })
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BuildSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    dockerfile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dockerfile_inline: Option<String>,
    #[serde(skip_serializing_if = "Environment::is_empty")]
    args: Environment,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    labels: Pairs,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    secrets: Vec<Grant>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    ssh: Pairs,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    no_cache: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    no_cache_filter: Option<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pull: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extra_hosts: Option<ExtraHosts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shm_size: Option<Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    ulimits: BTreeMap<String, Ulimit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    platforms: Vec<String>,
    // What only BuildKit has.
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_from: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_to: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provenance: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sbom: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    additional_contexts: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entitlements: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    isolation: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    privileged: bool,
}

/// The arguments with a value, of which those without one of their own take
/// it from the project's variables.
fn arguments(args: &Environment, variables: &Variables) -> Result<BTreeMap<String, String>> {
    Ok(args
        .entries(variables)?
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect())
}

impl BuildSettings {
    /// As `bocker build` takes them, without what needs the project.
    fn options(&self) -> Result<Build> {
        let network = match self.network.as_deref() {
            None | Some("" | "default" | "none") => "none",
            Some("host") => "host",
            Some(network) => bail!("unsupported network {network:?}: use none or host"),
        };
        Ok(Build {
            target: self.target.clone(),
            labels: self.labels.assignments(),
            dockerfile: self.dockerfile_inline.clone(),
            network: network.into(),
            // Without the cache for a stage, the result is the same.
            no_cache: self.no_cache || self.no_cache_filter.is_some(),
            pull: self.pull,
            add_hosts: ExtraHosts::entries(&self.extra_hosts)?,
            shm_size: scalar(&self.shm_size, "shm_size")?,
            ulimits: ulimits(&self.ulimits),
            ..Default::default()
        })
    }

    fn check(&self, service: &str, project: &Project) -> Result<()> {
        ensure!(
            self.dockerfile.is_none() || self.dockerfile_inline.is_none(),
            "dockerfile and dockerfile_inline exclude each other"
        );
        for (setting, given) in [
            ("additional_contexts", self.additional_contexts.is_some()),
            ("entitlements", self.entitlements.is_some()),
            (
                "isolation",
                !matches!(self.isolation.as_deref(), None | Some("" | "default")),
            ),
            ("privileged", self.privileged),
        ] {
            ensure!(!given, "{setting} is not supported");
        }
        let platform = format!("linux/{}", crate::containers::platform());
        ensure!(
            self.platforms.iter().all(|wanted| *wanted == platform),
            "platforms: this computer builds only for {platform}"
        );
        let wanted = |value: &Option<Value>| {
            let value = value.as_ref().map(key_text);
            value.is_some_and(|value| value != "false")
        };
        for (setting, given) in [
            ("cache_from", self.cache_from.is_some()),
            ("cache_to", self.cache_to.is_some()),
            ("provenance", wanted(&self.provenance)),
            ("sbom", wanted(&self.sbom)),
        ] {
            if given {
                eprintln!("bocker: warning: service {service:?}: build.{setting} is ignored");
            }
        }
        project.check_secrets(&self.secrets)?;
        self.options()?.step_settings().map(drop)
    }
}

impl BuildSpec {
    fn context(&self) -> &str {
        match self {
            Self::Context(context) => context,
            Self::Options(settings) => settings.context.as_deref().unwrap_or("."),
        }
    }

    pub fn check(&self, service: &str, project: &Project) -> Result<()> {
        let context = self.context();
        ensure!(
            !context.contains("://") && !context.starts_with("git@"),
            "the context {context:?} is not a folder: Bocker builds only from folders"
        );
        match self {
            Self::Context(_) => Ok(()),
            Self::Options(settings) => settings.check(service, project),
        }
    }

    /// The arguments, if the long form is used.
    pub fn arguments(&self) -> Option<&Environment> {
        match self {
            Self::Context(_) => None,
            Self::Options(settings) => Some(&settings.args),
        }
    }

    /// Gives the arguments without a value the one of the project's variable.
    pub fn resolve(&mut self, variables: &Variables) -> Result<()> {
        if let Self::Options(settings) = self {
            let args = arguments(&settings.args, variables)?.into_iter();
            settings.args =
                Environment::Mapping(args.map(|(name, value)| (name, value.into())).collect());
        }
        Ok(())
    }
}

#[derive(Args, Default)]
pub struct Options {
    /// Set a build argument for all services: KEY=VALUE, or KEY to take its
    /// value from the project's variables
    #[arg(long = "build-arg", value_name = "KEY=VALUE")]
    build_args: Vec<String>,
    /// Run every step again instead of using the results of earlier builds
    #[arg(long)]
    no_cache: bool,
    /// Ask the registry for a newer version of every image that the builds use
    #[arg(long)]
    pull: bool,
    /// Print nothing, except the output of a step that fails
    #[arg(short, long)]
    quiet: bool,
    /// Give `RUN --mount=type=ssh` an SSH agent: default (SSH_AUTH_SOCK) or
    /// ID=SOCKET
    #[arg(long, value_name = "default|ID=SOCKET")]
    ssh: Vec<String>,
    /// Also build the services that the named ones depend on
    #[arg(long)]
    with_dependencies: bool,
    services: Vec<String>,
}

impl Options {
    /// The usual build, which may print nothing.
    pub fn quiet(quiet: bool) -> Self {
        Self {
            quiet,
            ..Self::default()
        }
    }
}

impl Loaded {
    /// Builds the image of a service, if it has a `build`.
    pub fn build(&self, store: &Store, service: &str, options: &Options) -> Result<()> {
        let config = &self.project.services[service];
        let Some(spec) = &config.build else {
            return Ok(());
        };
        if dry_run() {
            let image = config.image(&self.name, service);
            say(format_args!("Image {image} Built"));
            return Ok(());
        }
        let place = || format!("build of service {service}");
        let quiet = options.quiet || quiet();
        let mut build = self.request(spec, config.image(&self.name, service), options);
        if let Ok(build) = &mut build {
            build.quiet = quiet;
        }
        let image = builder::build(store, &build.with_context(place)?).with_context(place)?;
        if !quiet {
            println!("Built {image}");
        }
        Ok(())
    }

    /// The folder that a service is built from, and what the build leaves out.
    pub fn build_filter(&self, service: &str) -> Result<Option<(PathBuf, Patterns)>> {
        let Some(spec) = &self.project.services[service].build else {
            return Ok(None);
        };
        let context = PathBuf::from(self.full_path(spec.context()));
        let dockerfile = match spec {
            BuildSpec::Options(settings) => settings.dockerfile.as_ref(),
            BuildSpec::Context(_) => None,
        };
        let dockerfile = context.join(dockerfile.map_or("Dockerfile", String::as_str));
        let patterns = builder::context::filter(&context, Some(&dockerfile))?;
        Ok(Some((context, patterns)))
    }

    fn request(&self, spec: &BuildSpec, image: String, options: &Options) -> Result<Build> {
        let context = self.path(spec.context())?;
        let defaults = BuildSettings::default();
        let settings = match spec {
            BuildSpec::Context(_) => &defaults,
            BuildSpec::Options(settings) => settings,
        };
        let mut args = arguments(&settings.args, &self.variables)?;
        args.extend(arguments(
            &Environment::List(options.build_args.clone()),
            &self.variables,
        )?);
        let mut ssh = Vec::new();
        for (id, socket) in BTreeMap::from(settings.ssh.clone()) {
            ssh.push(match socket.as_str() {
                "" => id,
                socket => format!("{id}={}", self.path(socket)?.display()),
            });
        }
        ssh.extend(options.ssh.iter().cloned());
        let build = settings.options()?;
        Ok(Build {
            tag: std::iter::once(image)
                .chain(settings.tags.iter().cloned())
                .collect(),
            file: settings.dockerfile.as_ref().map(|file| context.join(file)),
            build_args: args
                .into_iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect(),
            secret_values: self.build_secrets(&settings.secrets)?,
            ssh,
            no_cache: build.no_cache || options.no_cache,
            pull: build.pull || options.pull,
            quiet: options.quiet,
            context,
            ..build
        })
    }
}

pub fn run(store: &Store, mut loaded: Loaded, options: &Options) -> Result<()> {
    loaded.project.activate(&options.services);
    loaded.project.require(&options.services)?;
    let mut services = order(&loaded.project, &options.services)?;
    services.retain(|service| {
        let named = options.services.is_empty()
            || options.with_dependencies
            || options.services.iter().any(|name| name == service);
        named && loaded.project.services[*service].build.is_some()
    });
    if services.is_empty() {
        eprintln!("bocker: warning: no services to build");
    }
    for service in services {
        loaded.build(store, service, options)?;
    }
    Ok(())
}

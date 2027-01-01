//! What a project has beside its services: volumes, networks, and the secrets
//! and configs that become files in a container.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::{
    canonical::clean,
    dry_run,
    interpolate::key_text,
    model::{Project, Service, bind_source},
    project::Loaded,
    say,
    settings::{Pairs, mode},
    variables::Variables,
};
use crate::{
    containers::files::put_file,
    networks::{NewNetwork, check_driver, validate_name},
    store::Store,
};

/// Whether something exists outside the project, and its name in the old form
/// `external: {name: NAME}`.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(try_from = "Value", into = "bool")]
pub struct External {
    set: bool,
    name: Option<String>,
}

impl TryFrom<Value> for External {
    type Error = anyhow::Error;

    fn try_from(value: Value) -> Result<Self> {
        let name = match &value {
            Value::Bool(set) => {
                return Ok(Self {
                    set: *set,
                    name: None,
                });
            }
            Value::Mapping(fields) if fields.keys().all(|key| key == "name") => fields.get("name"),
            _ => bail!("external must be true or false"),
        };
        Ok(Self {
            set: true,
            name: name.map(key_text),
        })
    }
}

impl From<External> for bool {
    fn from(external: External) -> Self {
        external.set
    }
}

impl External {
    fn is_unset(&self) -> bool {
        !self.set
    }

    /// Moves the name of the old form to `name`.
    fn settle(&mut self, name: &mut Option<String>) -> Result<()> {
        if let Some(own) = self.name.take() {
            ensure!(
                name.as_ref().is_none_or(|name| *name == own),
                "name and external.name are different"
            );
            *name = Some(own);
        }
        Ok(())
    }
}

/// The name of a project's volume or network outside the project.
fn full_name(project: &Project, key: &str, name: Option<&String>, external: bool) -> String {
    match name {
        Some(name) => name.clone(),
        None if external => key.to_owned(),
        None => format!("{}_{key}", project.name.as_deref().unwrap_or_default()),
    }
}

/// The labels of something that the project makes.
fn labels(project: &str, kind: &str, key: &str, own: &Pairs) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::from(own.clone());
    labels.insert("com.docker.compose.project".into(), project.into());
    labels.insert(format!("com.docker.compose.{kind}"), key.into());
    labels
}

/// A top-level network.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectNetwork {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    driver_opts: Pairs,
    #[serde(skip_serializing_if = "Option::is_none")]
    ipam: Option<Ipam>,
    #[serde(skip_serializing_if = "External::is_unset")]
    external: External,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    internal: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    attachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    enable_ipv4: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    enable_ipv6: Option<bool>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    labels: Pairs,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Ipam {
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    config: Vec<IpamConfig>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    options: Pairs,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct IpamConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    subnet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ip_range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gateway: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    aux_addresses: Pairs,
}

impl ProjectNetwork {
    /// The network as `network create` makes it, without the labels of the
    /// project.
    fn options(&self) -> Result<NewNetwork> {
        ensure!(
            self.driver_opts.is_empty(),
            "network driver options are not supported"
        );
        ensure!(
            self.enable_ipv4 != Some(false),
            "networks without IPv4 are not supported"
        );
        ensure!(
            self.enable_ipv6 != Some(true),
            "IPv6 networks are not supported"
        );
        let driver = self.driver.as_deref().filter(|driver| !driver.is_empty());
        check_driver(driver.unwrap_or("bridge"))?;
        let mut new = NewNetwork {
            driver: "bridge".into(),
            internal: self.internal,
            attachable: self.attachable,
            ..Default::default()
        };
        if let Some(ipam) = &self.ipam {
            if let Some(driver) = &ipam.driver {
                ensure!(driver == "default", "unsupported IPAM driver {driver:?}");
            }
            ensure!(
                ipam.config.len() < 2,
                "a network has only one subnet in Bocker"
            );
            new.ipam_options = ipam.options.clone().into();
            if let Some(config) = ipam.config.first() {
                new.subnet.clone_from(&config.subnet);
                new.gateway = config
                    .gateway
                    .as_deref()
                    .map(crate::networks::parse_ip)
                    .transpose()?;
                new.ip_range = config
                    .ip_range
                    .as_deref()
                    .map(str::parse)
                    .transpose()
                    .map_err(|error: String| anyhow!(error))?;
                new.aux_addresses = config.aux_addresses.clone().into();
            }
        }
        Ok(new)
    }

    fn settle(&mut self) -> Result<()> {
        self.external.settle(&mut self.name)?;
        self.options()?.check()
    }
}

/// A top-level volume. The local driver's options make a host-folder volume
/// (`type: none`, `o: bind`, `device: /PATH`), as `volume create -o` does.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectVolume {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    driver_opts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "External::is_unset")]
    external: External,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    labels: Pairs,
}

impl ProjectVolume {
    /// Checked driver options, empty for a plain volume.
    fn options(&self) -> Result<BTreeMap<String, String>> {
        if let Some(driver) = &self.driver {
            ensure!(driver == "local", "unsupported volume driver {driver:?}");
        }
        crate::volumes::local_options(self.driver_opts.clone())
    }

    fn settle(&mut self) -> Result<()> {
        self.external.settle(&mut self.name)?;
        if self.external.set {
            for (key, given) in [
                ("driver", self.driver.is_some()),
                ("driver_opts", !self.driver_opts.is_empty()),
                ("labels", !self.labels.is_empty()),
            ] {
                ensure!(!given, "an external volume can't have {key:?}");
            }
        }
        if let Some(name) = &self.name {
            crate::volumes::validate_name(name)?;
        }
        self.options().map(drop)
    }
}

/// A top-level secret or config.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Content {
    /// The variables of the included file that it is from.
    #[serde(skip)]
    pub scope: Option<Rc<Variables>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "External::is_unset")]
    external: External,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    labels: Pairs,
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    driver_opts: Pairs,
    #[serde(skip_serializing_if = "Option::is_none")]
    template_driver: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Secret,
    Config,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Secret => "secret",
            Self::Config => "config",
        }
    }
}

impl Content {
    fn settle(&mut self, kind: Kind, key: &str) -> Result<()> {
        self.external.settle(&mut self.name)?;
        let sources = [&self.file, &self.environment, &self.content];
        let given = sources.iter().filter(|source| source.is_some()).count();
        ensure!(
            kind == Kind::Config || self.content.is_none(),
            "a secret can't have \"content\""
        );
        let names = match kind {
            Kind::Secret => "file and environment",
            Kind::Config => "file, environment and content",
        };
        ensure!(given < 2, "{names} exclude each other");
        ensure!(
            !self.external.set || given == 0,
            "external excludes {names}"
        );
        ensure!(self.external.set || given == 1, "set one of {names}");
        for (field, given) in [
            ("labels", !self.labels.is_empty()),
            ("driver", self.driver.is_some()),
            ("template_driver", self.template_driver.is_some()),
        ] {
            if given {
                eprintln!(
                    "bocker: warning: {} {key}: {field} only applies to Swarm",
                    kind.name()
                );
            }
        }
        Ok(())
    }
}

/// A service's use of a secret or config.
#[derive(Deserialize, Serialize)]
#[serde(untagged, try_from = "Value")]
pub enum Grant {
    Short(String),
    Long(Box<LongGrant>),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LongGrant {
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uid: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gid: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<Value>,
}

impl TryFrom<Value> for Grant {
    type Error = anyhow::Error;

    fn try_from(value: Value) -> Result<Self> {
        Ok(match value {
            Value::Mapping(_) => Self::Long(serde_yaml_ng::from_value(value)?),
            Value::String(name) => Self::Short(name),
            _ => bail!("expected a name or a mapping"),
        })
    }
}

/// Where a secret or config goes in the container. A `target` that isn't
/// absolute is a name below the default folder.
pub fn grant_target(config: bool, source: &str, target: Option<&str>) -> String {
    let folder = if config { "/" } else { "/run/secrets/" };
    match target.filter(|target| !target.is_empty()) {
        Some(target) if target.starts_with('/') => target.to_owned(),
        target => format!("{folder}{}", target.unwrap_or(source)),
    }
}

impl Grant {
    fn source(&self) -> &str {
        match self {
            Self::Short(name) => name,
            Self::Long(grant) => &grant.source,
        }
    }

    fn target(&self, kind: Kind) -> String {
        let target = match self {
            Self::Short(_) => None,
            Self::Long(grant) => grant.target.as_deref(),
        };
        grant_target(kind == Kind::Config, self.source(), target)
    }

    fn mode(&self) -> Result<Option<u32>> {
        let Self::Long(grant) = self else {
            return Ok(None);
        };
        let Some(value) = &grant.mode else {
            return Ok(None);
        };
        // Only a number can be decimal.
        ensure!(
            value.as_str().is_none_or(|text| text.starts_with('0')),
            "invalid file mode {:?}: use an octal number such as 0440",
            key_text(value)
        );
        mode(value, "file mode").map(Some)
    }

    fn check(&self, kind: Kind, project: &Project) -> Result<()> {
        let (name, source) = (kind.name(), self.source());
        project
            .content(kind, source)
            .with_context(|| format!("undefined {name} {source:?}"))?;
        self.mode().with_context(|| format!("{name} {source}"))?;
        Ok(())
    }

    /// Whether the file is to belong to someone else than root.
    fn has_owner(&self) -> bool {
        let Self::Long(grant) = self else {
            return false;
        };
        [&grant.uid, &grant.gid]
            .into_iter()
            .flatten()
            .any(|id| key_text(id) != "0")
    }
}

/// An entry of a service's `volumes`.
#[derive(Deserialize, Serialize)]
#[serde(untagged, try_from = "Value")]
pub enum Mount {
    /// `[SOURCE:]TARGET[:MODE]`.
    Short(String),
    Long(Box<LongMount>),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LongMount {
    r#type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    target: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    read_only: bool,
    /// Of use to Docker Desktop once, and ignored since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    consistency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bind: Option<BindOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    volume: Option<VolumeOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tmpfs: Option<TmpfsOptions>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct BindOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    propagation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    create_host_path: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recursive: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selinux: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct VolumeOptions {
    #[serde(skip_serializing_if = "Pairs::is_empty")]
    labels: Pairs,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    nocopy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    subpath: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct TmpfsOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<Value>,
}

impl TryFrom<Value> for Mount {
    type Error = anyhow::Error;

    fn try_from(value: Value) -> Result<Self> {
        Ok(match value {
            Value::Mapping(_) => Self::Long(serde_yaml_ng::from_value(value)?),
            Value::String(text) => Self::Short(text),
            _ => bail!("expected SOURCE:TARGET or a mapping"),
        })
    }
}

impl From<String> for Mount {
    fn from(text: String) -> Self {
        Self::Short(text)
    }
}

impl Mount {
    /// The path of the host that this mounts, as the file has it.
    pub fn host_path(&self) -> Option<&str> {
        match self {
            Self::Short(text) => text
                .split_once(':')
                .map(|(source, _)| source)
                .filter(|source| bind_source(source)),
            Self::Long(mount) => mount.source.as_deref().filter(|_| mount.r#type == "bind"),
        }
    }

    /// The volume of the project that this mounts.
    pub fn volume(&self) -> Option<&str> {
        match self {
            Self::Short(text) => text
                .split_once(':')
                .map(|(source, _)| source)
                .filter(|source| !bind_source(source)),
            Self::Long(mount) if mount.r#type == "volume" => {
                mount.source.as_deref().filter(|source| !source.is_empty())
            }
            Self::Long(_) => None,
        }
    }

    /// The options of `run` for this mount: of `--volume` and of `--mount`.
    fn options(
        &self,
        path: impl Fn(&str) -> Result<PathBuf>,
        volume: impl Fn(&str) -> Result<String>,
    ) -> Result<(Option<String>, Option<String>)> {
        let mount = match self {
            Self::Short(text) => {
                let Some((source, target)) = text.split_once(':') else {
                    return Ok((Some(text.clone()), None));
                };
                let source = if bind_source(source) {
                    path(source)?.display().to_string()
                } else {
                    volume(source)?
                };
                return Ok((Some(format!("{source}:{target}")), None));
            }
            Self::Long(mount) => mount,
        };
        let target = &mount.target;
        let mode = if mount.read_only { "ro" } else { "rw" };
        let mut fields = vec![format!("type={},target={target}", mount.r#type)];
        if mount.read_only {
            fields.push("readonly".into());
        }
        match mount.r#type.as_str() {
            "bind" => {
                let source = path(mount.source.as_deref().unwrap_or_default())?;
                let options = mount.bind.as_ref();
                ensure!(
                    options.and_then(|bind| bind.create_host_path) != Some(false)
                        || source.exists(),
                    "bind source path does not exist: {}",
                    source.display()
                );
                if options.and_then(|bind| bind.recursive.as_deref()) != Some("disabled") {
                    // Makes a folder that is missing, which --mount doesn't.
                    let text = format!("{}:{target}:{mode}", source.display());
                    return Ok((Some(text), None));
                }
                if !source.exists() {
                    std::fs::create_dir_all(&source)
                        .with_context(|| format!("create bind source {}", source.display()))?;
                }
                fields.push(format!("source={}", source.display()));
                fields.push("bind-recursive=disabled".into());
            }
            "volume" => {
                if let Some(source) = self.volume() {
                    fields.push(format!("source={}", volume(source)?));
                }
                if mount.volume.as_ref().is_some_and(|volume| volume.nocopy) {
                    fields.push("volume-nocopy".into());
                }
            }
            _ => {
                let options = mount.tmpfs.as_ref();
                if let Some(size) = options.and_then(|tmpfs| tmpfs.size.as_ref()) {
                    fields.push(format!("tmpfs-size={}", key_text(size)));
                }
                if let Some(value) = options.and_then(|tmpfs| tmpfs.mode.as_ref()) {
                    let mode = self::mode(value, "tmpfs mode")?;
                    fields.push(format!("tmpfs-mode={mode:o}"));
                }
            }
        }
        Ok((None, Some(fields.join(","))))
    }

    fn check(&self) -> Result<()> {
        let Self::Long(mount) = self else {
            return Ok(());
        };
        let LongMount { r#type, target, .. } = &**mount;
        let source = mount.source.as_deref().filter(|source| !source.is_empty());
        ensure!(!target.is_empty(), "the target is missing");
        match r#type.as_str() {
            "bind" => ensure!(source.is_some(), "the source of a bind is missing"),
            "tmpfs" => ensure!(source.is_none(), "a tmpfs has no source"),
            "volume" => {}
            _ => bail!("unsupported type {type:?}: use bind, volume or tmpfs"),
        }
        for (section, given) in [
            ("bind", mount.bind.is_some()),
            ("volume", mount.volume.is_some()),
            ("tmpfs", mount.tmpfs.is_some()),
        ] {
            if given && section != r#type {
                eprintln!(
                    "bocker: warning: the volume at {target} has type {type}, so its {section} options do nothing"
                );
            }
        }
        if let Some(bind) = &mount.bind {
            if let Some(propagation) = &bind.propagation {
                ensure!(
                    matches!(propagation.as_str(), "" | "private" | "rprivate"),
                    "bind propagation {propagation:?} is not supported"
                );
            }
            if let Some(recursive) = &bind.recursive {
                ensure!(
                    matches!(recursive.as_str(), "enabled" | "disabled"),
                    "unsupported bind.recursive value {recursive:?}: use enabled or disabled"
                );
            }
        }
        if let Some(volume) = &mount.volume {
            ensure!(volume.subpath.is_none(), "volume.subpath is not supported");
            if !volume.labels.is_empty() {
                eprintln!("bocker: warning: the volume at {target}: volume.labels is ignored");
            }
        }
        // For the values in them.
        self.options(|_| Ok("/".into()), |_| Ok("volume".into()))
            .map(drop)
    }
}

/// A file that a container gets when it is made.
struct ContainerFile {
    target: String,
    content: String,
    mode: u32,
}

impl Service {
    fn grants(&self) -> impl Iterator<Item = (Kind, &Grant)> {
        let secrets = self.secrets.iter().map(|grant| (Kind::Secret, grant));
        secrets.chain(self.configs.iter().map(|grant| (Kind::Config, grant)))
    }

    /// Checks the volumes, secrets and configs that the service uses.
    pub fn check_resources(&self, project: &Project) -> Result<()> {
        for mount in &self.volumes {
            mount.check().context("volumes")?;
            if let Some(volume) = mount.volume() {
                ensure!(
                    project.volumes.contains_key(volume),
                    "undefined volume {volume:?}"
                );
            }
        }
        for (kind, grant) in self.grants() {
            grant.check(kind, project)?;
        }
        Ok(())
    }

    /// The `--volume` and `--mount` options of the service, whose volumes are
    /// made here.
    pub fn mounts(&self, store: &Store, loaded: &Loaded) -> Result<[Vec<String>; 2]> {
        let (mut mounts, mut specs) = (Vec::new(), Vec::new());
        for mount in &self.volumes {
            let (mount, spec) = mount.options(
                |path| loaded.path(path),
                |volume| project_volume(store, &loaded.project, volume),
            )?;
            mounts.extend(mount);
            specs.extend(spec);
        }
        for (kind, grant) in self.grants() {
            let source = grant.source();
            let Some(path) = loaded.file(kind, source)? else {
                continue;
            };
            if grant.has_owner() || grant.mode()?.is_some() {
                eprintln!(
                    "bocker: warning: {} {source}: a file of the host keeps its owner and mode",
                    kind.name()
                );
            }
            mounts.push(format!("{}:{}:ro", path.display(), grant.target(kind)));
        }
        Ok([mounts, specs])
    }

    /// The secrets and configs whose content isn't in a file of the host.
    fn files(&self, loaded: &Loaded) -> Result<Vec<ContainerFile>> {
        let mut files = Vec::new();
        for (kind, grant) in self.grants() {
            let (name, source) = (kind.name(), grant.source());
            let Some(content) = loaded.content(kind, source)? else {
                continue;
            };
            if grant.has_owner() {
                eprintln!(
                    "bocker: warning: {name} {source}: the file belongs to the container's root"
                );
            }
            files.push(ContainerFile {
                target: grant.target(kind),
                content,
                mode: grant.mode()?.unwrap_or(0o444),
            });
        }
        Ok(files)
    }

    /// Writes the secrets and configs that aren't files of the host into a
    /// new container.
    pub fn add_files(&self, store: &Store, loaded: &Loaded, container: &str) -> Result<()> {
        for file in self.files(loaded)? {
            put_file(
                store,
                container,
                &file.target,
                file.content.as_bytes(),
                file.mode,
            )?;
        }
        Ok(())
    }
}

impl Loaded {
    /// A path of the Compose file, from the project's folder or with `~` from
    /// the user's.
    pub fn path(&self, path: &str) -> Result<PathBuf> {
        Ok(match path.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                let home = self
                    .variables
                    .get(crate::bridge::client::CLIENT_HOME)
                    .or_else(|| self.variables.get("HOME"))
                    .context("HOME is not set")?;
                Path::new(&home).join(rest.trim_start_matches('/'))
            }
            _ => self.directory.join(path),
        })
    }

    /// A path of the Compose file as `compose config` prints it.
    pub fn full_path(&self, path: &str) -> String {
        match self.path(path) {
            _ if path.starts_with('/') => path.to_owned(),
            Ok(full) => clean(&full).display().to_string(),
            Err(_) => path.to_owned(),
        }
    }

    /// The file of the host that a secret or config is, if it is one.
    fn file(&self, kind: Kind, source: &str) -> Result<Option<PathBuf>> {
        let content = self.project.content(kind, source).context("undefined")?;
        let Some(file) = &content.file else {
            return Ok(None);
        };
        let path = self.path(file)?;
        ensure!(
            path.exists(),
            "the file of {} {source} does not exist: {}",
            kind.name(),
            path.display()
        );
        Ok(Some(path))
    }

    /// The content of a secret or config that isn't a file of the host.
    fn content(&self, kind: Kind, source: &str) -> Result<Option<String>> {
        let name = kind.name();
        let given = self.project.content(kind, source).context("undefined")?;
        ensure!(
            !given.external.set,
            "{name} {source} is external, and only Swarm keeps {name}s"
        );
        let Some(variable) = &given.environment else {
            return Ok(given.content.clone());
        };
        let value = given
            .scope
            .as_deref()
            .unwrap_or(&self.variables)
            .get(variable);
        value
            .map(Some)
            .with_context(|| format!("the variable {variable:?} of {name} {source} is not set"))
    }

    /// The values of a build's secrets by the ID that `RUN --mount` has.
    pub fn build_secrets(&self, grants: &[Grant]) -> Result<BTreeMap<String, Vec<u8>>> {
        let mut secrets = BTreeMap::new();
        for grant in grants {
            let source = grant.source();
            let value = match self.file(Kind::Secret, source)? {
                Some(path) => {
                    std::fs::read(&path).with_context(|| format!("read {}", path.display()))?
                }
                None => {
                    let content = self.content(Kind::Secret, source)?;
                    content.unwrap_or_default().into_bytes()
                }
            };
            let id = match grant {
                Grant::Short(name) => name,
                Grant::Long(grant) => grant.target.as_ref().unwrap_or(&grant.source),
            };
            secrets.insert(id.clone(), value);
        }
        Ok(secrets)
    }
}

impl Project {
    fn content(&self, kind: Kind, name: &str) -> Option<&Content> {
        match kind {
            Kind::Secret => self.secrets.get(name),
            Kind::Config => self.configs.get(name),
        }
    }

    /// Checks the secrets of a build.
    pub fn check_secrets(&self, grants: &[Grant]) -> Result<()> {
        grants
            .iter()
            .try_for_each(|grant| grant.check(Kind::Secret, self))
    }

    /// The name that a network of the file has in the store.
    pub fn network_name(&self, network: &str) -> String {
        let config = self.networks.get(network).and_then(Option::as_ref);
        let external = config.is_some_and(|config| config.external.set);
        full_name(
            self,
            network,
            config.and_then(|config| config.name.as_ref()),
            external,
        )
    }

    /// Whether a volume or network of the store, by its full name, is one
    /// that the file calls external. `down` leaves it, whoever made it.
    pub fn is_external(&self, volume: bool, full: &str) -> bool {
        if volume {
            self.volumes.iter().any(|(key, config)| {
                config.as_ref().is_some_and(|config| config.external.set)
                    && self.volume_name(key) == full
            })
        } else {
            self.networks.iter().any(|(key, config)| {
                config.as_ref().is_some_and(|config| config.external.set)
                    && self.network_name(key) == full
            })
        }
    }

    pub fn volume_name(&self, volume: &str) -> String {
        let config = self.volumes.get(volume).and_then(Option::as_ref);
        let external = config.is_some_and(|config| config.external.set);
        full_name(
            self,
            volume,
            config.and_then(|config| config.name.as_ref()),
            external,
        )
    }

    /// Checks what the file says beside its services.
    pub fn settle_resources(&mut self) -> Result<()> {
        for volume in self.volumes.keys() {
            ensure!(
                volume
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                    && volume
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
                "invalid Compose volume name {volume:?}"
            );
        }
        for (key, volume) in &mut self.volumes {
            if let Some(volume) = volume {
                volume.settle().with_context(|| format!("volume {key}"))?;
            }
        }
        for (key, network) in &mut self.networks {
            let place = || format!("Compose network {key}");
            validate_name(key).with_context(place)?;
            if let Some(network) = network {
                network.settle().with_context(place)?;
                if let Some(name) = &network.name {
                    validate_name(name).with_context(place)?;
                }
            }
        }
        for (kind, contents) in [
            (Kind::Secret, &mut self.secrets),
            (Kind::Config, &mut self.configs),
        ] {
            for (key, content) in contents {
                content
                    .settle(kind, key)
                    .with_context(|| format!("{} {key}", kind.name()))?;
            }
        }
        Ok(())
    }
}

/// Returns the store volume of a Compose volume, creating it and moving in
/// data from the legacy `volumes/<project>/<volume>` directory on first use.
fn project_volume(store: &Store, project: &Project, volume: &str) -> Result<String> {
    let project_name = project.name.as_deref().unwrap_or_default();
    let config = project.volumes.get(volume).and_then(Option::as_ref);
    let name = project.volume_name(volume);
    if config.is_some_and(|config| config.external.set) {
        return Ok(name);
    }
    let options = config.map(ProjectVolume::options).transpose()?;
    let options = options.unwrap_or_default();
    let own = config.map(|config| config.labels.clone());
    let labels = labels(project_name, "volume", volume, &own.unwrap_or_default());
    let _lock = store.lock()?;
    let (created, new) = store.ensure_volume(Some(&name), labels, options.clone())?;
    // A volume's options are fixed when it is created.
    ensure!(
        new || created.options == options,
        "volume {name} exists with other driver options; remove it (bocker compose down --volumes, or bocker volume rm {name}) to create it from the Compose file"
    );
    if !new {
        warn_of_others("volume", &name, &created.labels, project_name);
    }
    let legacy_root = store.root.join("volumes").join(project_name);
    let legacy = legacy_root.join(volume);
    if legacy.is_dir() && !legacy_root.join("volume.json").exists() {
        if std::fs::read_dir(&created.mountpoint)?.next().is_none() {
            for entry in std::fs::read_dir(&legacy)? {
                let entry = entry?;
                std::fs::rename(entry.path(), created.mountpoint.join(entry.file_name()))
                    .with_context(|| format!("migrate Compose volume {volume}"))?;
            }
        }
        std::fs::remove_dir_all(&legacy)?;
        // Leave the project directory if other legacy volumes remain.
        let _ = std::fs::remove_dir(&legacy_root);
    }
    Ok(name)
}

/// `down` only removes what has the project's label.
fn warn_of_others(kind: &str, name: &str, labels: &BTreeMap<String, String>, project: &str) {
    if labels.get("com.docker.compose.project").map(String::as_str) != Some(project) {
        eprintln!(
            "bocker: warning: {kind} {name} exists, but this project didn't create it. Set external: true to use it without this warning"
        );
    }
}

/// Creates the project's networks that `services` use, keeping existing ones.
/// What is external must exist, volumes too.
pub fn ensure_networks(
    store: &Store,
    project: &Project,
    name: &str,
    services: &[&str],
) -> Result<()> {
    let services = || services.iter().map(|service| &project.services[*service]);
    let mut volumes: Vec<_> = services()
        .flat_map(|service| service.volumes.iter().filter_map(Mount::volume))
        .collect();
    let mut networks: Vec<_> = services().flat_map(Service::network_names).collect();
    for used in [&mut volumes, &mut networks] {
        used.sort_unstable();
        used.dedup();
    }
    let _lock = store.lock()?;
    for volume in volumes {
        let config = project.volumes.get(volume).and_then(Option::as_ref);
        if config.is_some_and(|config| config.external.set) {
            let full = project.volume_name(volume);
            ensure!(
                store.volume(&full)?.is_some(),
                "external volume {full:?} not found"
            );
        } else if dry_run() {
            let full = project.volume_name(volume);
            if store.volume(&full)?.is_none() {
                say(format_args!("Volume {full} Created"));
            }
        }
    }
    let existing = store.networks()?;
    for network in networks {
        let full = project.network_name(network);
        let found = existing.iter().find(|network| network.name == full);
        let config = project.networks.get(network).and_then(Option::as_ref);
        if config.is_some_and(|config| config.external.set) {
            ensure!(found.is_some(), "external network {full:?} not found");
            continue;
        }
        if let Some(found) = found {
            warn_of_others("network", &full, &found.labels, name);
            continue;
        }
        if dry_run() {
            say(format_args!("Network {full} Created"));
            continue;
        }
        let mut new = match config {
            Some(config) => config.options()?,
            None => ProjectNetwork::default().options()?,
        };
        let own = config.map(|config| config.labels.clone());
        new.labels = labels(name, "network", network, &own.unwrap_or_default());
        store.create_network(&full, new)?;
        say(format_args!("Network {full} Created"));
    }
    Ok(())
}

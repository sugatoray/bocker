use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::{
    Agent, Body,
    http::Response,
    tls::{RootCerts, TlsConfig},
};
use url::{Host, Url};

use crate::{
    containers::platform,
    store::{Store, digest},
};

const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
const METADATA_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Default, clap::ValueEnum)]
pub enum PullPolicy {
    Always,
    #[default]
    Missing,
    Never,
}

pub fn ensure_image(store: &Store, image: &str, policy: PullPolicy, insecure: bool) -> Result<()> {
    let index = store.index()?;
    let local = index.resolve(image);
    // A bare content ID identifies local image data and has no registry name.
    if matches!(policy, PullPolicy::Never) || validate_digest(image).is_ok() {
        return local.map(|_| ());
    }
    if matches!(policy, PullPolicy::Always) || local.is_err() {
        let name = pull(store, image, insecure)?;
        eprintln!("Pulled {name}");
    }
    Ok(())
}

pub struct Reference {
    pub name: String,
    registry: String,
    repository: String,
    selector: String,
}

pub fn parse_tag(input: &str) -> Result<String> {
    ensure!(!input.contains('@'), "an image tag cannot contain a digest");
    Ok(Reference::parse(input)?.name)
}

impl Reference {
    pub fn parse(input: &str) -> Result<Self> {
        let (name, pin) = input
            .split_once('@')
            .map_or((input, None), |(name, pin)| (name, Some(pin)));
        let (prefix, rest) = name.split_once('/').unwrap_or(("", name));
        let qualified = prefix.contains('.') || prefix.contains(':') || prefix == "localhost";
        let (registry, repo) = if qualified {
            (prefix, rest)
        } else {
            ("docker.io", name)
        };
        let (repo, tag) = if let Some((repo, tag)) =
            repo.rsplit_once(':').filter(|(_, tag)| !tag.contains('/'))
        {
            (repo, Some(tag))
        } else {
            (repo, None)
        };
        ensure!(
            repo.split('/').all(|part| {
                !part.is_empty()
                    && part
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && part.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
                    })
            }),
            "invalid image repository {repo:?}"
        );
        let tag = tag.unwrap_or("latest");
        ensure!(
            !tag.is_empty()
                && tag.len() <= 128
                && tag.as_bytes()[0] != b'.'
                && tag.as_bytes()[0] != b'-'
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)),
            "invalid image tag"
        );
        if let Some(pin) = pin {
            validate_digest(pin)?;
        }
        let registry = if registry == "docker.io" || registry == "index.docker.io" {
            "registry-1.docker.io"
        } else {
            registry
        };
        registry_url(registry, false)?;
        let repo = if registry == "registry-1.docker.io" && !repo.contains('/') {
            format!("library/{repo}")
        } else {
            repo.to_owned()
        };
        let name = if pin.is_some() {
            input.to_owned()
        } else {
            let tagless = name
                .rsplit_once(':')
                .filter(|(_, suffix)| !suffix.contains('/'))
                .map_or(name, |(name, _)| name);
            format!("{tagless}:{tag}")
        };
        Ok(Self {
            name,
            registry: registry.to_owned(),
            repository: repo,
            selector: pin.unwrap_or(tag).to_owned(),
        })
    }
}

fn registry_url(registry: &str, insecure: bool) -> Result<Url> {
    let scheme = if insecure { "http" } else { "https" };
    let base = Url::parse(&format!("{scheme}://{registry}/")).context("invalid registry host")?;
    ensure!(
        base.host().is_some()
            && base.username().is_empty()
            && base.password().is_none()
            && base.path() == "/"
            && base.query().is_none()
            && base.fragment().is_none(),
        "invalid registry host"
    );
    Ok(base)
}

#[derive(Deserialize)]
struct Descriptor {
    digest: String,
    size: u64,
    platform: Option<Platform>,
}

#[derive(Deserialize)]
struct Platform {
    os: String,
    architecture: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    manifests: Option<Vec<Descriptor>>,
    config: Option<Descriptor>,
    layers: Option<Vec<Descriptor>>,
}

#[derive(Deserialize)]
struct Token {
    token: Option<String>,
    access_token: Option<String>,
}

struct Registry {
    agent: Agent,
    base: Url,
    repository: String,
    token: Option<String>,
}

fn validate_digest(value: &str) -> Result<()> {
    let valid = value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    });
    ensure!(valid, "expected a sha256 digest");
    Ok(())
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(host)) => host == "localhost",
        None => false,
    }
}

impl Registry {
    fn new(reference: &Reference, insecure: bool) -> Result<Self> {
        let base = registry_url(&reference.registry, insecure)?;
        ensure!(
            !insecure || is_loopback(&base),
            "plain HTTP is supported only for loopback registries"
        );
        let mut builder = Agent::config_builder()
            .http_status_as_error(false)
            .https_only(!insecure)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_body(Some(Duration::from_secs(900)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            );
        if is_loopback(&base) {
            builder = builder.proxy(None);
        }
        Ok(Self {
            agent: builder.build().into(),
            base,
            repository: reference.repository.clone(),
            token: None,
        })
    }

    fn get(&mut self, kind: &str, selector: &str) -> Result<Response<Body>> {
        let url = self
            .base
            .join(&format!("v2/{}/{kind}/{selector}", self.repository))?;
        let send = |token: Option<&str>| {
            let mut req = self.agent.get(url.as_str());
            if kind == "manifests" {
                req = req.header("Accept", ACCEPT);
            }
            if let Some(token) = token {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            req.call().context("registry request failed")
        };
        let mut response = send(self.token.as_deref())?;
        if response.status().as_u16() == 401 {
            let challenge = response
                .headers()
                .get("www-authenticate")
                .and_then(|value| value.to_str().ok())
                .context("registry requires authentication")?;
            let token = self.authenticate(challenge)?;
            response = send(Some(&token))?;
            self.token = Some(token);
        }
        ensure!(
            response.status().is_success(),
            "registry returned HTTP {} for {kind}/{selector}",
            response.status()
        );
        Ok(response)
    }

    fn authenticate(&self, challenge: &str) -> Result<String> {
        let (scheme, fields) = challenge
            .split_once(' ')
            .context("invalid registry authentication challenge")?;
        ensure!(
            scheme.eq_ignore_ascii_case("bearer"),
            "registry authentication scheme {scheme:?} is unsupported"
        );
        let mut quoted = fields.split('"');
        let mut realm = None;
        let mut service = None;
        let mut scope = None;
        while let (Some(key), Some(value)) = (quoted.next(), quoted.next()) {
            match key.trim_matches([',', ' ', '=']) {
                "realm" => realm = Some(value),
                "service" => service = Some(value),
                "scope" => scope = Some(value),
                _ => {}
            }
        }
        let mut url = Url::parse(realm.context("registry token challenge is missing its realm")?)?;
        ensure!(
            url.scheme() == "https" || (self.base.scheme() == "http" && is_loopback(&url)),
            "registry token endpoint must use HTTPS"
        );
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "invalid token endpoint"
        );
        if let Some(service) = service {
            url.query_pairs_mut().append_pair("service", service);
        }
        let fallback = format!("repository:{}:pull", self.repository);
        url.query_pairs_mut()
            .append_pair("scope", scope.unwrap_or(&fallback));
        let response = self
            .agent
            .get(url.as_str())
            .call()
            .context("registry token request failed")?;
        ensure!(
            response.status().is_success(),
            "registry token endpoint returned HTTP {}",
            response.status()
        );
        let token: Token = serde_json::from_slice(&metadata(response)?)?;
        token
            .token
            .or(token.access_token)
            .context("registry token response has no token")
    }
}

fn metadata(response: Response<Body>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(METADATA_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= METADATA_LIMIT,
        "registry metadata exceeds size limit"
    );
    Ok(bytes)
}

fn verify_bytes(data: &[u8], expected: &str) -> Result<()> {
    validate_digest(expected)?;
    ensure!(
        format!("sha256:{:x}", Sha256::digest(data)) == expected,
        "registry digest mismatch for {expected}"
    );
    Ok(())
}

pub fn pull(store: &Store, input: &str, insecure: bool) -> Result<String> {
    let reference = Reference::parse(input)?;
    let mut registry = Registry::new(&reference, insecure)?;
    let bytes = metadata(registry.get("manifests", &reference.selector)?)?;
    if reference.selector.starts_with("sha256:") {
        verify_bytes(&bytes, &reference.selector)?;
    }
    let mut manifest: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        manifest.schema_version == 2,
        "unsupported registry manifest schema"
    );
    if let Some(entries) = &manifest.manifests {
        let selected = entries
            .iter()
            .find(|entry| {
                entry
                    .platform
                    .as_ref()
                    .is_some_and(|p| p.os == "linux" && p.architecture == platform())
            })
            .with_context(|| format!("image has no linux/{} manifest", platform()))?;
        validate_digest(&selected.digest)?;
        let bytes = metadata(registry.get("manifests", &selected.digest)?)?;
        ensure!(
            bytes.len() as u64 == selected.size,
            "registry manifest size mismatch"
        );
        verify_bytes(&bytes, &selected.digest)?;
        manifest = serde_json::from_slice(&bytes)?;
    }
    ensure!(
        manifest.schema_version == 2,
        "unsupported registry manifest schema"
    );

    let descriptor = manifest
        .config
        .context("registry manifest has no image config")?;
    validate_digest(&descriptor.digest)?;
    let config = metadata(registry.get("blobs", &descriptor.digest)?)?;
    ensure!(
        config.len() as u64 == descriptor.size,
        "registry config size mismatch"
    );
    verify_bytes(&config, &descriptor.digest)?;
    let parsed: serde_json::Value = serde_json::from_slice(&config)?;
    ensure!(
        parsed["os"] == "linux" && parsed["architecture"] == platform(),
        "image is not linux/{}",
        platform()
    );

    let temp = tempfile::tempdir_in(&store.root)?;
    let mut paths = Vec::new();
    for (position, layer) in manifest
        .layers
        .context("registry manifest has no layers")?
        .iter()
        .enumerate()
    {
        validate_digest(&layer.digest)?;
        let path = temp.path().join(position.to_string());
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        let response = registry.get("blobs", &layer.digest)?;
        let written = io::copy(
            &mut response
                .into_body()
                .into_reader()
                .take(layer.size.saturating_add(1)),
            &mut file,
        )?;
        ensure!(
            written == layer.size,
            "registry layer size mismatch for {}",
            layer.digest
        );
        file.seek(SeekFrom::Start(0))?;
        ensure!(
            format!("sha256:{}", digest(file)?) == layer.digest,
            "registry layer digest mismatch for {}",
            layer.digest
        );
        paths.push(path);
    }
    store.install_image(Some(&reference.name), &config, &paths)?;
    Ok(reference.name)
}

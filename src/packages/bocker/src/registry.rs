use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::{
    Agent, AsSendBody, Body, ResponseExt,
    config::RedirectAuthHeaders,
    http::{HeaderValue, Method, Request, Response, StatusCode, header},
    tls::{RootCerts, TlsConfig},
};
use url::{Host, Position, Url};

use crate::{
    image::index::{StagedIndex, StagedPart, attests, digest_of, is_for},
    image::load::{self, Blob},
    image::platform::ImagePlatform,
    image::reference::{Reference, is_explicit_id, parse_tag, registry_url, validate_digest},
    registry::auth::{Credentials, authorization_header},
    store::{Index, ResolvedImage, StagedImage, Store, digest},
};

pub(crate) mod auth;
pub(crate) mod docker_config;
pub(crate) mod search;

const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
const METADATA_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Args)]
pub struct Login {
    #[arg(short, long)]
    username: String,
    #[arg(long)]
    password_stdin: bool,
    #[arg(long)]
    insecure_registry: bool,
    #[arg(default_value = "docker.io")]
    registry: String,
}

#[derive(Args)]
pub struct Push {
    /// Push all tags of an image to the repository
    #[arg(short, long)]
    all_tags: bool,
    #[arg(long)]
    insecure_registry: bool,
    /// Push only an image for this OS/ARCH[/VARIANT]
    #[arg(long)]
    platform: Option<String>,
    /// Print only the image's name
    #[arg(short, long)]
    quiet: bool,
    image: String,
}

#[derive(Clone, Copy, Default, clap::ValueEnum)]
pub enum PullPolicy {
    Always,
    #[default]
    Missing,
    Never,
}

/// Makes `image` available locally according to `policy`. With `platform`
/// (`OS/ARCH[/VARIANT]`), a local image for another platform counts as
/// missing, so the requested platform is pulled in its place. With `quiet`, a
/// pull isn't reported.
pub fn ensure_image(
    store: &Store,
    image: &str,
    policy: PullPolicy,
    insecure: bool,
    platform: Option<&str>,
    quiet: bool,
) -> Result<()> {
    let pulled = obtain_image(store, image, policy, insecure, platform)?;
    if let Some(name) = pulled.filter(|_| !quiet) {
        eprintln!("Pulled {name}");
    }
    Ok(())
}

/// [`ensure_image`] without a message. Returns the name of a pulled image.
pub fn obtain_image(
    store: &Store,
    image: &str,
    policy: PullPolicy,
    insecure: bool,
    platform: Option<&str>,
) -> Result<Option<String>> {
    needs_pull(store, image, policy, platform)?
        .then(|| pull(store, image, insecure, platform))
        .transpose()
}

/// Whether the policy asks for a pull of the image. Fails if it allows none
/// and the local image is missing or for another platform.
pub fn needs_pull(
    store: &Store,
    image: &str,
    policy: PullPolicy,
    platform: Option<&str>,
) -> Result<bool> {
    let requested = platform.map(ImagePlatform::parse).transpose()?;
    let index = store.index()?;
    let lookup = || index.lookup_for(image, requested.as_ref());
    let mismatch = |local: &crate::store::ResolvedImage| -> Result<Option<String>> {
        let Some(requested) = &requested else {
            return Ok(None);
        };
        let actual = ImagePlatform::from_config(&local.image.config)?;
        Ok((!actual.matches(requested)).then(|| {
            format!(
                "image with reference {image} was found but does not match the specified platform: wanted {requested}, actual: {actual}"
            )
        }))
    };
    if matches!(policy, PullPolicy::Never) {
        let local = lookup()?.with_context(|| format!("image {image} is not loaded"))?;
        return match mismatch(&local)? {
            Some(message) => bail!(message),
            None => Ok(false),
        };
    }
    if let Some(local) = lookup()? {
        let mismatch = mismatch(&local)?;
        if local.reference.is_none() {
            // An ID that resolves locally has no remote name to pull from.
            return match mismatch {
                Some(message) => bail!(message),
                None => Ok(false),
            };
        }
        if mismatch.is_none() && matches!(policy, PullPolicy::Missing) {
            return Ok(false);
        }
    } else {
        ensure!(!is_explicit_id(image), "image {image} is not loaded");
    }
    Ok(true)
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
    variant: Option<String>,
}

impl Platform {
    fn image_platform(&self) -> ImagePlatform<'_> {
        ImagePlatform::normalized(&self.os, &self.architecture, self.variant.as_deref())
    }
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
    scope: Option<String>,
    credentials: Option<Credentials>,
    /// Whether to look for a login elsewhere when `credentials` has none: in
    /// the credential store (`kept`), then in the Docker client configuration.
    /// Read only when a registry challenges.
    look_up: bool,
    kept: bool,
    found: std::cell::OnceCell<Option<Credentials>>,
    authorization: Option<HeaderValue>,
}

enum Payload<'a> {
    Empty,
    Bytes(&'a [u8], &'a str),
    File(&'a mut File),
}

pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(host)) => host == "localhost",
        None => false,
    }
}

/// The system's trusted certificates. For a registry on this computer also the
/// one that `bocker registry https` made, which the system needn't trust.
fn root_certs(base: &Url) -> RootCerts {
    let local = (base.scheme() == "https" && is_loopback(base))
        .then(crate::local_https::authority)
        .flatten();
    let Some(local) = local else {
        return RootCerts::PlatformVerifier;
    };
    let system = rustls_native_certs::load_native_certs().certs;
    let system = system
        .iter()
        .map(|certificate| ureq::tls::Certificate::from_der(certificate).to_owned());
    system.chain([local]).collect::<Vec<_>>().into()
}

fn endpoint(host: &str, insecure: bool) -> Result<Url> {
    let registry = match host {
        "docker.io" | "index.docker.io" => "registry-1.docker.io",
        registry => registry,
    };
    let base = registry_url(registry, insecure)?;
    ensure!(
        !insecure || is_loopback(&base),
        "plain HTTP is supported only for loopback registries"
    );
    Ok(base)
}

fn authority(base: &Url) -> &str {
    &base[Position::BeforeHost..Position::AfterPort]
}

fn send(agent: &Agent, request: Request<impl AsSendBody>) -> Result<Response<Body>> {
    let request = if request.method() == Method::GET || request.method() == Method::HEAD {
        request
    } else {
        agent
            .configure_request(request)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build()
    };
    agent.run(request).context("registry request failed")
}

impl Registry {
    fn new(store: &Store, reference: &Reference, insecure: bool, actions: &str) -> Result<Self> {
        let base = endpoint(&reference.registry, insecure)?;
        let repository = if base.host_str() == Some("registry-1.docker.io")
            && !reference.repository.contains('/')
        {
            format!("library/{}", reference.repository)
        } else {
            reference.repository.clone()
        };
        let scope = format!("repository:{repository}:{actions}");
        let mut registry = Self::connect(base);
        registry.repository = repository;
        registry.scope = Some(scope);
        registry.use_saved_login(store)?;
        Ok(registry)
    }

    fn use_saved_login(&mut self, store: &Store) -> Result<()> {
        self.look_up = true;
        match auth::find(store, &self.base.origin().ascii_serialization())? {
            auth::Saved::Nowhere => {}
            auth::Saved::Text(credentials) => self.credentials = Some(credentials),
            auth::Saved::Kept => self.kept = true,
        }
        Ok(())
    }

    /// Uses `credentials` in place of any saved login.
    fn use_credentials(&mut self, credentials: Credentials) {
        self.credentials = Some(credentials);
        self.look_up = false;
    }

    fn connect(base: Url) -> Self {
        let mut builder = Agent::config_builder()
            .http_status_as_error(false)
            .https_only(base.scheme() == "https")
            .redirect_auth_headers(RedirectAuthHeaders::Never)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_body(Some(Duration::from_secs(900)))
            .tls_config(TlsConfig::builder().root_certs(root_certs(&base)).build());
        if is_loopback(&base) {
            builder = builder.proxy(None);
        }
        Self {
            agent: builder.build().into(),
            base,
            repository: String::new(),
            scope: None,
            credentials: None,
            look_up: false,
            kept: false,
            found: std::cell::OnceCell::new(),
            authorization: None,
        }
    }

    /// Bocker's saved login, or else credentials from the Docker client
    /// configuration.
    fn credentials(&self) -> Result<Option<&Credentials>> {
        if self.credentials.is_some() {
            return Ok(self.credentials.as_ref());
        }
        if !self.look_up {
            return Ok(None);
        }
        if let Some(found) = self.found.get() {
            return Ok(found.as_ref());
        }
        let mut found = None;
        if self.kept {
            found = auth::load(&self.base.origin().ascii_serialization())?;
        }
        if found.is_none() {
            found = docker_config::credentials(authority(&self.base))?;
        }
        Ok(self.found.get_or_init(|| found).as_ref())
    }

    fn url(&self, path: &str) -> Result<Url> {
        Ok(self.base.join(&format!("v2/{}/{path}", self.repository))?)
    }

    fn request(
        &mut self,
        method: Method,
        url: &Url,
        accept: Option<&str>,
        mut payload: Payload<'_>,
    ) -> Result<Response<Body>> {
        let attempt = |payload: &mut Payload<'_>, authorization: Option<&HeaderValue>| {
            let mut builder = Request::builder().method(method.clone()).uri(url.as_str());
            if let Some(accept) = accept {
                builder = builder.header(header::ACCEPT, accept);
            }
            if let Some(authorization) = authorization {
                builder = builder.header(header::AUTHORIZATION, authorization.clone());
            }
            match payload {
                Payload::Empty => {
                    if method == Method::POST {
                        builder = builder.header(header::CONTENT_LENGTH, "0");
                    }
                    send(&self.agent, builder.body(())?)
                }
                Payload::Bytes(bytes, media_type) => send(
                    &self.agent,
                    builder
                        .header(header::CONTENT_TYPE, *media_type)
                        .body(*bytes)?,
                ),
                Payload::File(file) => {
                    // Replay a streamed blob from the start after a challenge.
                    file.seek(SeekFrom::Start(0))?;
                    send(
                        &self.agent,
                        builder
                            .header(header::CONTENT_TYPE, "application/octet-stream")
                            .body(&**file)?,
                    )
                }
            }
        };
        let response = attempt(&mut payload, self.authorization.as_ref())?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        // Redirected blob requests may land at storage backends. Only the
        // configured registry can challenge us for its saved credentials.
        let actual = Url::parse(&response.get_uri().to_string())?;
        ensure!(
            actual.origin() == self.base.origin(),
            "authentication challenge came from a different registry origin"
        );
        let authorization = self.authenticate(&response)?;
        drop(response);
        let response = attempt(&mut payload, Some(&authorization))?;
        self.authorization = Some(authorization);
        Ok(response)
    }

    fn get(&mut self, kind: &str, selector: &str) -> Result<Response<Body>> {
        let url = self.url(&format!("{kind}/{selector}"))?;
        let accept = (kind == "manifests").then_some(ACCEPT);
        let response = self.request(Method::GET, &url, accept, Payload::Empty)?;
        ensure!(
            response.status().is_success(),
            "registry returned HTTP {} for {kind}/{selector}",
            response.status()
        );
        Ok(response)
    }

    /// Reads a small blob or a manifest, and checks its size and digest.
    /// `what` names it in errors.
    fn checked(&mut self, kind: &str, what: &str, blob: &Descriptor) -> Result<Vec<u8>> {
        validate_digest(&blob.digest)?;
        let bytes = metadata(self.get(kind, &blob.digest)?)?;
        ensure!(
            bytes.len() as u64 == blob.size,
            "registry {what} size mismatch"
        );
        verify_bytes(&bytes, &blob.digest)?;
        Ok(bytes)
    }

    /// Publishes a manifest under a tag or its digest.
    fn publish(&mut self, selector: &str, bytes: &[u8], media_type: &str) -> Result<String> {
        let digest = digest_of(bytes);
        let url = self.url(&format!("manifests/{selector}"))?;
        let payload = Payload::Bytes(bytes, media_type);
        let response = self.request(Method::PUT, &url, None, payload)?;
        ensure!(
            response.status() == StatusCode::CREATED,
            "registry manifest publication returned HTTP {} for {selector}",
            response.status()
        );
        verify_response_digest(&response, &digest)?;
        Ok(digest)
    }

    /// Reads a list that can have several pages, until `page` returns false.
    /// Returns whether that, or the end, came before the limit of pages.
    /// `what` names the list in errors.
    fn list<T: serde::de::DeserializeOwned>(
        &mut self,
        what: &str,
        mut url: Url,
        mut page: impl FnMut(T) -> bool,
    ) -> Result<bool> {
        for _ in 0..LIST_PAGES {
            let response =
                self.request(Method::GET, &url, Some("application/json"), Payload::Empty)?;
            ensure!(
                response.status().is_success(),
                "registry {what} returned HTTP {}",
                response.status()
            );
            let next = next_link(&response);
            let content = serde_json::from_slice(&metadata(response)?)
                .with_context(|| format!("read registry {what}"))?;
            let more = page(content);
            let Some(next) = next.filter(|_| more) else {
                return Ok(true);
            };
            // A link can be relative to the page.
            let target = url.join(&next)?;
            ensure!(
                target.origin() == self.base.origin(),
                "registry {what} link points to a different origin"
            );
            url = target;
        }
        Ok(false)
    }

    fn authenticate(&self, response: &Response<Body>) -> Result<HeaderValue> {
        let challenges: Vec<_> = response
            .headers()
            .get_all(header::WWW_AUTHENTICATE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .filter_map(|value| value.split_once(' '))
            .collect();
        if let Some((_, fields)) = challenges
            .iter()
            .find(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        {
            return self.bearer_token(fields);
        }
        if challenges
            .iter()
            .any(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        {
            return self
                .credentials()?
                .context("registry requires credentials; run bocker login")?
                .basic_header();
        }
        bail!("registry requires an unsupported or missing authentication challenge")
    }

    fn bearer_token(&self, fields: &str) -> Result<HeaderValue> {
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
        if let Some(scope) = scope.or(self.scope.as_deref()) {
            url.query_pairs_mut().append_pair("scope", scope);
        }
        let mut request = self
            .agent
            .get(url.as_str())
            .config()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build();
        if let Some(credentials) = self.credentials()? {
            request = request.header(header::AUTHORIZATION, credentials.basic_header()?);
        }
        let response = request.call().context("registry token request failed")?;
        ensure!(
            response.status().is_success(),
            "registry token endpoint returned HTTP {}",
            response.status()
        );
        let token: Token = serde_json::from_slice(&metadata(response)?)?;
        let token = token
            .token
            .or(token.access_token)
            .context("registry token response has no token")?;
        authorization_header("Bearer", &token)
    }

    /// Uploads a blob unless the registry has it; returns whether it did.
    /// `uploading` gets the size before the upload starts.
    fn upload(
        &mut self,
        digest: &str,
        mut blob: Blob,
        uploading: &mut dyn FnMut(u64),
    ) -> Result<bool> {
        let url = self.url(&format!("blobs/{digest}"))?;
        let response = self.request(Method::HEAD, &url, None, Payload::Empty)?;
        match response.status() {
            StatusCode::OK => return verify_response_digest(&response, digest).map(|()| false),
            StatusCode::NOT_FOUND => {}
            status => bail!("registry blob lookup returned HTTP {status} for {digest}"),
        }
        drop(response);

        let url = self.url("blobs/uploads/")?;
        let response = self.request(Method::POST, &url, None, Payload::Empty)?;
        ensure!(
            response.status() == StatusCode::ACCEPTED,
            "registry upload setup returned HTTP {} for {digest}",
            response.status()
        );
        let location = response
            .headers()
            .get(header::LOCATION)
            .context("registry upload response is missing Location")?
            .to_str()?;
        let mut upload = url
            .join(location)
            .context("invalid registry upload location")?;
        ensure!(
            upload.origin() == self.base.origin()
                && upload.username().is_empty()
                && upload.password().is_none()
                && upload.fragment().is_none(),
            "registry upload location must use the same origin"
        );
        drop(response);
        upload.query_pairs_mut().append_pair("digest", digest);
        uploading(match &blob {
            Blob::Bytes(bytes) => bytes.len() as u64,
            Blob::File { file, .. } => file.metadata().map(|m| m.len()).unwrap_or(0),
        });
        let payload = match &mut blob {
            Blob::Bytes(bytes) => Payload::Bytes(bytes, "application/octet-stream"),
            Blob::File { file, .. } => Payload::File(file),
        };
        let response = self.request(Method::PUT, &upload, None, payload)?;
        ensure!(
            response.status() == StatusCode::CREATED,
            "registry blob upload returned HTTP {} for {digest}",
            response.status()
        );
        verify_response_digest(&response, digest).map(|()| true)
    }
}

fn verify_response_digest(response: &Response<Body>, expected: &str) -> Result<()> {
    if let Some(header) = response.headers().get("docker-content-digest") {
        ensure!(
            header.to_str()? == expected,
            "registry response digest does not match {expected}"
        );
    }
    Ok(())
}

/// One repository found by `search`.
#[derive(Deserialize)]
pub struct Found {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub star_count: u64,
    #[serde(default)]
    pub is_official: bool,
    #[serde(default)]
    pub is_automated: bool,
}

#[derive(Deserialize)]
struct SearchResponse {
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct TagList {
    /// Some registries send null for a repository without tags.
    tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Catalog {
    #[serde(default)]
    repositories: Vec<String>,
}

const DOCKER_HUB_INDEX: &str = "https://index.docker.io/";
const LIST_PAGE: usize = 100;
const LIST_PAGES: usize = 100;

/// Searches a registry's v1 search API, or Docker Hub when `host` is `None`.
/// Registries without that API are searched through their repository
/// catalog, matching names that contain `query`.
pub fn search(
    store: &Store,
    host: Option<&str>,
    insecure: bool,
    query: &str,
    limit: u32,
) -> Result<Vec<Found>> {
    let base = match host {
        Some(host) => endpoint(host, insecure)?,
        None => Url::parse(DOCKER_HUB_INDEX)?,
    };
    let mut registry = Registry::connect(base.clone());
    registry.use_saved_login(store)?;
    let mut url = base.join("v1/search")?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("n", &limit.to_string());
    let response = registry.request(Method::GET, &url, Some("application/json"), Payload::Empty)?;
    if response.status() == StatusCode::NOT_FOUND && host.is_some() {
        drop(response);
        return search_catalog(&mut registry, query, limit as usize);
    }
    ensure!(
        response.status().is_success(),
        "registry search returned HTTP {}",
        response.status()
    );
    let found: SearchResponse =
        serde_json::from_slice(&metadata(response)?).context("read registry search results")?;
    Ok(found.results)
}

fn search_catalog(registry: &mut Registry, query: &str, limit: usize) -> Result<Vec<Found>> {
    registry.scope = Some("registry:catalog:*".to_owned());
    let prefix = authority(&registry.base).to_owned();
    let needle = query.to_ascii_lowercase();
    let url = registry.base.join(&format!("v2/_catalog?n={LIST_PAGE}"))?;
    let mut found = Vec::new();
    registry.list("catalog", url, |catalog: Catalog| {
        found.extend(
            catalog
                .repositories
                .into_iter()
                .filter(|name| name.to_ascii_lowercase().contains(&needle))
                .map(|name| Found {
                    name: format!("{prefix}/{name}"),
                    description: String::new(),
                    star_count: 0,
                    is_official: false,
                    is_automated: false,
                }),
        );
        found.len() < limit
    })?;
    found.truncate(limit);
    Ok(found)
}

/// The tags that a registry has for a repository.
fn remote_tags(store: &Store, reference: &Reference, insecure: bool) -> Result<Vec<String>> {
    let mut registry = Registry::new(store, reference, insecure, "pull")?;
    let url = registry.url(&format!("tags/list?n={LIST_PAGE}"))?;
    let mut tags = Vec::new();
    let complete = registry.list("tag list", url, |page: TagList| {
        tags.extend(page.tags.unwrap_or_default());
        true
    })?;
    ensure!(complete, "the registry has too many tags to read them all");
    Ok(tags)
}

/// The local tags of a repository, in order.
pub fn local_tags(index: &Index, repository: &Reference) -> Vec<String> {
    let tags = index.tags.keys().filter_map(|key| {
        let tag = Reference::parse(key).ok()?;
        (tag.registry == repository.registry
            && tag.repository == repository.repository
            && !tag.name.contains('@'))
        .then_some(tag.selector)
    });
    // Older stores can have two spellings of one tag.
    tags.collect::<BTreeSet<_>>().into_iter().collect()
}

/// Reads a name for `--all-tags`, which can't have a tag or a digest.
fn whole_repository(name: &str) -> Result<Reference> {
    let last = name.rsplit('/').next().unwrap_or(name);
    ensure!(
        !last.contains([':', '@']),
        "tag can't be used with --all-tags/-a"
    );
    Reference::parse(name)
}

/// Reads the target of a `Link: <...>; rel="next"` pagination header.
fn next_link(response: &Response<Body>) -> Option<String> {
    response
        .headers()
        .get_all(header::LINK)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find(|link| link.contains("rel=\"next\""))
        .and_then(|link| {
            let start = link.find('<')? + 1;
            let end = link.find('>')?;
            Some(link[start..end].to_owned())
        })
}

pub fn login(store: &Store, options: Login) -> Result<String> {
    let base = endpoint(&options.registry, options.insecure_registry)?;
    ensure!(
        options.password_stdin,
        "supply the password with --password-stdin"
    );
    ensure!(
        !options.username.trim().is_empty()
            && !options.username.contains(':')
            && !options.username.contains(['\r', '\n']),
        "invalid registry username"
    );
    let mut password = String::new();
    io::stdin().read_to_string(&mut password)?;
    if password.ends_with('\n') {
        password.pop();
        if password.ends_with('\r') {
            password.pop();
        }
    }
    ensure!(!password.is_empty(), "registry password is empty");
    let credentials = Credentials {
        username: options.username,
        password,
    };
    drop(base);
    let (origin, name) = try_login(&options.registry, options.insecure_registry, &credentials)?;
    auth::set(store, origin, credentials)?;
    Ok(name)
}

/// A registry refused a login.
#[derive(Debug)]
pub struct LoginRefused {
    pub status: u16,
    pub url: String,
}

impl std::fmt::Display for LoginRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = StatusCode::from_u16(self.status)
            .ok()
            .and_then(|status| status.canonical_reason())
            .unwrap_or("");
        write!(
            f,
            "login attempt to {} failed with status: {} {reason}",
            self.url, self.status
        )
    }
}

impl std::error::Error for LoginRefused {}

/// Checks a login against a registry's `/v2/` without saving it. Returns
/// the registry's origin (where `bocker login` saves logins) and its name.
/// A refusal is a [`LoginRefused`] error.
pub fn try_login(
    registry: &str,
    insecure: bool,
    credentials: &Credentials,
) -> Result<(String, String)> {
    let base = endpoint(registry, insecure)?;
    let name = authority(&base).to_owned();
    let origin = base.origin().ascii_serialization();
    let ping = base.join("v2/")?;
    let mut client = Registry::connect(base);
    client.credentials = Some(credentials.clone());
    let response = client.request(Method::GET, &ping, None, Payload::Empty)?;
    if !response.status().is_success() {
        return Err(LoginRefused {
            status: response.status().as_u16(),
            url: ping.to_string(),
        }
        .into());
    }
    Ok((origin, name))
}

pub fn logout(store: &Store, registry: &str) -> Result<String> {
    let base = endpoint(registry, false)?;
    let mut origins = vec![base.origin().ascii_serialization()];
    if is_loopback(&base) {
        origins.push(endpoint(registry, true)?.origin().ascii_serialization());
    }
    auth::remove(store, &origins)?;
    Ok(authority(&base).to_owned())
}

pub fn push(store: &Store, options: &Push) -> Result<()> {
    let platform = options.platform.as_deref();
    let platform = platform.map(ImagePlatform::parse).transpose()?;
    let (images, name) = if options.all_tags {
        let repository = whole_repository(&options.image)?;
        let tags = local_tags(&store.index()?, &repository);
        let name = repository.repository_name();
        ensure!(
            !tags.is_empty(),
            "an image does not exist locally with the tag: {name}"
        );
        let images = tags.iter().map(|tag| format!("{name}:{tag}")).collect();
        (images, repository.canonical_repository())
    } else {
        let image = parse_tag(&options.image)?;
        let name = Reference::parse(&image)?.canonical();
        (vec![image], name)
    };
    if platform.is_some() {
        println!("{ONE_PLATFORM}");
    }
    let mut partial = Vec::new();
    for image in images {
        let pushed = push_image_with(
            store,
            &image,
            platform.as_ref(),
            options.insecure_registry,
            None,
            &mut |_| {},
        )?;
        if !options.quiet {
            println!("Pushed {} ({})", pushed.name, pushed.digest);
        }
        partial.extend(pushed.instead_of.map(|index| (index, pushed.digest)));
    }
    if options.quiet {
        println!("{name}");
    }
    for (index, manifest) in partial {
        println!(
            "\n Info -> Not all multiplatform-content is present and only the available single-platform image was pushed\n         {index} -> {manifest}"
        );
    }
    Ok(())
}

/// What `push --platform` says first, as Docker does.
const ONE_PLATFORM: &str = "
 Info -> Using --platform pushes only the specified platform manifest of a multi-platform image index.
         Other components, like attestations, will not be included.
         To push the complete multi-platform image, remove the --platform flag.
";

/// Progress of a push, for callers that show it.
pub enum PushEvent<'a> {
    /// The image's layers, in order.
    Layers(&'a [String]),
    /// The registry already has this layer.
    Exists(&'a str),
    /// A layer is being uploaded: its size.
    Uploading(&'a str, u64),
    /// A layer finished uploading.
    Pushed(&'a str),
}

/// What a push published.
pub struct Pushed {
    pub name: String,
    pub digest: String,
    /// The manifest's size in bytes.
    pub size: u64,
    /// The index that the image has, if only the manifest of one platform was
    /// published because others are missing.
    pub instead_of: Option<String>,
}

/// What to publish for an image.
struct Publication {
    /// The blobs, which go first.
    blobs: BTreeMap<String, Blob>,
    /// The manifests of a whole index by their digests, with media types.
    parts: Vec<(String, Vec<u8>, String)>,
    /// What the tag names, and its media type.
    manifest: (Vec<u8>, String),
    /// The layers of the images, in order.
    layers: Vec<String>,
    instead_of: Option<String>,
}

/// The digests of the layers that a manifest names.
fn layer_digests(manifest: &[u8]) -> Result<Vec<String>> {
    let manifest: serde_json::Value = serde_json::from_slice(manifest)?;
    Ok(manifest["layers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|layer| layer["digest"].as_str().map(str::to_owned))
        .collect())
}

/// Collects what to publish: the whole index if all of it is in the store, or
/// else the manifest of one image.
fn publication(
    store: &Store,
    index: &Index,
    found: &ResolvedImage<'_>,
    name: &str,
    platform: Option<&ImagePlatform<'_>>,
) -> Result<Publication> {
    let mut blobs = BTreeMap::new();
    let Some((digest, whole)) = index.whole(found) else {
        if let Some(platform) = platform {
            let wanted = std::slice::from_ref(platform);
            ImagePlatform::require(&found.image.config, name, wanted)?;
        }
        let (manifest, _) = load::prepare_manifest(store, found.image, &mut blobs)?;
        return Ok(Publication {
            blobs,
            parts: Vec::new(),
            layers: layer_digests(&manifest)?,
            manifest: (manifest, load::MANIFEST.to_owned()),
            instead_of: None,
        });
    };
    if platform.is_none() && whole.is_complete() {
        let (mut parts, mut layers) = (Vec::new(), Vec::new());
        for part in &whole.parts {
            let manifest = load::prepare_part(store, index, part, &mut blobs)?;
            if part.image.is_some() {
                layers.extend(layer_digests(&manifest)?);
            }
            let media_type = part.media_type().to_owned();
            parts.push((part.digest().to_owned(), manifest, media_type));
        }
        let mut seen = BTreeSet::new();
        layers.retain(|layer| seen.insert(layer.clone()));
        return Ok(Publication {
            blobs,
            parts,
            layers,
            manifest: (store.read_blob(digest)?, whole.media_type.clone()),
            instead_of: None,
        });
    }
    let image = match platform {
        None => Some(found.image),
        Some(platform) => index
            .images_of(whole)
            .into_iter()
            .find(|image| is_for(image, platform)),
    };
    let part = image
        .and_then(|image| whole.parts.iter().find(|part| part.is(&image.id)))
        .with_context(|| ImagePlatform::missing(name, platform).to_string())?;
    let manifest = load::prepare_part(store, index, part, &mut blobs)?;
    Ok(Publication {
        blobs,
        parts: Vec::new(),
        layers: layer_digests(&manifest)?,
        manifest: (manifest, part.media_type().to_owned()),
        instead_of: platform.is_none().then(|| digest.to_owned()),
    })
}

/// Pushes a tagged local image, which must be for `platform` if that is given.
/// `credentials`, when given, replace saved logins (as a Docker client's own
/// login does).
pub fn push_image_with(
    store: &Store,
    image: &str,
    platform: Option<&ImagePlatform<'_>>,
    insecure: bool,
    credentials: Option<Credentials>,
    progress: &mut dyn FnMut(PushEvent<'_>),
) -> Result<Pushed> {
    let target = parse_tag(image)?;
    let reference = Reference::parse(&target)?;
    let mut registry = Registry::new(store, &reference, insecure, "pull,push")?;
    if let Some(credentials) = credentials {
        registry.use_credentials(credentials);
    }
    let (publication, id) = {
        let _lock = store.lock()?;
        let index = store.index()?;
        let found = index.resolve_reference(&target)?;
        ensure!(
            found.reference.is_some(),
            "push requires a tagged local image"
        );
        let publication = publication(store, &index, &found, image, platform)?;
        (publication, found.image.id.clone())
    };
    let Publication {
        mut blobs,
        parts,
        layers,
        manifest: (manifest, media_type),
        instead_of,
    } = publication;

    // The open layer files keep the local image snapshot readable after releasing
    // the store lock, even if another process removes the tag during the push.
    progress(PushEvent::Layers(&layers));
    // The config first, then the layers in order, as Docker reports them.
    let rest: Vec<String> = blobs
        .keys()
        .filter(|digest| !layers.contains(digest))
        .cloned()
        .collect();
    for digest in rest {
        let blob = blobs.remove(&digest).context("missing blob")?;
        registry.upload(&digest, blob, &mut |_| {})?;
    }
    for digest in &layers {
        let Some(blob) = blobs.remove(digest) else {
            continue;
        };
        let uploaded = registry.upload(digest, blob, &mut |size| {
            progress(PushEvent::Uploading(digest, size))
        })?;
        progress(if uploaded {
            PushEvent::Pushed(digest)
        } else {
            PushEvent::Exists(digest)
        });
    }
    for (digest, manifest, media_type) in &parts {
        registry.publish(digest, manifest, media_type)?;
    }
    let digest = registry
        .publish(&reference.selector, &manifest, &media_type)
        .with_context(|| format!("push {target}"))?;
    store.add_digest(&id, reference.repository_name(), &digest)?;
    Ok(Pushed {
        name: target,
        digest,
        size: manifest.len() as u64,
        instead_of,
    })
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

/// Pulls an image, selecting `platform` (`OS/ARCH[/VARIANT]`) from an image
/// index, or the host platform when none is given.
/// What a pull installed.
pub struct Pulled {
    /// The reference as Docker names it, e.g. `alpine:latest`.
    pub name: String,
    /// The digest of what the reference named: a manifest or a list.
    pub digest: String,
    /// The image's ID.
    pub id: String,
}

/// Pulls every tag of a repository, calls `pulled` with the name of each, and
/// returns the repository's full name. Stops at the first failure, as Docker
/// does.
pub fn pull_all(
    store: &Store,
    input: &str,
    insecure: bool,
    platform: Option<&str>,
    pulled: impl Fn(&str),
) -> Result<String> {
    let repository = whole_repository(input)?;
    platform.map(ImagePlatform::parse).transpose()?;
    let name = repository.repository_name();
    let tags = remote_tags(store, &repository, insecure)?;
    ensure!(!tags.is_empty(), "the registry has no tags of {name}");
    for tag in tags {
        pulled(&pull(store, &format!("{name}:{tag}"), insecure, platform)?);
    }
    Ok(repository.canonical_repository())
}

pub fn pull(store: &Store, input: &str, insecure: bool, platform: Option<&str>) -> Result<String> {
    Ok(pull_image(store, input, insecure, platform)?.name)
}

/// Progress of a pull, for clients that show it.
pub enum PullEvent<'a> {
    /// The manifest is resolved; these layers follow, by digest.
    Layers(&'a [String]),
    /// Bytes of a layer received so far, of its size.
    Downloading {
        layer: &'a str,
        current: u64,
        total: u64,
    },
    /// A layer arrived and matched its digest.
    Downloaded(&'a str),
}

/// How the bytes of a layer are counted between progress reports.
const PROGRESS_STEP: u64 = 512 * 1024;

pub fn pull_image(
    store: &Store,
    input: &str,
    insecure: bool,
    platform: Option<&str>,
) -> Result<Pulled> {
    pull_image_with(store, input, insecure, platform, None, &mut |_| {})
}

/// Pulls with the given credentials in place of saved logins, reporting
/// progress as it goes.
pub fn pull_image_with(
    store: &Store,
    input: &str,
    insecure: bool,
    platform: Option<&str>,
    credentials: Option<Credentials>,
    progress: &mut dyn FnMut(PullEvent<'_>),
) -> Result<Pulled> {
    let requested = platform
        .map(ImagePlatform::parse)
        .transpose()?
        .unwrap_or_else(ImagePlatform::host);
    let reference = Reference::parse(input)?;
    let mut registry = Registry::new(store, &reference, insecure, "pull")?;
    if let Some(credentials) = credentials {
        registry.use_credentials(credentials);
    }
    let response = registry.get("manifests", &reference.selector)?;
    let served = served_type(&response);
    let named = metadata(response)?;
    if reference.selector.starts_with("sha256:") {
        verify_bytes(&named, &reference.selector)?;
    }
    // What the reference named: an image manifest or a platform list.
    let named_digest = digest_of(&named);
    let mut manifest: Manifest = serde_json::from_slice(&named)?;
    ensure!(
        manifest.schema_version == 2,
        "unsupported registry manifest schema"
    );
    let mut part = None;
    if let Some(entries) = &manifest.manifests {
        let selected = entries
            .iter()
            .find(|entry| {
                entry
                    .platform
                    .as_ref()
                    .is_some_and(|p| p.image_platform().matches(&requested))
            })
            .with_context(|| format!("image has no {requested} manifest"))?;
        let bytes = registry.checked("manifests", "manifest", selected)?;
        let digest = selected.digest.clone();
        manifest = serde_json::from_slice(&bytes)?;
        part = Some((digest, bytes));
    }
    ensure!(
        manifest.schema_version == 2,
        "unsupported registry manifest schema"
    );

    let descriptor = manifest
        .config
        .context("registry manifest has no image config")?;
    let config = registry.checked("blobs", "config", &descriptor)?;
    let parsed: serde_json::Value = serde_json::from_slice(&config)?;
    ensure!(
        ImagePlatform::from_config(&parsed)?.matches(&requested),
        "image is not {requested}"
    );

    let temp = tempfile::tempdir_in(&store.root)?;
    let mut paths = Vec::new();
    let layers = manifest.layers.context("registry manifest has no layers")?;
    let digests: Vec<String> = layers.iter().map(|layer| layer.digest.clone()).collect();
    progress(PullEvent::Layers(&digests));
    for (position, layer) in layers.iter().enumerate() {
        validate_digest(&layer.digest)?;
        let path = temp.path().join(position.to_string());
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        let response = registry.get("blobs", &layer.digest)?;
        let mut reader = response
            .into_body()
            .into_reader()
            .take(layer.size.saturating_add(1));
        let mut written = 0;
        let mut reported = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            io::Write::write_all(&mut file, &buffer[..count])?;
            written += count as u64;
            if written - reported >= PROGRESS_STEP || written >= layer.size {
                reported = written;
                progress(PullEvent::Downloading {
                    layer: &layer.digest,
                    current: written,
                    total: layer.size,
                });
            }
        }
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
        progress(PullEvent::Downloaded(&layer.digest));
        paths.push(path);
    }
    let id = if let Some((digest, manifest)) = part {
        let image = StagedImage::new(config, paths, Vec::new(), true)?;
        let id = image.id.clone();
        let mut parts = attestations(&mut registry, &named, &digest)?;
        parts.extend(older_part(
            store,
            &mut registry,
            &reference,
            &named,
            &digest,
        )?);
        parts.push(StagedPart {
            digest,
            image: Some(id.clone()),
            blobs: vec![manifest],
        });
        let index = StagedIndex {
            media_type: media_type(&serde_json::from_slice(&named)?, served, load::INDEX),
            bytes: named,
            tags: vec![reference.name.clone()],
            parts,
            fallback: id.clone(),
        };
        store.register_images(vec![image], vec![index])?;
        id
    } else {
        store.install_image(Some(&reference.name), &config, &paths)?
    };
    store.add_digest(&id, reference.repository_name(), &named_digest)?;
    store.image_added("pull", &id, &reference.name);
    Ok(Pulled {
        name: reference.name,
        digest: named_digest,
        id,
    })
}

/// The entries of an index, with all that it says about them.
pub fn index_entries(index: &[u8]) -> Result<Vec<serde_json::Value>> {
    let mut index: serde_json::Value = serde_json::from_slice(index)?;
    Ok(serde_json::from_value(index["manifests"].take())?)
}

/// Fetches what an index says about one of its manifests. An image works
/// without that, so what can't be read is left out.
fn attestations(registry: &mut Registry, index: &[u8], subject: &str) -> Result<Vec<StagedPart>> {
    let mut found = Vec::new();
    for entry in index_entries(index)? {
        if attests(&entry) == Some(subject) {
            found.extend(attestation(registry, serde_json::from_value(entry)?).ok());
        }
    }
    Ok(found)
}

fn attestation(registry: &mut Registry, entry: Descriptor) -> Result<StagedPart> {
    let bytes = registry.checked("manifests", "attestation", &entry)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    let mut blobs = vec![bytes];
    for blob in manifest
        .config
        .iter()
        .chain(manifest.layers.iter().flatten())
    {
        ensure!(blob.size <= load::RAW_LIMIT, "the attestation is too large");
        blobs.push(registry.checked("blobs", "attestation", blob)?);
    }
    Ok(StagedPart {
        digest: entry.digest,
        image: None,
        blobs,
    })
}

/// The image of an older store that came from the same index for another
/// platform than `pulled`. Older versions kept the image, but not the index.
fn older_part(
    store: &Store,
    registry: &mut Registry,
    reference: &Reference,
    index: &[u8],
    pulled: &str,
) -> Result<Option<StagedPart>> {
    let local = store.index()?;
    let Some(found) = local.lookup(&reference.name)? else {
        return Ok(None);
    };
    let source = format!("{}@{}", reference.repository_name(), digest_of(index));
    if local.whole(&found).is_some()
        || !local
            .repo_digests(&found.image.id)
            .contains(&source.as_str())
    {
        return Ok(None);
    }
    for entry in index_entries(index)? {
        let entry: Descriptor = serde_json::from_value(entry)?;
        let platform = entry.platform.as_ref().map(Platform::image_platform);
        if entry.digest == pulled
            || !platform.is_some_and(|platform| is_for(found.image, &platform))
        {
            continue;
        }
        let bytes = registry.checked("manifests", "manifest", &entry)?;
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        let own_layers = found.image.layers.iter().map(|hex| format!("sha256:{hex}"));
        if manifest
            .config
            .is_some_and(|config| config.digest == found.image.id)
            && layer_digests(&bytes)?.into_iter().eq(own_layers)
        {
            return Ok(Some(StagedPart {
                digest: entry.digest,
                image: Some(found.image.id.clone()),
                blobs: vec![bytes],
            }));
        }
    }
    Ok(None)
}

/// The media type that a registry gives a manifest in the response.
fn served_type(response: &Response<Body>) -> Option<String> {
    let value = response
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?;
    let value = value.split(';').next().unwrap_or(value).trim();
    Some(value.to_owned())
}

/// The media type of a manifest: its own, or else the one it was served with.
fn media_type(manifest: &serde_json::Value, served: Option<String>, default: &str) -> String {
    manifest["mediaType"]
        .as_str()
        .map(str::to_owned)
        .or(served.filter(|value| value.contains("vnd.")))
        .unwrap_or_else(|| default.to_owned())
}

/// A manifest as a registry serves it.
pub struct RemoteManifest {
    pub bytes: Vec<u8>,
    pub media_type: String,
    pub digest: String,
    /// The platform recorded in an image manifest's config, in the shape of
    /// an image index descriptor's `platform`. None for an image index.
    pub platform: Option<serde_json::Value>,
}

/// Fetches the manifest `input` names. With `with_platform`, also reads the
/// image config to report the manifest's platform.
pub fn fetch_manifest(
    store: &Store,
    input: &str,
    insecure: bool,
    with_platform: bool,
) -> Result<RemoteManifest> {
    let reference = Reference::parse(input)?;
    let mut registry = Registry::new(store, &reference, insecure, "pull")?;
    let response = registry.get("manifests", &reference.selector)?;
    let served = served_type(&response);
    let bytes = metadata(response)?;
    if reference.selector.starts_with("sha256:") {
        verify_bytes(&bytes, &reference.selector)?;
    }
    let parsed: serde_json::Value = serde_json::from_slice(&bytes)?;
    let manifest: Manifest = serde_json::from_value(parsed.clone())?;
    ensure!(
        manifest.schema_version == 2,
        "unsupported registry manifest schema"
    );
    let default = if manifest.manifests.is_some() {
        load::INDEX
    } else {
        load::MANIFEST
    };
    let media_type = media_type(&parsed, served, default);
    let mut platform = None;
    if with_platform && manifest.manifests.is_none() {
        let descriptor = manifest
            .config
            .context("registry manifest has no image config")?;
        let config = registry.checked("blobs", "config", &descriptor)?;
        let config: serde_json::Value = serde_json::from_slice(&config)?;
        let found = ImagePlatform::from_config(&config)?;
        let mut value = serde_json::json!({"architecture": found.architecture, "os": found.os});
        if let Some(variant) = found.variant {
            value["variant"] = variant.into();
        }
        if let Some(version) = config["os.version"].as_str().filter(|v| !v.is_empty()) {
            value["os.version"] = version.into();
        }
        platform = Some(value);
    }
    let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
    Ok(RemoteManifest {
        bytes,
        media_type,
        digest,
        platform,
    })
}

/// Publishes an image index or manifest list under the tag `target` names and
/// returns its digest.
pub fn publish_manifest(
    store: &Store,
    target: &str,
    bytes: &[u8],
    media_type: &str,
    insecure: bool,
) -> Result<String> {
    let reference = Reference::parse(target)?;
    let mut registry = Registry::new(store, &reference, insecure, "pull,push")?;
    registry.publish(&reference.selector, bytes, media_type)
}

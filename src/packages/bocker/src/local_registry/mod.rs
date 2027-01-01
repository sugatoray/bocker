mod auth;
mod dashboard;
mod data;
mod front;

use std::{
    fs::{self, DirBuilder},
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    thread,
};

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, ResponseBox, Server, SslConfig, StatusCode};

use crate::{
    image::reference::{valid_repository, valid_tag, validate_digest},
    local_https,
    store::Store,
};
use auth::{Access, Role};
use data::Data;

const MANIFEST_LIMIT: u64 = 16 * 1024 * 1024;
const CHALLENGE: &str = "Basic realm=\"Bocker Registry\", charset=\"UTF-8\"";
type ApiResult<T> = std::result::Result<T, Failure>;

#[derive(Subcommand)]
pub enum Action {
    /// Start the local registry in the foreground
    Serve {
        /// Registry port
        #[arg(long, env = "BOCKER_REGISTRY_PORT", default_value_t = 5000)]
        port: u16,
        /// IP address to bind. Non-loopback addresses require TLS
        #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
        listen: IpAddr,
        /// PEM certificate chain with the server certificate first
        #[arg(long, requires = "tls_key")]
        tls_cert: Option<PathBuf>,
        /// PEM private key for the server certificate
        #[arg(long, requires = "tls_cert")]
        tls_key: Option<PathBuf>,
        /// Serve over HTTPS, with the certificate of `registry https setup`
        #[arg(long, conflicts_with = "tls_cert")]
        https: bool,
    },
    /// Manage this computer's certificate for a local registry over HTTPS
    Https {
        #[command(subcommand)]
        command: local_https::Action,
    },
    /// Reclaim unreferenced registry content while the registry is stopped
    Gc {
        /// Report reclaimable blobs and bytes without deleting them
        #[arg(long)]
        dry_run: bool,
    },
    /// Manage local registry accounts
    User {
        #[command(subcommand)]
        command: UserAction,
    },
}

#[derive(Subcommand)]
pub enum UserAction {
    /// Add a user or replace their password
    Add {
        username: String,
        #[arg(long)]
        password_stdin: bool,
    },
    /// Replace the password of an existing user
    Password {
        username: String,
        #[arg(long)]
        password_stdin: bool,
    },
    /// Grant a role for one repository
    Grant {
        username: String,
        repository: String,
        #[arg(long, value_enum)]
        role: Role,
    },
    /// Remove a user's role for one repository
    Revoke {
        username: String,
        repository: String,
    },
}

pub fn run(store: &Store, command: Action) -> Result<()> {
    let root = store.root.join("registry");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)?;
    match command {
        Action::Https { command } => local_https::run(&command),
        Action::User { command } => match command {
            UserAction::Add {
                username,
                password_stdin,
            } => auth::set_password(store, &root, username, password_stdin, false),
            UserAction::Password {
                username,
                password_stdin,
            } => auth::set_password(store, &root, username, password_stdin, true),
            UserAction::Grant {
                username,
                repository,
                role,
            } => auth::change_grant(store, &root, username, repository, Some(role)),
            UserAction::Revoke {
                username,
                repository,
            } => auth::change_grant(store, &root, username, repository, None),
        },
        Action::Serve {
            port,
            listen,
            tls_cert,
            tls_key,
            https,
        } => {
            ensure!(
                !https || listen.is_loopback(),
                "--https is for this computer only; to share the registry, use --tls-cert and --tls-key"
            );
            let tls = match tls_cert.zip(tls_key) {
                Some((cert, key)) => Some(SslConfig {
                    certificate: fs::read(&cert)
                        .with_context(|| format!("read TLS certificate {}", cert.display()))?,
                    private_key: fs::read(&key)
                        .with_context(|| format!("read TLS private key {}", key.display()))?,
                }),
                None if https => {
                    let local = local_https::load()?;
                    Some(SslConfig {
                        certificate: local.certificate.into_bytes(),
                        private_key: local.key.into_bytes(),
                    })
                }
                None => None,
            };
            ensure!(
                listen.is_loopback() || tls.is_some(),
                "TLS is required for non-loopback listeners"
            );
            // With --https nobody else can connect, as over HTTP.
            let require_grants = tls.is_some() && !https;
            serve(
                Data::open(root)?,
                SocketAddr::new(listen, port),
                tls,
                require_grants,
            )
        }
        Action::Gc { dry_run } => {
            let data = Data::open(root).context("open the registry for garbage collection")?;
            let (count, bytes) = data.collect_garbage(dry_run)?;
            let action = if dry_run { "Would remove" } else { "Removed" };
            println!("{action} {count} blobs ({bytes} bytes)");
            Ok(())
        }
    }
}

fn serve(
    data: Data,
    address: SocketAddr,
    tls: Option<SslConfig>,
    require_grants: bool,
) -> Result<()> {
    let scheme = if tls.is_some() { "https" } else { "http" };
    let (server, bound) = match tls {
        Some(tls) => Server::https(address, tls)
            .map_err(anyhow::Error::from_boxed)
            .and_then(|server| {
                let bound = server.server_addr().to_ip();
                Ok((server, bound.context("missing registry socket address")?))
            }),
        None => front::listen(address).and_then(|(bound, http)| {
            let server = Server::from_listener(http, None).map_err(anyhow::Error::from_boxed)?;
            Ok((server, bound))
        }),
    }
    .with_context(|| format!("listen on {scheme}://{address}"))?;
    println!("Bocker Registry listening at {scheme}://{bound}");
    io::stdout().flush()?;
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Ok(mut request) = server.recv() {
                    let distribution = request.url().starts_with("/v2/");
                    let browser_api = request.url().starts_with("/api/");
                    let response = match route(&mut request, &data, require_grants) {
                        Ok(response) => response,
                        Err(error) => error.response(),
                    };
                    let response = if distribution {
                        add_header(response, "Docker-Distribution-API-Version", "registry/2.0")
                    } else if browser_api {
                        add_header(response, "Cache-Control", "no-store")
                    } else {
                        response
                    };
                    let _ = request.respond(response);
                }
            });
        }
    });
    Ok(())
}

struct Failure {
    status: u16,
    code: &'static str,
    message: String,
    challenge: bool,
}

impl Failure {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            challenge: false,
        }
    }

    fn unauthorized(challenge: bool) -> Self {
        Self {
            challenge,
            ..Self::new(401, "UNAUTHORIZED", "registry authentication required")
        }
    }

    fn response(self) -> ResponseBox {
        let mut response = json_response(
            self.status,
            json!({"errors":[{"code":self.code,"message":self.message}]}),
        );
        if self.challenge {
            response = add_header(response, "WWW-Authenticate", CHALLENGE);
        }
        response
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        eprintln!("registry: {error:#}");
        Self::new(500, "UNKNOWN", "registry operation failed")
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        anyhow::Error::from(error).into()
    }
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

fn add_header(mut response: ResponseBox, name: &str, value: &str) -> ResponseBox {
    if let Ok(header) = Header::from_bytes(name, value) {
        response.add_header(header);
    }
    response
}

fn json_response(status: u16, body: Value) -> ResponseBox {
    let response = Response::from_string(body.to_string())
        .with_status_code(StatusCode(status))
        .boxed();
    add_header(response, "Content-Type", "application/json")
}

fn empty(status: u16) -> ResponseBox {
    Response::new_empty(StatusCode(status)).boxed()
}

fn endpoint_not_found() -> Failure {
    Failure::new(404, "UNSUPPORTED", "unknown registry endpoint")
}

fn validate_repo(repo: &str) -> ApiResult<()> {
    if !valid_repository(repo) {
        return Err(Failure::new(400, "NAME_INVALID", "invalid repository name"));
    }
    Ok(())
}

fn authorize(
    request: &Request,
    data: &Data,
    challenge: bool,
    require_grants: bool,
) -> ApiResult<Access> {
    auth::authenticate(&data.root, header(request, "Authorization"), require_grants)?
        .ok_or_else(|| Failure::unauthorized(challenge))
}

fn route(request: &mut Request, data: &Data, require_grants: bool) -> ApiResult<ResponseBox> {
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let Some(api) = path.strip_prefix("/v2/") else {
        return dashboard::route(request, data, path, query, require_grants);
    };
    let access = authorize(request, data, true, require_grants)?;
    let method = request.method().clone();
    let read = matches!(method, Method::Get | Method::Head);
    if api.is_empty() && read {
        return Ok(json_response(200, json!({})));
    }
    if api == "_catalog" && read {
        let index = data.index()?;
        let repositories: Vec<_> = index
            .repositories
            .keys()
            .filter(|name| access.permits(name, Role::Read))
            .collect();
        return Ok(json_response(200, json!({"repositories": repositories})));
    }
    if let Some(repo) = api.strip_suffix("/tags/list").filter(|_| read) {
        validate_repo(repo)?;
        access.require(repo, Role::Read)?;
        let index = data.index()?;
        let tags = index
            .repositories
            .get(repo)
            .ok_or_else(|| Failure::new(404, "NAME_UNKNOWN", "repository is absent"))?;
        return Ok(json_response(
            200,
            json!({"name":repo,"tags":tags.tags.keys().collect::<Vec<_>>()}),
        ));
    }
    if let Some(repo) = api
        .strip_suffix("/blobs/uploads/")
        .filter(|_| method == Method::Post)
    {
        validate_repo(repo)?;
        access.require(repo, Role::Write)?;
        let digest = query_digest(query)?;
        let id = data.begin_upload(repo)?;
        if let Some(digest) = digest {
            return complete_upload(data, repo, &id, &digest, request);
        }
        return Ok(upload_response(repo, &id, 0));
    }
    if let Some((repo, id)) = split_route(api, "/blobs/uploads/") {
        validate_repo(repo)?;
        access.require(repo, Role::Write)?;
        return match method {
            Method::Get | Method::Head => {
                let upload = data.upload(repo, id)?;
                Ok(upload_response(repo, id, upload.size()?).with_status_code(StatusCode(204)))
            }
            Method::Patch => {
                let mut upload = data.upload(repo, id)?;
                let range = content_range(request)?;
                upload.append(request.as_reader(), range)?;
                Ok(upload_response(repo, id, upload.size()?))
            }
            Method::Put => {
                let digest = query_digest(query)?.ok_or_else(|| {
                    Failure::new(400, "DIGEST_INVALID", "upload digest is required")
                })?;
                complete_upload(data, repo, id, &digest, request)
            }
            Method::Delete => {
                data.upload(repo, id)?.cancel()?;
                Ok(empty(204))
            }
            _ => Err(endpoint_not_found()),
        };
    }
    if let Some((repo, digest)) = split_route(api, "/blobs/").filter(|_| read) {
        validate_repo(repo)?;
        access.require(repo, Role::Read)?;
        let file = data.open_blob(repo, digest)?;
        let response = add_header(
            Response::from_file(file).boxed(),
            "Content-Type",
            "application/octet-stream",
        );
        return Ok(add_header(response, "Docker-Content-Digest", digest));
    }
    if let Some((repo, reference)) = split_route(api, "/manifests/") {
        validate_repo(repo)?;
        if !valid_tag(reference) && validate_digest(reference).is_err() {
            return Err(Failure::new(400, "TAG_INVALID", "invalid tag or digest"));
        }
        if read {
            access.require(repo, Role::Read)?;
            let (digest, manifest, file) = data.open_manifest(repo, reference)?;
            let response = add_header(
                Response::from_file(file).boxed(),
                "Content-Type",
                &manifest.media_type,
            );
            return Ok(add_header(response, "Docker-Content-Digest", &digest));
        }
        if method == Method::Delete {
            access.require(repo, Role::Admin)?;
            if !valid_tag(reference) {
                return Err(Failure::new(
                    405,
                    "UNSUPPORTED",
                    "delete by tag is supported",
                ));
            }
            data.delete_tag(repo, reference, None)?;
            return Ok(empty(202));
        }
        if method == Method::Put {
            access.require(repo, Role::Write)?;
            let media = header(request, "Content-Type")
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_owned();
            let mut bytes = Vec::new();
            request
                .as_reader()
                .take(MANIFEST_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MANIFEST_LIMIT {
                return Err(Failure::new(
                    413,
                    "MANIFEST_INVALID",
                    "manifest exceeds the size limit",
                ));
            }
            let digest = data.publish(repo, reference, &media, &bytes)?;
            return Ok(created(&format!("/v2/{repo}/manifests/{digest}"), &digest));
        }
    }
    Err(endpoint_not_found())
}

fn split_route<'a>(path: &'a str, separator: &str) -> Option<(&'a str, &'a str)> {
    path.rsplit_once(separator)
        .filter(|(_, value)| !value.is_empty() && !value.contains('/'))
}

fn query_digest(query: &str) -> ApiResult<Option<String>> {
    let digest = url::form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == "digest")
        .map(|(_, digest)| digest.into_owned());
    if let Some(digest) = &digest {
        validate_digest(digest)
            .map_err(|_| Failure::new(400, "DIGEST_INVALID", "invalid blob digest"))?;
    }
    Ok(digest)
}

fn content_range(request: &Request) -> ApiResult<Option<(u64, u64)>> {
    let Some(range) = header(request, "Content-Range") else {
        return Ok(None);
    };
    let range = range.strip_prefix("bytes ").unwrap_or(range);
    let range = range.split('/').next().unwrap_or("");
    range
        .split_once('-')
        .and_then(|(start, end)| Some((start.parse().ok()?, end.parse().ok()?)))
        .map(Some)
        .ok_or_else(|| Failure::new(416, "RANGE_INVALID", "invalid upload range"))
}

fn upload_response(repo: &str, id: &str, size: u64) -> ResponseBox {
    let location = format!("/v2/{repo}/blobs/uploads/{id}");
    let response = add_header(empty(202), "Location", &location);
    let response = add_header(response, "Docker-Upload-UUID", id);
    add_header(response, "Range", &format!("0-{}", size.saturating_sub(1)))
}

fn created(location: &str, digest: &str) -> ResponseBox {
    let response = add_header(empty(201), "Location", location);
    add_header(response, "Docker-Content-Digest", digest)
}

fn complete_upload(
    data: &Data,
    repo: &str,
    id: &str,
    digest: &str,
    request: &mut Request,
) -> ApiResult<ResponseBox> {
    let mut upload = data.upload(repo, id)?;
    let range = content_range(request)?;
    let offset = upload.append(request.as_reader(), range)?;
    data.finish_upload(repo, upload, digest, offset)?;
    Ok(created(&format!("/v2/{repo}/blobs/{digest}"), digest))
}

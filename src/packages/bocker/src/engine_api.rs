//! `bocker system service`: the Docker Engine API on a Unix socket, so Docker
//! clients can use Bocker. Handlers use the same store and container code as
//! the CLI. In the Bocker VM it serves on vsock (`-H vsock://:PORT`), and on
//! the host `--forward ADDRESS` relays the host socket to that. Design and
//! slices: docs/design/engine-api.md.

use std::io::{BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use crate::bridge::http;
use crate::store::Store;

pub(crate) mod service_units;
pub(crate) mod wsl_relay;

mod create;
mod events;
pub(crate) use events::parse_timestamp;
mod exec;
pub(crate) mod forward;
mod images;
pub(crate) mod inspect;
mod manifests;
mod platform;
mod pull;
mod push;
mod read;
mod stats;
mod stream;
mod write;

pub(crate) use read::{DiskUsage, disk_usage, tree_size};

pub const API_VERSION: (u32, u32) = (1, 50);
pub const MIN_API_VERSION: (u32, u32) = (1, 24);
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn version_text((major, minor): (u32, u32)) -> String {
    format!("{major}.{minor}")
}

/// The vsock port the guest serves the Engine API on, which the host
/// forwards to by default.
pub const GUEST_PORT: u32 = 2375;

/// The port of `--host vsock://:PORT`, if the host is a vsock one.
pub(crate) fn vsock_port(host: Option<&str>) -> Result<Option<u32>> {
    let Some(rest) = host.and_then(|host| host.strip_prefix("vsock://")) else {
        return Ok(None);
    };
    rest.strip_prefix(':')
        .and_then(|port| port.parse().ok())
        .map(Some)
        .with_context(|| {
            format!(
                "--host must be unix:///PATH or vsock://:PORT, not {:?}",
                host.unwrap_or_default()
            )
        })
}

/// Where `--forward` (or `BOCKER_HOST`) says the guest's Engine API is.
fn forward_address(forward: Option<&str>) -> Result<Option<crate::bridge::client::Address>> {
    guest_address(forward, GUEST_PORT, "Engine API")
}

/// `--forward` as given, else the guest at `BOCKER_HOST=vsock://CID:…` on
/// `port`, else nothing. `what` names the guest's service in errors.
pub(crate) fn guest_address(
    forward: Option<&str>,
    port: u32,
    what: &str,
) -> Result<Option<crate::bridge::client::Address>> {
    use crate::bridge::client::Address;
    if let Some(forward) = forward {
        return Address::parse(forward).map(Some).map_err(|_| {
            anyhow::anyhow!("--forward must be unix:///PATH or vsock://CID:PORT, not {forward:?}")
        });
    }
    let Some(host) = std::env::var_os("BOCKER_HOST") else {
        // On macOS and Windows, the Bocker VM, started if it isn't running.
        return match crate::machine::automatic() {
            Some(driver) => crate::machine::forward(driver?, port).map(Some),
            None => Ok(None),
        };
    };
    match Address::parse(&host.to_string_lossy()).map_err(anyhow::Error::msg)? {
        Address::Vsock { cid, .. } => Ok(Some(Address::Vsock { cid, port })),
        Address::Wsl { distro } | Address::WslService { distro, .. } => {
            Ok(Some(Address::WslService { distro, port }))
        }
        Address::Unix(_) | Address::AgentService { .. } => bail!(
            "BOCKER_HOST names a Unix socket, so name the guest's {what} with --forward unix:///PATH or vsock://CID:PORT"
        ),
    }
}

/// The Bocker VM's shares, when the service forwards to it by default.
fn machine_shares(forward: Option<&str>) -> Result<Option<String>> {
    if forward.is_some() || std::env::var_os("BOCKER_HOST").is_some() {
        return Ok(None);
    }
    match crate::machine::automatic() {
        Some(driver) => crate::machine::shares(driver?),
        None => Ok(None),
    }
}

/// Asks the Engine API at `address` for its version: "Bocker V, API A".
fn probe(address: &crate::bridge::client::Address) -> Result<String> {
    let answer = (|| -> Result<String> {
        let mut stream = address.connect()?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(b"GET /version HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n")?;
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply)?;
        let reply = String::from_utf8_lossy(&reply);
        let (head, body) = reply.split_once("\r\n\r\n").context("no HTTP response")?;
        ensure!(
            head.starts_with("HTTP/1.1 200"),
            "{}",
            head.lines().next().unwrap_or_default()
        );
        let version: Value =
            serde_json::from_str(body).context("no JSON in the /version response")?;
        Ok(format!(
            "Bocker {}, API {}",
            version["Version"].as_str().unwrap_or("?"),
            version["ApiVersion"].as_str().unwrap_or("?")
        ))
    })();
    answer.with_context(|| format!("the Engine API at {address} doesn't answer"))
}

/// The socket path for `--host unix:///PATH`, or the default.
pub fn socket_path(host: Option<&str>, store: &Store) -> Result<PathBuf> {
    match host {
        Some(host) => match host.strip_prefix("unix://") {
            Some(path) if path.starts_with('/') => Ok(PathBuf::from(path)),
            _ => bail!("--host must be unix:///PATH or vsock://:PORT, not {host:?}"),
        },
        None => Ok(match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(runtime) => PathBuf::from(runtime).join("bocker/docker.sock"),
            None => store.root.join("docker.sock"),
        }),
    }
}

/// The listening socket systemd passed (`LISTEN_FDS`/`LISTEN_PID`, the
/// first descriptor is 3), if this process was socket-activated.
pub(crate) fn activated_listener() -> Option<UnixListener> {
    let pid = std::env::var("LISTEN_PID").ok()?.parse::<u32>().ok()?;
    let count = std::env::var("LISTEN_FDS").ok()?.parse::<u32>().ok()?;
    if pid != std::process::id() || count == 0 {
        return None;
    }
    // Children (containers, BuildKit) must not take the socket for theirs.
    unsafe {
        std::env::remove_var("LISTEN_PID");
        std::env::remove_var("LISTEN_FDS");
        std::env::remove_var("LISTEN_FDNAMES");
        libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    use std::os::unix::io::FromRawFd;
    Some(unsafe { UnixListener::from_raw_fd(3) })
}

/// `--idle-timeout` as a duration.
pub fn idle_timeout(text: &str) -> Result<Duration> {
    crate::image::config::duration_nanos(text)
        .ok()
        .filter(|nanos| *nanos > 0)
        .map(Duration::from_nanos)
        .with_context(|| {
            format!("--idle-timeout must be a duration such as 10m or 30s, not {text:?}")
        })
}

/// Counts open connections, so an idle timeout never cuts one off.
pub(crate) struct Activity {
    open: std::sync::Mutex<(usize, std::time::Instant)>,
}

impl Activity {
    pub(crate) fn new() -> Self {
        Self {
            open: std::sync::Mutex::new((0, std::time::Instant::now())),
        }
    }

    pub(crate) fn opened(&self) {
        let mut open = self.open.lock().unwrap();
        open.0 += 1;
    }

    pub(crate) fn closed(&self) {
        let mut open = self.open.lock().unwrap();
        open.0 -= 1;
        open.1 = std::time::Instant::now();
    }

    /// How long nothing has been open, or None while something is.
    pub(crate) fn idle(&self) -> Option<Duration> {
        let open = self.open.lock().unwrap();
        (open.0 == 0).then(|| open.1.elapsed())
    }
}

/// Serves until the process is stopped, or until `idle` passes with no open
/// connection.
pub fn serve(hosts: &[String], idle: Option<&str>, forward: Option<&str>) -> Result<i32> {
    let idle = idle.map(idle_timeout).transpose()?;
    let forward_flag = forward;
    let forward = forward_address(forward)?;
    // Host paths in create requests go to the guest through these shares.
    let spec = match std::env::var("BOCKER_SHARES") {
        Ok(spec) => Some(spec),
        Err(_) => machine_shares(forward_flag)?,
    };
    let shares = match (&forward, spec) {
        // The guest's relay applies the shares under WSL.
        (Some(crate::bridge::client::Address::WslService { .. }), _) => None,
        (Some(_), Some(spec)) => Some(
            crate::bridge::paths::Shares::parse(&spec, crate::bridge::paths::Style::native())
                .map_err(anyhow::Error::msg)?,
        ),
        _ => None,
    };
    let store = Store::open()?;
    let ports = hosts
        .iter()
        .map(|host| vsock_port(Some(host)))
        .collect::<Result<Vec<_>>>()?;
    // What the guest says it is, checked before the host socket appears.
    let guest = forward.as_ref().map(probe).transpose()?;
    let mut listeners: Vec<Served> = Vec::new();
    if let Some(listener) = activated_listener() {
        let socket = listener
            .local_addr()
            .ok()
            .and_then(|address| address.as_pathname().map(Path::to_path_buf))
            .context("the socket systemd passed is not a Unix socket with a path")?;
        listeners.push(Served {
            place: format!("unix://{} (socket activation)", socket.display()),
            accept: Box::new(move || listener.accept().map(|(stream, _)| stream)),
            socket: Some(socket),
            owned: false,
        });
    } else if hosts.is_empty() {
        listeners.push(Served::unix(socket_path(None, &store)?)?);
    } else {
        for (host, port) in hosts.iter().zip(ports) {
            listeners.push(match port {
                Some(port) => {
                    let listener = crate::bridge::agent::Listener::bind(&format!("vsock:{port}"))?;
                    Served {
                        place: format!("vsock port {port}"),
                        accept: Box::new(move || listener.accept()),
                        socket: None,
                        owned: false,
                    }
                }
                None => Served::unix(socket_path(Some(host), &store)?)?,
            });
        }
    }
    for served in &listeners {
        match (&forward, &guest) {
            (Some(address), Some(guest)) => eprintln!(
                "bocker: serving the Docker Engine API on {}, forwarded to {address} ({guest})",
                served.place
            ),
            _ => eprintln!("bocker: serving the Docker Engine API on {}", served.place),
        }
    }
    let sockets: Vec<PathBuf> = listeners
        .iter()
        .filter_map(|served| served.socket.clone())
        .collect();
    // A custom --host is the user's own setup; the default socket gets the
    // Docker context `bocker`.
    if let (true, Some(socket)) = (hosts.is_empty(), sockets.first().cloned()) {
        thread::spawn(move || crate::buildkit::link_context(&socket));
    }
    let activity = std::sync::Arc::new(Activity::new());
    if let Some(limit) = idle {
        let activity = activity.clone();
        let owned: Vec<PathBuf> = listeners
            .iter()
            .filter(|served| served.owned)
            .filter_map(|served| served.socket.clone())
            .collect();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(200));
                if activity.idle().is_some_and(|quiet| quiet >= limit) {
                    eprintln!(
                        "bocker: no connections for {}, exiting",
                        humantime_like(limit)
                    );
                    // systemd keeps an activated socket for the next start.
                    for socket in &owned {
                        let _ = std::fs::remove_file(socket);
                    }
                    std::process::exit(0);
                }
            }
        });
    }
    let root = store.root.clone();
    let forward = forward.map(|address| {
        std::sync::Arc::new(forward::Target {
            address,
            shares,
            sockets: forward::docker_sockets(&sockets),
            guest_socket: forward::guest_socket(),
        })
    });
    let mut listeners = listeners.into_iter();
    let first = listeners.next().context("no socket to serve on")?;
    let serve_on = move |served: Served| loop {
        let Ok(connection) = (served.accept)() else {
            continue;
        };
        let root = root.clone();
        let activity = activity.clone();
        let forward = forward.clone();
        activity.opened();
        thread::spawn(move || {
            match forward {
                Some(target) => forward::connection(connection, &target),
                None => handle(connection, &root),
            }
            activity.closed();
        });
    };
    for served in listeners {
        let serve_on = serve_on.clone();
        thread::spawn(move || serve_on(served));
    }
    serve_on(first)
}

/// One place the Engine API is served on.
struct Served {
    place: String,
    accept: Box<dyn Fn() -> std::io::Result<UnixStream> + Send>,
    socket: Option<PathBuf>,
    /// Ours to remove on exit (not systemd's).
    owned: bool,
}

impl Served {
    fn unix(socket: PathBuf) -> Result<Self> {
        let listener = bind(&socket)?;
        Ok(Served {
            place: format!("unix://{}", socket.display()),
            accept: Box::new(move || listener.accept().map(|(stream, _)| stream)),
            socket: Some(socket),
            owned: true,
        })
    }
}

/// `1s`, `90s`, `10m`, `1h30m`: the way the user wrote a whole duration.
pub(crate) fn humantime_like(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds == 0 || duration.subsec_nanos() != 0 {
        return format!("{duration:?}");
    }
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut text = String::new();
    if hours > 0 {
        text += &format!("{hours}h");
    }
    if minutes > 0 {
        text += &format!("{minutes}m");
    }
    if rest > 0 {
        text += &format!("{rest}s");
    }
    text
}

/// Binds `socket` privately, replacing a stale socket file.
pub(crate) fn bind(socket: &Path) -> Result<UnixListener> {
    let parent = socket
        .parent()
        .context("the socket path has no directory")?;
    std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    if socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            bail!(
                "another service is already listening on {}",
                socket.display()
            );
        }
        std::fs::remove_file(socket)
            .with_context(|| format!("remove the old socket {}", socket.display()))?;
    }
    // Bind under a private umask so the socket is never reachable by others.
    let previous = unsafe { libc::umask(0o177) };
    let listener = UnixListener::bind(socket);
    unsafe { libc::umask(previous) };
    let listener = listener.with_context(|| format!("listen on {}", socket.display()))?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
}

impl Reply {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            body: serde_json::to_vec(&value).expect("JSON serializes"),
            content_type: "application/json",
        }
    }

    fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, json!({ "message": message.into() }))
    }

    fn text(body: &str) -> Self {
        Self {
            status: 200,
            body: body.as_bytes().to_vec(),
            content_type: "text/plain; charset=utf-8",
        }
    }
}

/// A response that streams its body as it is produced.
type StreamFn = Box<dyn FnOnce(&mut dyn Write) -> std::io::Result<()> + Send>;
/// Takes over the connection after the response head: the reader holds what
/// the client sends, and the socket is for writing.
type HijackFn = Box<dyn FnOnce(Box<dyn Read + Send>, UnixStream) + Send>;

enum Outcome {
    Reply(Reply),
    Stream {
        content_type: &'static str,
        write: StreamFn,
    },
    Hijack {
        content_type: &'static str,
        run: HijackFn,
    },
}

impl From<Reply> for Outcome {
    fn from(reply: Reply) -> Self {
        Self::Reply(reply)
    }
}

fn common_headers(content_type: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Content-Type", content_type.to_owned()),
        ("Api-Version", version_text(API_VERSION)),
        ("Docker-Experimental", "false".to_owned()),
        ("Ostype", "linux".to_owned()),
        ("Server", format!("Bocker/{VERSION} (linux)")),
    ]
}

/// The client, for a body that streams until the client leaves. A log or the
/// events can be quiet for hours, so each flush looks for its end.
struct Watched<'a>(&'a mut UnixStream);

impl Write for Watched<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut poll = libc::pollfd {
            fd: std::os::fd::AsRawFd::as_raw_fd(self.0),
            events: 0,
            revents: 0,
        };
        if unsafe { libc::poll(&mut poll, 1, 0) } > 0
            && poll.revents & (libc::POLLHUP | libc::POLLERR) != 0
        {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.0.flush()
    }
}

/// Answers one Engine API request on `connection`.
pub(crate) fn handle(connection: UnixStream, root: &Path) {
    let Ok(mut writer) = connection.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(connection);
    let mut request = match http::read_request(&mut reader) {
        Ok(Some(request)) => request,
        Ok(None) => return,
        Err(error) => {
            let _ = respond(&mut writer, "GET", Reply::error(400, error.to_string()));
            return;
        }
    };
    // Archive bodies stream to their handler; others are read into memory.
    let mut reader = Some(reader);
    if streams_body(&request.method, &request.target) {
        let Some(reader) = reader.take() else { return };
        match http::Body::new(reader, &request) {
            Ok(body) => {
                if let Ok(mut stream) = request.stream.lock() {
                    *stream = Some(Box::new(body));
                }
            }
            Err(error) => {
                let _ = respond(&mut writer, "GET", Reply::error(400, error.to_string()));
                return;
            }
        }
    } else if let Some(reader) = reader.as_mut() {
        match http::read_body(reader, &request) {
            Ok(body) => request.body = body,
            Err(error) => {
                let status = if error.kind() == std::io::ErrorKind::FileTooLarge {
                    413
                } else {
                    400
                };
                let _ = respond(&mut writer, "GET", Reply::error(status, error.to_string()));
                return;
            }
        }
    }
    match route(&request.method, &request.target, &request, root) {
        Outcome::Reply(reply) => {
            let _ = respond(&mut writer, &request.method, reply);
        }
        Outcome::Stream {
            content_type,
            write,
        } => {
            let mut headers = common_headers(content_type);
            headers.push(("Transfer-Encoding", "chunked".to_owned()));
            headers.push(("Connection", "close".to_owned()));
            if http::write_head(&mut writer, 200, &headers).is_ok() {
                let mut chunked = http::Chunked(Watched(&mut writer));
                if write(&mut chunked).is_ok() {
                    let _ = chunked.finish();
                }
            }
        }
        Outcome::Hijack { content_type, run } => {
            let mut headers = common_headers(content_type);
            let status = if request.wants_upgrade() {
                headers.push(("Connection", "Upgrade".to_owned()));
                headers.push(("Upgrade", "tcp".to_owned()));
                101
            } else {
                200
            };
            // Routes that stream their body never take over the connection.
            if let Some(reader) = reader
                && http::write_head(&mut writer, status, &headers).is_ok()
            {
                run(Box::new(reader), writer);
            }
        }
    }
}

fn respond(out: &mut UnixStream, method: &str, reply: Reply) -> std::io::Result<()> {
    let mut headers = common_headers(reply.content_type);
    if !matches!(reply.status, 204 | 304) {
        headers.push(("Content-Length", reply.body.len().to_string()));
    }
    headers.push(("Connection", "close".to_owned()));
    http::write_head(out, reply.status, &headers)?;
    if method != "HEAD" && !matches!(reply.status, 204 | 304) {
        out.write_all(&reply.body)?;
    }
    out.flush()
}

/// Whether a request's body is an archive its handler reads as it arrives.
fn streams_body(method: &str, target: &str) -> bool {
    let path = target.split('?').next().unwrap_or(target);
    let (_, path) = split_version(path);
    method == "POST" && matches!(path, "/images/load" | "/images/create" | "/build")
}

/// Splits `/v1.47/info` into the requested API version and `/info`.
fn split_version(path: &str) -> (Option<(u32, u32)>, &str) {
    let Some(rest) = path.strip_prefix("/v") else {
        return (None, path);
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let parsed = rest[..end]
        .split_once('.')
        .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)));
    match parsed {
        Some(version) => (
            Some(version),
            if end == rest.len() { "/" } else { &rest[end..] },
        ),
        None => (None, path),
    }
}

/// An error with the HTTP status Docker gives it.
#[derive(Debug)]
pub(crate) struct ApiError {
    status: u16,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// Decodes `%XX` escapes and `+`. Invalid escapes are kept as they are.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The query parameters of a request URL, decoded.
pub(crate) struct Query(Vec<(String, String)>);

impl Query {
    fn parse(url: &str) -> Self {
        let query = url.split_once('?').map_or("", |(_, query)| query);
        Self(
            query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (percent_decode(name), percent_decode(value))
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// A yes or no, as Docker reads it: everything but these words is a yes.
    fn flag(&self, name: &str, missing: bool) -> bool {
        self.get(name).map_or(missing, |value| {
            let value = value.trim().to_ascii_lowercase();
            !matches!(value.as_str(), "" | "0" | "no" | "false" | "none")
        })
    }

    /// Every value of a parameter that may repeat.
    fn get_all(&self, name: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

fn route(method: &str, url: &str, request: &http::Request, root: &Path) -> Outcome {
    let path = url.split('?').next().unwrap_or(url);
    let query = Query::parse(url);
    let (version, path) = split_version(path);
    if let Some(version) = version {
        if version > API_VERSION {
            return Reply::error(
                400,
                format!(
                    "client version {} is too new. Maximum supported API version is {}",
                    version_text(version),
                    version_text(API_VERSION)
                ),
            )
            .into();
        }
        if version < MIN_API_VERSION {
            return Reply::error(
                400,
                format!(
                    "client version {} is too old. Minimum supported API version is {}, please upgrade your client to a newer version",
                    version_text(version),
                    version_text(MIN_API_VERSION)
                ),
            )
            .into();
        }
    }
    if let Some(result) = exec::route(method, path, &query, request, root)
        .or_else(|| stream::route(method, path, &query, request, root))
        .or_else(|| events::route(method, path, &query, root))
        .or_else(|| stats::route(method, path, &query, root))
        .or_else(|| pull::route(method, path, &query, request, root))
        .or_else(|| images::route(method, path, &query, request, root))
        .or_else(|| push::route(method, path, &query, request, root))
    {
        return match result {
            Ok(outcome) => outcome,
            Err(error) => failure(error).into(),
        };
    }
    route_reply(method, path, &query, &request.body, root).into()
}

fn failure(error: anyhow::Error) -> Reply {
    match error.downcast_ref::<ApiError>() {
        Some(api) => Reply::error(api.status, api.message.clone()),
        None => Reply::error(500, format!("{error:#}")),
    }
}

fn route_reply(method: &str, path: &str, query: &Query, body: &[u8], root: &Path) -> Reply {
    let ok = |value: Result<Value>| value.map(|v| Reply::json(200, v));
    let result = match (method, path) {
        ("GET" | "HEAD", "/_ping") => return Reply::text("OK"),
        ("GET", "/version") => Ok(Reply::json(200, version_document())),
        ("GET", "/info") => ok(info_document(root)),
        ("GET", "/images/json") => ok(read::images(root, query)),
        ("GET", "/containers/json") => ok(read::containers(root, query)),
        ("GET", "/networks") => ok(read::networks(root, query)),
        ("GET", "/volumes") => ok(read::volumes(root, query)),
        ("GET", "/system/df") => ok(read::disk_usage(root).map(|usage| usage.document)),
        ("GET", path) => match read::object(root, path, query) {
            Some(result) => ok(result),
            None => return Reply::error(404, "page not found"),
        },
        ("POST", "/containers/create") => write::create_container(root, query, body),
        ("POST", "/containers/prune") => write::prune_containers(root, query),
        ("POST", "/commit") => write::commit(root, query),
        ("POST", "/images/prune") => write::prune_images(root, query),
        ("POST", "/build/prune") => write::prune_build_cache(root, query),
        ("POST", "/networks/create") => write::create_network(root, body),
        ("POST", "/networks/prune") => write::prune_networks(root, query),
        ("POST", "/volumes/create") => write::create_volume(root, body),
        ("POST", "/volumes/prune") => write::prune_volumes(root, query),
        ("POST", path) => {
            if let Some((id, action)) = path
                .strip_prefix("/containers/")
                .and_then(|rest| rest.split_once('/'))
                .filter(|(id, action)| !id.is_empty() && !action.contains('/'))
            {
                write::container_action(root, &percent_decode(id), action, query, body)
            } else if let Some(name) = path
                .strip_prefix("/images/")
                .and_then(|rest| rest.strip_suffix("/tag"))
                .filter(|name| !name.is_empty())
            {
                write::tag_image(root, &percent_decode(name), query)
            } else if let Some((id, action)) = path
                .strip_prefix("/networks/")
                .and_then(|rest| rest.split_once('/'))
                .filter(|(id, action)| !id.is_empty() && !action.contains('/'))
            {
                write::network_action(root, &percent_decode(id), action, body)
            } else {
                return Reply::error(404, "page not found");
            }
        }
        ("DELETE", path) => {
            if let Some(id) = path
                .strip_prefix("/containers/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                write::container_action(root, &percent_decode(id), "delete", query, body)
            } else if let Some(name) = path.strip_prefix("/images/").filter(|n| !n.is_empty()) {
                write::remove_image(root, &percent_decode(name), query)
            } else if let Some(id) = path
                .strip_prefix("/networks/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                write::network_action(root, &percent_decode(id), "delete", body)
            } else if let Some(name) = path
                .strip_prefix("/volumes/")
                .filter(|name| !name.is_empty() && !name.contains('/'))
            {
                write::remove_volume(root, &percent_decode(name), query)
            } else {
                return Reply::error(404, "page not found");
            }
        }
        _ => return Reply::error(404, "page not found"),
    };
    result.unwrap_or_else(failure)
}

fn uname() -> (String, String) {
    let mut name: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut name) } != 0 {
        return (String::new(), String::new());
    }
    let field = |chars: &[libc::c_char]| {
        let bytes: Vec<u8> = chars
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (field(&name.release), field(&name.machine))
}

fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

pub(crate) fn version_document() -> Value {
    let (kernel, _) = uname();
    let api = version_text(API_VERSION);
    let min = version_text(MIN_API_VERSION);
    json!({
        "Platform": { "Name": format!("Bocker {VERSION}") },
        "Components": [{
            "Name": "Engine",
            "Version": VERSION,
            "Details": {
                "ApiVersion": api,
                "MinAPIVersion": min,
                "Os": "linux",
                "Arch": go_arch(),
                "KernelVersion": kernel,
                "Experimental": "false",
            }
        }],
        "Version": VERSION,
        "ApiVersion": api,
        "MinAPIVersion": min,
        "GitCommit": "",
        "GoVersion": "",
        "Os": "linux",
        "Arch": go_arch(),
        "KernelVersion": kernel,
        "Experimental": false,
        "BuildTime": "",
    })
}

fn memory_total() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find_map(|line| line.strip_prefix("MemTotal:"))
                .and_then(|value| {
                    value
                        .trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
        })
        .map_or(0, |kib| kib * 1024)
}

fn operating_system() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|release| {
            release
                .lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| "Linux".into())
}

pub(crate) fn info_document(root: &Path) -> Result<Value> {
    let store = Store {
        root: root.to_path_buf(),
    };
    let images = store.index()?.images.len();
    let (mut running, mut paused, mut stopped) = (0, 0, 0);
    for container in store.container_records()? {
        match store.state(&container.key)?["status"].as_str() {
            Some("running") => running += 1,
            Some("paused") => paused += 1,
            _ => stopped += 1,
        }
    }
    let (kernel, machine) = uname();
    let cgroups = crate::containers::cgroups::start_note();
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let id = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(root.as_os_str().as_encoded_bytes())
    );
    Ok(json!({
        "ID": id,
        "Containers": running + paused + stopped,
        "ContainersRunning": running,
        "ContainersPaused": paused,
        "ContainersStopped": stopped,
        "Images": images,
        "Driver": "bocker",
        "DriverStatus": [],
        "Plugins": {
            "Volume": ["local"],
            "Network": ["bridge", "host", "none"],
            "Authorization": null,
            "Log": ["json-file"],
        },
        "MemoryLimit": true,
        "SwapLimit": true,
        "CpuCfsPeriod": true,
        "CpuCfsQuota": true,
        "CPUShares": true,
        "CPUSet": true,
        "PidsLimit": true,
        "IPv4Forwarding": true,
        "Debug": false,
        "LoggingDriver": "json-file",
        "CgroupDriver": "cgroupfs",
        "CgroupVersion": if cgroups.is_none() { "2" } else { "1" },
        "KernelVersion": kernel,
        "OperatingSystem": operating_system(),
        "OSVersion": "",
        "OSType": "linux",
        "Architecture": machine,
        "IndexServerAddress": "https://index.docker.io/v1/",
        "NCPU": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "MemTotal": memory_total(),
        "DockerRootDir": root,
        "HttpProxy": "",
        "HttpsProxy": "",
        "NoProxy": "",
        "Name": hostname.trim(),
        "Labels": [],
        "ExperimentalBuild": false,
        "ServerVersion": VERSION,
        "Runtimes": { "youki": { "path": "youki" } },
        "DefaultRuntime": "youki",
        "Swarm": {
            "NodeID": "",
            "NodeAddr": "",
            "LocalNodeState": "inactive",
            "ControlAvailable": false,
            "Error": "",
            "RemoteManagers": null,
        },
        "LiveRestoreEnabled": true,
        "Isolation": "",
        "InitBinary": "docker-init",
        "SecurityOptions": ["name=seccomp,profile=builtin", "name=rootless", "name=cgroupns"],
        "Warnings": cgroups.map(|note| format!("WARNING: {note}")).into_iter().collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_version_prefixes() {
        assert_eq!(split_version("/v1.47/info"), (Some((1, 47)), "/info"));
        assert_eq!(
            split_version("/v1.24/containers/json"),
            (Some((1, 24)), "/containers/json")
        );
        assert_eq!(split_version("/v1.47"), (Some((1, 47)), "/"));
        assert_eq!(split_version("/info"), (None, "/info"));
        assert_eq!(split_version("/volumes/x"), (None, "/volumes/x"));
        assert_eq!(split_version("/vx.1/info"), (None, "/vx.1/info"));
    }

    #[test]
    fn decodes_query_parameters() {
        assert_eq!(percent_decode("a%2Fb+c%"), "a/b c%");
        assert_eq!(percent_decode("%7B%22x%22%7D"), r#"{"x"}"#);
        assert_eq!(percent_decode("%zz"), "%zz");
        let query = Query::parse("/containers/json?all=1&filters=%7B%7D");
        assert_eq!(query.get("all"), Some("1"));
        assert_eq!(query.get("filters"), Some("{}"));
        assert_eq!(query.get("size"), None);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!((1, 9) < (1, 24));
        assert!((1, 100) > API_VERSION);
    }

    #[test]
    fn host_must_be_a_unix_socket() {
        let store = Store {
            root: PathBuf::from("/store"),
        };
        assert_eq!(
            socket_path(Some("unix:///run/d.sock"), &store).unwrap(),
            PathBuf::from("/run/d.sock")
        );
        assert!(
            socket_path(Some("tcp://0.0.0.0:2375"), &store)
                .unwrap_err()
                .to_string()
                .contains("unix:///PATH")
        );
        assert_eq!(vsock_port(Some("vsock://:2375")).unwrap(), Some(2375));
        assert_eq!(vsock_port(Some("unix:///run/d.sock")).unwrap(), None);
        assert!(vsock_port(Some("vsock://3:2375")).is_err());
    }
}

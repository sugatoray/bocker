//! The interface's web server: one request per connection on 127.0.0.1, the
//! checks every request passes, and the page's own files.

use std::io::{BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::api;
use super::fonts;
use super::shell::Shells;
use super::terminal::Terminal;
use super::upstream::Upstream;
use crate::bridge::http::{self, Request};

/// The header with the page's key. A custom header also makes the browser
/// ask first (and be refused) when another website tries.
const KEY: &str = "X-Bocker-Key";
/// How long a one-time code works.
const CODE_LIFE: Duration = Duration::from_secs(300);
/// A client that sends nothing gives its place back after this.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections served at once. A browser opens six for one address.
const MAX_CONNECTIONS: usize = 64;

/// The page's files, packed into the program. They hold no secrets, so they
/// need no key.
const FILES: &[(&str, &str, &str)] = &[
    ("/", HTML, include_str!("index.html")),
    ("/theme.css", CSS, include_str!("theme.css")),
    ("/theme.js", JS, include_str!("theme.js")),
    ("/app.js", JS, include_str!("app.js")),
    ("/app.css", CSS, include_str!("app.css")),
    ("/panes.css", CSS, include_str!("panes.css")),
    ("/nav.js", JS, include_str!("nav.js")),
    ("/keys.js", JS, include_str!("keys.js")),
    ("/dom.js", JS, include_str!("dom.js")),
    ("/dashboard.js", JS, include_str!("dashboard.js")),
    ("/platform.js", JS, include_str!("platform.js")),
    ("/dialog.js", JS, include_str!("dialog.js")),
    ("/dialogs.js", JS, include_str!("dialogs.js")),
    ("/containers.js", JS, include_str!("containers.js")),
    ("/images.js", JS, include_str!("images.js")),
    ("/storage.js", JS, include_str!("storage.js")),
    ("/create.js", JS, include_str!("create.js")),
    ("/usage.js", JS, include_str!("usage.js")),
    ("/engine.js", JS, include_str!("engine.js")),
    ("/diagnostics.js", JS, include_str!("diagnostics.js")),
    ("/settings.js", JS, include_str!("settings.js")),
    ("/shell.js", JS, include_str!("shell.js")),
    (
        "/terminal-themes.js",
        JS,
        include_str!("terminal-themes.js"),
    ),
    (
        "/terminal-colors.js",
        JS,
        include_str!("terminal-colors.js"),
    ),
    // The terminal, unchanged from npm: see THIRD_PARTY.md.
    ("/xterm/xterm.mjs", JS, include_str!("xterm/xterm.mjs")),
    ("/xterm/xterm.css", CSS, include_str!("xterm/xterm.css")),
    (
        "/xterm/addon-fit.mjs",
        JS,
        include_str!("xterm/addon-fit.mjs"),
    ),
    ("/explore.js", JS, include_str!("../../hub/ui/explore.js")),
    (
        "/explore.css",
        CSS,
        include_str!("../../hub/ui/explore.css"),
    ),
    ("/registry.js", JS, include_str!("../../hub/ui/registry.js")),
    (
        "/registry.css",
        CSS,
        include_str!("../../hub/ui/registry.css"),
    ),
    ("/sign-in.js", JS, include_str!("../../hub/ui/sign-in.js")),
    ("/markdown.js", JS, include_str!("../../hub/ui/markdown.js")),
];
/// The CLI reference, one page that `npm run tour` builds on its own. It opens
/// in a new tab, and has its style and its script inside.
const REFERENCE: &str = include_str!("../../../docs/cli-tour/cli-tour.html");
const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

const POLICY_HEADER: &str = "Content-Security-Policy";
/// What a page may load and run: only Bocker's own files.
const POLICY: &str = "default-src 'self'; object-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'";

/// The CLI reference runs the style and the script that it was built with, by
/// their hashes, and can send no requests to the rest of the interface.
static REFERENCE_POLICY: LazyLock<String> = LazyLock::new(|| {
    format!(
        "default-src 'none'; script-src '{}'; style-src '{}'; font-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'",
        hash_of("script"),
        hash_of("style"),
    )
});

/// The hash of the text in `<tag>` of the CLI reference, as a policy names it.
fn hash_of(tag: &str) -> String {
    let (start, end) = (format!("<{tag}>"), format!("</{tag}>"));
    let text = REFERENCE
        .split_once(&start)
        .and_then(|(_, rest)| rest.split_once(&end))
        .map_or("", |(text, _)| text);
    // A browser reads the line endings of a Windows checkout as plain ones.
    let text = text.replace("\r\n", "\n");
    format!("sha256-{}", STANDARD.encode(Sha256::digest(text)))
}

/// The key every request needs, and the codes that a new page trades for it.
pub struct Session {
    key: String,
    codes: Mutex<Vec<(String, Instant)>>,
}

pub fn secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("make a key: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Compares without telling, by the time it takes, how much was right.
fn same(given: &str, expected: &str) -> bool {
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

impl Session {
    pub fn new() -> Result<Self> {
        Ok(Self {
            key: secret()?,
            codes: Mutex::new(Vec::new()),
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// A new one-time code.
    pub fn code(&self) -> Result<String> {
        let code = secret()?;
        let mut codes = self.codes.lock().unwrap();
        codes.retain(|(_, made)| made.elapsed() < CODE_LIFE);
        codes.push((code.clone(), Instant::now()));
        Ok(code)
    }

    /// The key, for a code that hasn't been used or gone stale.
    fn trade(&self, code: &str) -> Option<&str> {
        let mut codes = self.codes.lock().unwrap();
        codes.retain(|(_, made)| made.elapsed() < CODE_LIFE);
        let found = codes.iter().position(|(known, _)| same(code, known))?;
        codes.remove(found);
        Some(&self.key)
    }
}

/// An answer that is complete, or one that streams.
pub enum Reply {
    Whole {
        status: u16,
        content_type: String,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    },
    Stream {
        content_type: &'static str,
        headers: Vec<(&'static str, String)>,
        body: Box<dyn Read + Send>,
        /// Ends `body`, from another thread, when the page has gone.
        stop: Arc<dyn Fn() + Send + Sync>,
    },
}

impl Reply {
    pub fn json(status: u16, value: &Value) -> Self {
        Self::Whole {
            status,
            content_type: "application/json".into(),
            headers: Vec::new(),
            body: value.to_string().into_bytes(),
        }
    }

    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, &json!({ "message": message.into() }))
    }
}

pub struct Server {
    host: String,
    origin: String,
    port: u16,
    session: Session,
    upstream: Arc<Upstream>,
    shells: Arc<Shells>,
    terminal: Terminal,
    open: AtomicUsize,
}

impl Server {
    pub fn new(port: u16, session: Session, upstream: Upstream, terminal: Terminal) -> Self {
        let host = format!("127.0.0.1:{port}");
        Self {
            origin: format!("http://{host}"),
            host,
            port,
            session,
            upstream: Arc::new(upstream),
            shells: Arc::default(),
            terminal,
            open: AtomicUsize::new(0),
        }
    }

    /// Serves until the process ends.
    pub fn run(self, listener: &TcpListener) {
        let server = Arc::new(self);
        for connection in listener.incoming() {
            let Ok(connection) = connection else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let server = server.clone();
            if server.open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                server.open.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            std::thread::spawn(move || {
                let _ = server.serve(&connection);
                let _ = connection.shutdown(Shutdown::Both);
                server.open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    fn serve(&self, connection: &TcpStream) -> std::io::Result<()> {
        connection.set_read_timeout(Some(READ_TIMEOUT))?;
        let mut reader = BufReader::new(connection);
        let request = match http::read_request(&mut reader) {
            Ok(None) => return Ok(()),
            Err(error) => return send(connection, Reply::error(400, error.to_string())),
            Ok(Some(mut request)) => {
                // Refused before its body is read.
                if let Some(refusal) = self.refuse(&request) {
                    return send(connection, refusal);
                }
                match http::read_body(&mut reader, &request) {
                    Ok(body) => request.body = body,
                    Err(error) => return send(connection, Reply::error(400, error.to_string())),
                }
                request
            }
        };
        send(connection, self.answer(&request))
    }

    /// Why a request isn't the page's own, if it isn't.
    fn refuse(&self, request: &Request) -> Option<Reply> {
        let all = |name: &str| -> Vec<&str> {
            request
                .headers()
                .iter()
                .filter(|(given, _)| given.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
                .collect()
        };
        let path = request.target.split('?').next().unwrap_or_default();
        let page = request.method == "GET" && !path.starts_with("/api");
        // A website can point its own name at 127.0.0.1, so the name counts.
        match all("Host")[..] {
            [host] if host == self.host => {}
            [host] if page && host == format!("localhost:{}", self.port) => {
                return Some(Reply::Whole {
                    status: 307,
                    content_type: "text/plain".into(),
                    headers: vec![("Location", format!("{}/", self.origin))],
                    body: Vec::new(),
                });
            }
            _ => return Some(Reply::error(403, "this address isn't Bocker's")),
        }
        // Browsers name the page a request comes from, except for its own
        // GETs, which other websites can't send with the key.
        match all("Origin")[..] {
            [origin] if origin == self.origin => {}
            [] if request.method == "GET" => {}
            _ => {
                return Some(Reply::error(
                    403,
                    "only Bocker's own page can send requests here",
                ));
            }
        }
        if path.starts_with("/api")
            && path != "/api/session"
            && !matches!(all(KEY)[..], [key] if same(key, &self.session.key))
        {
            return Some(Reply::error(
                401,
                "This page's key is missing or old. Run `bocker ui` again.",
            ));
        }
        None
    }

    fn answer(&self, request: &Request) -> Reply {
        let (path, query) = request
            .target
            .split_once('?')
            .unwrap_or((&request.target, ""));
        match (request.method.as_str(), path) {
            ("POST", "/api/session") => {
                let code = serde_json::from_slice::<Value>(&request.body)
                    .ok()
                    .and_then(|body| body["code"].as_str().map(str::to_owned));
                match code.and_then(|code| self.session.trade(&code)) {
                    Some(key) => Reply::json(200, &json!({ "key": key })),
                    None => Reply::error(
                        401,
                        "This address was used already, or is too old. Run `bocker ui` again.",
                    ),
                }
            }
            ("POST", "/api/code") => match self.session.code() {
                Ok(code) => Reply::json(200, &json!({ "code": code })),
                Err(error) => Reply::error(500, format!("{error:#}")),
            },
            ("GET", "/api/terminal") => self.terminal.get(),
            ("POST", "/api/terminal") => self.terminal.change(&request.body),
            ("POST", _) if path.starts_with("/api/shell") => {
                self.shells.answer(&self.upstream, path, &request.body)
            }
            _ if path.starts_with("/api/") => api::answer(&self.upstream, request, path, query),
            ("GET", "/cli-tour") => Reply::Whole {
                status: 200,
                content_type: HTML.into(),
                headers: vec![(POLICY_HEADER, REFERENCE_POLICY.clone())],
                body: REFERENCE.as_bytes().to_vec(),
            },
            ("GET", _) => match FILES.iter().find(|(name, ..)| *name == path) {
                Some((_, content_type, text)) => Reply::Whole {
                    status: 200,
                    content_type: (*content_type).into(),
                    headers: Vec::new(),
                    body: text.as_bytes().to_vec(),
                },
                None => match fonts::find(path) {
                    Some(font) => Reply::Whole {
                        status: 200,
                        content_type: fonts::TYPE.into(),
                        headers: Vec::new(),
                        body: font.to_vec(),
                    },
                    None => Reply::error(404, "there is no such page"),
                },
            },
            _ => Reply::error(404, "there is no such page"),
        }
    }
}

fn send(mut connection: &TcpStream, reply: Reply) -> std::io::Result<()> {
    let mut headers: Vec<(&str, String)> = vec![
        ("X-Content-Type-Options", "nosniff".into()),
        ("Referrer-Policy", "no-referrer".into()),
        ("Cross-Origin-Resource-Policy", "same-origin".into()),
        ("Cache-Control", "no-store".into()),
        ("Connection", "close".into()),
    ];
    // Two policies would both count, so a page with its own gets only that.
    let (Reply::Whole { headers: own, .. } | Reply::Stream { headers: own, .. }) = &reply;
    if !own.iter().any(|(name, _)| *name == POLICY_HEADER) {
        headers.push((POLICY_HEADER, POLICY.into()));
    }
    match reply {
        Reply::Whole {
            status,
            content_type,
            headers: more,
            body,
        } => {
            headers.push(("Content-Type", content_type));
            headers.push(("Content-Length", body.len().to_string()));
            headers.extend(more);
            http::write_head(&mut connection, status, &headers)?;
            connection.write_all(&body)
        }
        Reply::Stream {
            content_type,
            headers: more,
            mut body,
            stop,
        } => {
            headers.push(("Content-Type", content_type.into()));
            headers.push(("Transfer-Encoding", "chunked".into()));
            headers.extend(more);
            http::write_head(&mut connection, 200, &headers)?;
            // The page sends nothing more, so the end of its side means it
            // closed. The source can be quiet for hours, so tell it.
            connection.set_read_timeout(None)?;
            let watched = connection.try_clone()?;
            let watcher = std::thread::spawn(move || {
                let _ = std::io::copy(&mut &watched, &mut std::io::sink());
                stop();
            });
            let mut out = http::Chunked(connection);
            let copied = crate::bridge::client::pump(&mut body, &mut out);
            // What the source holds, such as a shell's place, is free before the
            // page sees the end.
            drop(body);
            let finished = copied.and_then(|_| out.finish());
            let _ = connection.shutdown(Shutdown::Both);
            let _ = watcher.join();
            finished
        }
    }
}

/// Asks the `bocker ui` that serves on `port` for a one-time code.
pub fn another_code(port: u16, key: &str) -> Result<String> {
    let mut connection = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    connection.set_read_timeout(Some(READ_TIMEOUT))?;
    write!(
        connection,
        "POST /api/code HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n{KEY}: {key}\r\nContent-Length: 0\r\n\r\n"
    )?;
    let mut reader = BufReader::new(connection);
    let answer = http::read_answer(&mut reader)?;
    let mut body = Vec::new();
    answer
        .body(reader)?
        .take(http::MAX_BODY)
        .read_to_end(&mut body)?;
    ensure!(answer.status == 200, "HTTP {}", answer.status);
    let body: Value = serde_json::from_slice(&body)?;
    let code = body["code"].as_str().context("no code in the answer")?;
    ensure!(
        !code.is_empty() && code.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "a malformed code"
    );
    Ok(code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_work_once_and_go_stale() {
        let session = Session::new().unwrap();
        let (first, second) = (session.code().unwrap(), session.code().unwrap());
        assert_ne!(first, second);
        assert_eq!(session.trade(&first), Some(session.key()));
        assert_eq!(session.trade(&first), None);
        assert_eq!(session.trade(""), None);
        let Some(old) = Instant::now().checked_sub(CODE_LIFE) else {
            return;
        };
        session.codes.lock().unwrap()[0].1 = old;
        assert_eq!(session.trade(&second), None);
    }

    #[test]
    fn compares_whole_keys() {
        assert!(same("abc", "abc"));
        for wrong in ["", "ab", "abd", "abcd"] {
            assert!(!same(wrong, "abc"), "{wrong}");
        }
    }
}

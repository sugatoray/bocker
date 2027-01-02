//! The actions the page can ask for: a fixed list, each one Engine API
//! request (or a few) that this side writes. Nothing the page sends becomes
//! part of such a request without a check.

use std::io::{BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::Duration;

use serde_json::{Map, Value, json};
use url::form_urlencoded;

use super::server::Reply;
use super::upstream::{Streaming, Upstream, read_whole};
use super::{create, diagnostics, folders, usage};
use crate::bridge::http::{self, Request};
use crate::machine::Driver;

/// The last lines of a log the page starts with.
const LOG_LINES: u32 = 1000;

pub type Answered = Result<Reply, Reply>;

pub fn answer(upstream: &Upstream, request: &Request, path: &str, query: &str) -> Reply {
    if let Some(rest) = path.strip_prefix("/api/registry/") {
        return registry(request, rest, query);
    }
    let answered = match request.method.as_str() {
        "GET" => get(upstream, path, query),
        "POST" => match serde_json::from_slice::<Value>(&request.body) {
            Ok(body) if body.is_object() => post(upstream, path, &body),
            _ => Err(Reply::error(400, "the request needs a JSON object")),
        },
        _ => Err(none()),
    };
    answered.unwrap_or_else(|refusal| refusal)
}

fn none() -> Reply {
    Reply::error(404, "there is no such action")
}

pub fn bad(message: impl Into<String>) -> Reply {
    Reply::error(400, message)
}

/// Checks a container's, volume's or network's name or ID, which is one
/// segment of the Engine API's path.
pub fn name(value: Option<&str>) -> Result<&str, Reply> {
    value
        .filter(|name| {
            name.starts_with(|first: char| first.is_ascii_alphanumeric())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
        .ok_or_else(|| bad("that isn't a name or ID"))
}

/// Checks an image's name or ID. It has slashes, so it is encoded in paths.
fn image(value: Option<&str>) -> Result<&str, Reply> {
    value
        .map(str::trim)
        .filter(|name| {
            name.starts_with(|first: char| first.is_ascii_alphanumeric())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-/:@".contains(&byte))
        })
        .ok_or_else(|| bad("Give the name of an image, such as nginx:alpine"))
}

fn encoded(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

fn get(upstream: &Upstream, path: &str, query: &str) -> Answered {
    let parameters: Map<String, Value> = form_urlencoded::parse(query.as_bytes())
        .map(|(name, value)| (name.into_owned(), value.into_owned().into()))
        .collect();
    let id = parameters.get("id").and_then(Value::as_str);
    let pass = |path: &str| pass(upstream, "GET", path);
    match path {
        "/api/containers" => pass("/containers/json?all=1"),
        "/api/container" => pass(&format!("/containers/{}/json", name(id)?)),
        "/api/usage" => usage::samples(upstream),
        "/api/images" => pass("/images/json"),
        "/api/image" => pass(&format!("/images/{}/json", encoded(image(id)?))),
        "/api/volumes" => pass("/volumes"),
        "/api/networks" => pass("/networks"),
        "/api/info" => pass("/info"),
        "/api/diagnostics" => Ok(diagnostics::report(upstream)),
        "/api/logs" => {
            let id = name(id)?;
            let source = upstream.stream(
                "GET",
                &format!(
                    "/containers/{id}/logs?stdout=1&stderr=1&follow=1&timestamps=0&tail={LOG_LINES}"
                ),
                &Value::Null,
            )?;
            // Output from a terminal comes as it is, other output in frames.
            let raw = source
                .answer
                .header("content-type")
                .is_some_and(|kind| kind.contains("raw-stream"));
            streamed(source, "text/plain; charset=utf-8", |body| match raw {
                true => body,
                false => Box::new(Frames { body, left: 0 }),
            })
        }
        "/api/events" => {
            let source = upstream.stream("GET", "/events", &Value::Null)?;
            streamed(source, "application/x-ndjson", |body| body)
        }
        "/api/folders" => Ok(folders::list(query)),
        "/api/machine" => machine_state(upstream),
        _ => match crate::hub::route(path, query) {
            Some((status, value)) => Ok(Reply::json(status, &value)),
            None => Err(none()),
        },
    }
}

fn post(upstream: &Upstream, path: &str, body: &Value) -> Answered {
    let id = body["id"].as_str();
    let act = |method: &str, path: String| pass(upstream, method, &path);
    match path {
        "/api/containers/run" => run(upstream, body),
        "/api/containers/start" => act("POST", format!("/containers/{}/start", name(id)?)),
        "/api/containers/stop" => act("POST", format!("/containers/{}/stop", name(id)?)),
        "/api/containers/restart" => act("POST", format!("/containers/{}/restart", name(id)?)),
        // The page asks the user first.
        "/api/containers/remove" => act("DELETE", format!("/containers/{}?force=1", name(id)?)),
        "/api/images/remove" => act("DELETE", format!("/images/{}", encoded(image(id)?))),
        "/api/volumes/remove" => act("DELETE", format!("/volumes/{}", name(id)?)),
        "/api/volumes/create" => create::volume(upstream, body),
        "/api/networks/create" => create::network(upstream, body),
        "/api/networks/remove" => act("DELETE", format!("/networks/{}", name(id)?)),
        "/api/images/pull" => {
            let image = image(body["image"].as_str())?;
            let source = upstream.pull(image, &pull_path(image))?;
            streamed(source, "application/x-ndjson", |body| body)
        }
        "/api/machine/start" => machine_action(upstream, "start"),
        "/api/machine/stop" => machine_action(upstream, "stop"),
        "/api/registry-password" => registry_password(upstream, body),
        _ => Err(none()),
    }
}

/// `POST /images/create` for a name with a tag, a digest or neither.
fn pull_path(name: &str) -> String {
    let (repository, tag) = match name.split_once('@') {
        Some(split) => split,
        None => match name.rsplit_once(':') {
            Some((repository, tag)) if !tag.contains('/') => (repository, tag),
            _ => (name, "latest"),
        },
    };
    format!(
        "/images/create?fromImage={}&tag={}",
        encoded(repository),
        encoded(tag)
    )
}

/// Passes on the answer to one request.
fn pass(upstream: &Upstream, method: &str, path: &str) -> Answered {
    let (status, body) = upstream.ask(method, path, &Value::Null)?;
    Ok(whole(status, body))
}

pub fn whole(status: u16, body: Vec<u8>) -> Reply {
    if body.is_empty() && status < 400 {
        // 204, and 304 for a container that is already so.
        return Reply::json(200, &json!({}));
    }
    if serde_json::from_slice::<serde::de::IgnoredAny>(&body).is_err() {
        return Reply::error(
            if status < 400 { 502 } else { status },
            format!("The Engine API answered {status} without a reason"),
        );
    }
    Reply::Whole {
        status,
        content_type: "application/json".into(),
        headers: Vec::new(),
        body,
    }
}

fn streamed(
    source: Streaming,
    content_type: &'static str,
    wrap: impl FnOnce(Box<dyn Read + Send>) -> Box<dyn Read + Send>,
) -> Answered {
    if source.answer.status != 200 {
        return Ok(whole(source.answer.status, read_whole(source.body)?));
    }
    Ok(Reply::Stream {
        content_type,
        headers: Vec::new(),
        body: wrap(source.body),
        stop: source.stop,
    })
}

/// Creates a container from the form's fields, and only those, and starts
/// it. One that can't start doesn't stay behind.
fn run(upstream: &Upstream, form: &Value) -> Answered {
    let port = |field: &str| match &form[field] {
        Value::Null => Ok(None),
        value => value
            .as_u64()
            .filter(|port| (1..=65535).contains(port))
            .map(Some)
            .ok_or_else(|| bad("A port is a number from 1 to 65535")),
    };
    let list = |field: &str| match &form[field] {
        Value::Null => Ok(Vec::new()),
        value => value
            .as_array()
            .and_then(|list| {
                list.iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| bad(format!("{field} must be a list of text"))),
    };
    let mut container = json!({ "Image": image(form["image"].as_str())? });
    let env = list("env")?;
    if env
        .iter()
        .any(|pair| !pair.contains('=') || pair.starts_with('='))
    {
        return Err(bad("Write each variable as NAME=VALUE"));
    }
    container["Env"] = env.into();
    let command = list("command")?;
    if !command.is_empty() {
        container["Cmd"] = command.into();
    }
    let mut host = json!({
        "Mounts": folders::mounts(&form["folders"], form["shareHome"] == true)?,
    });
    match (port("hostPort")?, port("containerPort")?) {
        (None, None) => {}
        (Some(outside), Some(inside)) => {
            let inside = format!("{inside}/tcp");
            container["ExposedPorts"] = json!({ &inside: {} });
            // This computer only, as the interface itself.
            host["PortBindings"] =
                json!({ &inside: [{ "HostIp": "127.0.0.1", "HostPort": outside.to_string() }] });
        }
        _ => {
            return Err(bad(
                "Give both ports: on this computer and in the container",
            ));
        }
    }
    container["HostConfig"] = host;
    let path = match form["name"].as_str().map(str::trim) {
        Some(given) if !given.is_empty() => {
            format!("/containers/create?name={}", name(Some(given))?)
        }
        _ => "/containers/create".to_owned(),
    };
    let (status, body) = upstream.ask("POST", &path, &container)?;
    let created: Value = serde_json::from_slice(&body).unwrap_or_default();
    let (201, Some(id)) = (status, created["Id"].as_str()) else {
        return Ok(whole(status, body));
    };
    let id = name(Some(id))?;
    let started = upstream.ask("POST", &format!("/containers/{id}/start"), &Value::Null);
    match started {
        Ok((status, _)) if status < 400 => Ok(Reply::json(200, &json!({ "Id": id }))),
        failed => {
            let _ = upstream.ask("DELETE", &format!("/containers/{id}?force=1"), &Value::Null);
            failed.map(|(status, body)| whole(status, body))
        }
    }
}

/// Docker's log frames, unpacked: 8 bytes of head, the last four of them the
/// length, then text of standard output or standard error.
struct Frames {
    body: Box<dyn Read + Send>,
    left: usize,
}

impl Read for Frames {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.left == 0 {
            let mut head = [0; 8];
            if self.body.read(&mut head[..1])? == 0 {
                return Ok(0);
            }
            self.body.read_exact(&mut head[1..])?;
            self.left = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        }
        let want = buffer.len().min(self.left);
        let read = self.body.read(&mut buffer[..want])?;
        self.left -= read;
        Ok(read)
    }
}

fn machine_state(upstream: &Upstream) -> Answered {
    let Some(driver) = upstream.machine() else {
        return Ok(Reply::json(
            200,
            &json!({ "state": "none", "version": diagnostics::VERSION }),
        ));
    };
    let current =
        crate::machine::current(driver).map_err(|error| Reply::error(500, format!("{error:#}")))?;
    let settings = current.settings.as_ref();
    Ok(Reply::json(
        200,
        &json!({
            "state": current.state,
            "version": diagnostics::VERSION,
            "cpus": settings.map(|settings| settings.cpus),
            "memory": settings.map(|settings| settings.memory),
            "disk": settings.map(|settings| settings.disk),
            "ports": current.ports,
        }),
    ))
}

/// Runs `bocker machine start` or `stop` as its own process, so the VM isn't
/// this one's child and stays when the interface ends.
fn machine_action(upstream: &Upstream, action: &str) -> Answered {
    if upstream.machine().is_none() {
        return Err(none());
    }
    let output = std::env::current_exe().and_then(|bocker| {
        std::process::Command::new(bocker)
            .args(["machine", action])
            .stdin(std::process::Stdio::null())
            .output()
    });
    match output {
        Ok(output) if output.status.success() => machine_state(upstream),
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stderr);
            let text = text.trim();
            Err(Reply::error(
                500,
                text.strip_prefix("bocker: ").unwrap_or(text),
            ))
        }
        Err(error) => Err(Reply::error(500, format!("run bocker machine: {error}"))),
    }
}

/// Sets a new password for an account of the local registry. It runs the
/// command, because that is where the registry's data is: on macOS and Windows,
/// in the VM. The password goes to its standard input, which no other program
/// can read.
fn registry_password(upstream: &Upstream, body: &Value) -> Answered {
    let field = |name: &str| {
        body[name]
            .as_str()
            .filter(|text| !text.is_empty() && !text.contains('\0'))
            .ok_or_else(|| bad(format!("{name} is missing")))
    };
    let (username, password) = (field("username")?, field("password")?);
    let output = std::env::current_exe().and_then(|bocker| {
        let mut command = std::process::Command::new(bocker)
            .args(["registry", "user", "password", "--password-stdin", "--"])
            .arg(username)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        // A command that refuses the name may end before it reads this.
        let _ = command
            .stdin
            .take()
            .map(|mut input| input.write_all(format!("{password}\n").as_bytes()));
        command.wait_with_output()
    });
    match output {
        Ok(output) if output.status.success() => Ok(Reply::json(200, &json!({}))),
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stderr);
            Err(password_refusal(upstream.machine(), username, text.trim()))
        }
        Err(error) => Err(Reply::error(500, format!("run bocker registry: {error}"))),
    }
}

/// Why the command set no password, in the words of the page.
fn password_refusal(machine: Option<Driver>, username: &str, text: &str) -> Reply {
    if text.contains("unknown registry user") {
        return Reply::error(
            404,
            format!("There is no account called “{username}” on this computer. Check the name."),
        );
    }
    match machine {
        Some(driver) if text.contains("unrecognized subcommand") => Reply::error(
            500,
            super::shell::too_old(driver, "can't set a new password"),
        ),
        _ => Reply::error(500, text.strip_prefix("bocker: ").unwrap_or(text)),
    }
}

/// Passes a request to the registry that `bocker registry serve` runs here,
/// with the user's own sign-in to it. The page names the path, never the
/// address.
fn registry(request: &Request, path: &str, query: &str) -> Reply {
    const SENT: [&str; 5] = [
        "Authorization",
        "Accept",
        "Content-Type",
        "If-Match",
        "If-None-Match",
    ];
    const RETURNED: [&str; 4] = ["ETag", "Docker-Content-Digest", "Link", "Location"];
    let port = std::env::var("BOCKER_REGISTRY_PORT")
        .ok()
        .and_then(|port| port.parse::<u16>().ok())
        .unwrap_or(5000);
    let connect = || {
        let connection = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        connection.set_read_timeout(Some(Duration::from_secs(60)))?;
        std::io::Result::Ok(connection)
    };
    let Ok(connection) = connect() else {
        return Reply::error(
            503,
            "The local registry isn't running. Start it with `bocker registry serve`.",
        );
    };
    let mut target = format!("/{path}");
    if !query.is_empty() {
        target += &format!("?{query}");
    }
    let sent = SENT
        .iter()
        .filter_map(|name| Some((*name, request.header(name)?)));
    // Without a certificate from Bocker there is none to trust, so there is
    // no need to look.
    let authority = crate::local_https::authority();
    let secure = authority.is_some() && connect().is_ok_and(speaks_tls);
    let answered = match authority.filter(|_| secure) {
        Some(authority) => over_tls(authority, port, request, &target, sent),
        None => over_http(connection, port, request, &target, sent),
    };
    let (status, header, body): Relayed = match answered {
        Ok(answer) => answer,
        Err(error) => {
            return Reply::error(
                502,
                format!(
                    "The local registry gave no answer ({error}). If it uses HTTPS with a certificate of your own, start it with `bocker registry serve --https` instead."
                ),
            );
        }
    };
    match read_whole(body) {
        Err(refusal) => refusal,
        Ok(body) => Reply::Whole {
            status,
            // Never a page: one here would have this interface's rights.
            content_type: "application/json".into(),
            headers: RETURNED
                .iter()
                .filter_map(|name| Some((*name, header(name)?)))
                // The page shows them in commands such as `bocker pull`.
                .chain([
                    ("X-Bocker-Registry", format!("127.0.0.1:{port}")),
                    (
                        "X-Bocker-Registry-Scheme",
                        if secure { "https" } else { "http" }.to_owned(),
                    ),
                ])
                .collect(),
            body,
        },
    }
}

/// A status, a way to read the headers, and the body.
type Relayed = (
    u16,
    Box<dyn Fn(&str) -> Option<String>>,
    Box<dyn Read + Send>,
);

fn over_http<'a>(
    connection: TcpStream,
    port: u16,
    request: &Request,
    target: &str,
    sent: impl Iterator<Item = (&'a str, &'a str)>,
) -> anyhow::Result<Relayed> {
    let mut head = format!(
        "{} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        request.method,
        request.body.len()
    );
    for (name, value) in sent {
        head += &format!("{name}: {value}\r\n");
    }
    head += "\r\n";
    (&connection).write_all(head.as_bytes())?;
    (&connection).write_all(&request.body)?;
    let mut reader = BufReader::new(connection);
    let answer = http::read_answer(&mut reader)?;
    let body = answer.body(reader)?;
    Ok((
        answer.status,
        Box::new(move |name| answer.header(name).map(str::to_owned)),
        Box::new(body),
    ))
}

/// Trusts the certificate that Bocker made for this computer, and no other.
fn over_tls<'a>(
    authority: ureq::tls::Certificate<'static>,
    port: u16,
    request: &Request,
    target: &str,
    sent: impl Iterator<Item = (&'a str, &'a str)>,
) -> anyhow::Result<Relayed> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .proxy(None)
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(vec![authority].into())
                .build(),
        )
        .build()
        .into();
    let mut builder = ureq::http::Request::builder()
        .method(request.method.as_str())
        .uri(format!("https://127.0.0.1:{port}{target}"));
    for (name, value) in sent {
        builder = builder.header(name, value);
    }
    // An empty body is none, which GET needs here.
    let (head, body) = if request.body.is_empty() {
        agent.run(builder.body(())?)?.into_parts()
    } else {
        agent.run(builder.body(&request.body[..])?)?.into_parts()
    };
    Ok((
        head.status.as_u16(),
        Box::new(move |name| Some(head.headers.get(name)?.to_str().ok()?.to_owned())),
        Box::new(body.into_reader()),
    ))
}

/// Whether a server wants TLS: it answers plain HTTP with anything but HTTP.
/// A server for plain HTTP could wait for good for the rest of a TLS hello, so
/// this asks the other way around, without the user's sign-in.
fn speaks_tls(mut connection: TcpStream) -> bool {
    let mut first = [0; 5];
    let _ = connection
        .write_all(b"HEAD /v2/ HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .and_then(|()| connection.read_exact(&mut first));
    &first != b"HTTP/"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_to_update_a_vm_that_cannot_set_a_password() {
        let said = |machine, text| match password_refusal(machine, "sam", text) {
            Reply::Whole { body, .. } => String::from_utf8(body).unwrap(),
            _ => unreachable!(),
        };
        let old = "error: unrecognized subcommand 'password'";
        let answer = said(Some(Driver::Vfkit), old);
        assert!(answer.contains("older Bocker"), "{answer}");
        assert!(answer.contains("can't set a new password"), "{answer}");
        assert!(said(None, old).contains("unrecognized"));
        assert!(said(None, "bocker: the disk is full").contains("\"the disk is full\""));
    }

    #[test]
    fn unpacks_log_frames() {
        let framed = b"\x01\0\0\0\0\0\0\x03one\x02\0\0\0\0\0\0\0\x02\0\0\0\0\0\0\x03two";
        let mut text = String::new();
        let mut frames = Frames {
            body: Box::new(&framed[..]),
            left: 0,
        };
        frames.read_to_string(&mut text).unwrap();
        assert_eq!(text, "onetwo");
    }

    #[test]
    fn pulls_by_tag_digest_or_latest() {
        for (name, repository, tag) in [
            ("nginx", "nginx", "latest"),
            ("nginx:alpine", "nginx", "alpine"),
            ("127.0.0.1:5000/a", "127.0.0.1%3A5000%2Fa", "latest"),
            ("a/b@sha256:12", "a%2Fb", "sha256%3A12"),
        ] {
            assert_eq!(
                pull_path(name),
                format!("/images/create?fromImage={repository}&tag={tag}")
            );
        }
    }
}

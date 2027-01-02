//! A shell inside a container, through the Engine API's exec.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::api::{name, whole};
use super::server::Reply;
use super::upstream::{Stop, Streaming, Upstream, read_whole};
use crate::bridge::protocol::Size;

/// Says the shell's process ID first, since the Engine API knows only the one
/// outside the container. Then it becomes the best shell there is.
const COMMAND: &str = "echo $$; command -v bash >/dev/null 2>&1 && exec bash; exec sh";
/// The longest text read for a shell that didn't start.
const MAX_REASON: u64 = 4096;

pub struct Shell {
    upstream: Arc<Upstream>,
    container: String,
    exec: String,
    pid: u32,
    over: AtomicBool,
}

/// What a shell that runs is made of.
pub struct Open {
    pub shell: Shell,
    pub output: Box<dyn Read + Send>,
    pub input: Box<dyn Write + Send>,
    pub stop: Stop,
}

pub fn open(upstream: &Arc<Upstream>, body: &Value, size: Size) -> Result<Open, Reply> {
    let container = name(body["container"].as_str())?;
    let exec = create(
        upstream,
        container,
        &json!({
            "AttachStdin": true,
            "AttachStdout": true,
            "AttachStderr": true,
            "Tty": true,
            "Env": ["TERM=xterm-256color"],
            "Cmd": ["/bin/sh", "-c", COMMAND],
        }),
    )?;
    let (source, input) = upstream.attach(
        &format!("/exec/{exec}/start"),
        &json!({ "Detach": false, "Tty": true }),
    )?;
    let Streaming {
        answer,
        mut body,
        stop,
    } = source;
    if answer.status == 409 {
        return Ok(whole(409, read_whole(body)?)).and_then(Err);
    }
    let first = first_line(&mut body);
    let Some(pid) = first
        .trim_end()
        .parse()
        .ok()
        .filter(|_| answer.status == 200)
    else {
        let mut reason = first.into_bytes();
        let _ = body.take(MAX_REASON).read_to_end(&mut reason);
        let reason = String::from_utf8_lossy(&reason);
        let message = serde_json::from_str::<Value>(&reason)
            .ok()
            .and_then(|answer| answer["message"].as_str().map(str::to_owned));
        return Err(Reply::error(
            409,
            format!(
                "The container has no shell, or it didn't start: {}",
                message.as_deref().unwrap_or(&reason).trim()
            ),
        ));
    };
    let shell = Shell {
        upstream: upstream.clone(),
        container: container.to_owned(),
        exec,
        pid,
        over: AtomicBool::new(false),
    };
    shell.resize(size);
    Ok(Open {
        shell,
        output: body,
        input,
        stop,
    })
}

/// Up to the end of the line, and no more: the rest is for the user.
fn first_line(output: &mut impl Read) -> String {
    let mut line = Vec::new();
    let mut byte = [0];
    while line.len() < 64 && line.last() != Some(&b'\n') {
        match output.read(&mut byte) {
            Ok(1) => line.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&line).into_owned()
}

fn create(upstream: &Upstream, container: &str, command: &Value) -> Result<String, Reply> {
    let path = format!("/containers/{container}/exec");
    let (status, body) = upstream.ask("POST", &path, command)?;
    let answer = serde_json::from_slice::<Value>(&body).unwrap_or_default();
    match name(answer["Id"].as_str()) {
        Ok(id) if status == 201 => Ok(id.to_owned()),
        _ if status >= 400 => Err(whole(status, body)),
        _ => Err(Reply::error(502, "The Engine API gave no ID of a command")),
    }
}

impl Shell {
    pub fn resize(&self, size: Size) {
        let path = format!("/exec/{}/resize?h={}&w={}", self.exec, size.rows, size.cols);
        let _ = self.upstream.ask("POST", &path, &Value::Null);
    }

    /// The shell ended by itself.
    pub fn is_over(&self) {
        self.over.store(true, Ordering::Relaxed);
    }

    /// Ends the shell, as when a terminal closes. An engine lets a command go
    /// on without its client, so another command says it.
    pub fn end(&self) {
        if self.over.swap(true, Ordering::Relaxed) {
            return;
        }
        let kill = format!("kill -HUP {}", self.pid);
        let command = json!({ "Cmd": ["/bin/sh", "-c", kill] });
        if let Ok(exec) = create(&self.upstream, &self.container, &command) {
            let path = format!("/exec/{exec}/start");
            let _ = self.upstream.ask("POST", &path, &json!({ "Detach": true }));
        }
    }
}

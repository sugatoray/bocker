//! A shell inside the Bocker VM or a container for the page. What it writes streams back as
//! the answer to one request; what the user types comes in requests of their
//! own. So each part passes the checks of every other request, which the
//! browser's WebSocket couldn't: it sends no key in a header.
//!
//! The guest's agent runs the VM's shell, as it runs commands: as the VM's
//! `bocker` user, who isn't root, but who reaches the folders the VM shares.
//! The Engine API runs the one in a container (see `container_shell.rs`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::container_shell::{self, Open};
use super::server::{Reply, secret};
use super::upstream::{self, Link, Stop, Upstream};
use crate::bridge::client;
use crate::bridge::protocol::{Frame, Hello, Size, VERSION};
use crate::machine::Driver;

/// Each one keeps a connection of the browser, which opens only six to one
/// address for all its tabs.
const MAX_SHELLS: usize = 3;
/// What runs the shell in the guest, whose Bocker has it since 0.35.0.
const COMMAND: &str = "internal-shell";
/// How long the guest may take to say whether it has that.
const ANSWER: std::time::Duration = std::time::Duration::from_secs(5);
/// SIGHUP, as when a terminal closes.
const HANG_UP: u8 = 1;

struct Shell {
    writer: Mutex<Box<dyn Write + Send>>,
    stop: Stop,
    /// `None` for the VM's shell.
    container: Option<container_shell::Shell>,
}

impl Shell {
    fn send(&self, frame: &Frame) -> std::io::Result<()> {
        frame.write_to(&mut *self.writer.lock().unwrap())
    }

    fn input(&self, text: &str) -> std::io::Result<()> {
        if self.container.is_none() {
            return self.send(&Frame::Stdin(text.as_bytes().to_vec()));
        }
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(text.as_bytes())?;
        writer.flush()
    }

    fn resize(&self, size: Size) -> std::io::Result<()> {
        match &self.container {
            Some(shell) => {
                shell.resize(size);
                Ok(())
            }
            None => self.send(&Frame::Resize(size)),
        }
    }

    fn end(&self) {
        if let Some(shell) = &self.container {
            shell.end();
            return (self.stop)();
        }
        // vfkit may not tell the guest that this side left, so say it. A
        // write that is stuck holds the lock; closing ends that one.
        if let Ok(mut writer) = self.writer.try_lock() {
            let _ = Frame::Signal(HANG_UP).write_to(&mut *writer);
        }
        (self.stop)();
    }
}

/// The shells that are open now, by the ID their page got.
#[derive(Default)]
pub struct Shells(Mutex<BTreeMap<String, Arc<Shell>>>);

impl Shells {
    pub fn answer(self: &Arc<Self>, upstream: &Arc<Upstream>, path: &str, body: &[u8]) -> Reply {
        let Ok(body) = serde_json::from_slice::<Value>(body) else {
            return Reply::error(400, "the request needs a JSON object");
        };
        self.act(upstream, path, &body).unwrap_or_else(|no| no)
    }

    fn act(
        self: &Arc<Self>,
        upstream: &Arc<Upstream>,
        path: &str,
        body: &Value,
    ) -> Result<Reply, Reply> {
        let shell = || {
            body["id"]
                .as_str()
                .and_then(|id| self.0.lock().unwrap().get(id).cloned())
                .ok_or_else(ended)
        };
        let done = match path {
            "/api/shell" => {
                let Some(driver) = upstream.machine() else {
                    return Err(Reply::error(404, "there is no Bocker VM here"));
                };
                return self.open(upstream, driver, body);
            }
            "/api/shell/container" => return self.open_container(upstream, body),
            "/api/shell/input" => {
                let Some(text) = body["data"].as_str() else {
                    return Err(Reply::error(400, "data must be text"));
                };
                shell()?.input(text)
            }
            "/api/shell/size" => {
                let size = size(body)?;
                shell()?.resize(size)
            }
            _ => return Err(Reply::error(404, "there is no such action")),
        };
        done.map(|()| Reply::json(200, &json!({})))
            .map_err(|_| ended())
    }

    fn open_container(
        self: &Arc<Self>,
        upstream: &Arc<Upstream>,
        body: &Value,
    ) -> Result<Reply, Reply> {
        let Open {
            shell,
            output,
            input,
            stop,
        } = container_shell::open(upstream, body, size(body)?)?;
        let shell = Arc::new(Shell {
            writer: Mutex::new(input),
            stop,
            container: Some(shell),
        });
        let id = self.keep(&shell)?;
        Ok(self.stream(id, shell, output))
    }

    /// Gives the shell one of the places, or ends it.
    fn keep(&self, shell: &Arc<Shell>) -> Result<String, Reply> {
        let refusal = match secret() {
            Ok(id) => {
                let mut open = self.0.lock().unwrap();
                if open.len() < MAX_SHELLS {
                    open.insert(id.clone(), shell.clone());
                    return Ok(id);
                }
                Reply::error(
                    429,
                    format!("{MAX_SHELLS} shells are open already. Close one first."),
                )
            }
            Err(error) => Reply::error(500, format!("{error:#}")),
        };
        shell.end();
        Err(refusal)
    }

    fn stream(
        self: &Arc<Self>,
        id: String,
        shell: Arc<Shell>,
        reader: Box<dyn Read + Send>,
    ) -> Reply {
        let output = Output {
            reader,
            left: Vec::new().into(),
            id: id.clone(),
            shell: shell.clone(),
            shells: self.clone(),
        };
        Reply::Stream {
            content_type: "application/octet-stream",
            headers: vec![("X-Bocker-Shell", id)],
            body: Box::new(output),
            stop: Arc::new(move || shell.end()),
        }
    }

    fn open(
        self: &Arc<Self>,
        upstream: &Upstream,
        driver: Driver,
        body: &Value,
    ) -> Result<Reply, Reply> {
        let size = size(body)?;
        let agent = upstream.agent()?;
        // Without an answer, opening the shell says what is wrong.
        if client::has_command(&agent, COMMAND, ANSWER) == Some(false) {
            return Err(Reply::error(409, too_old(driver, "has no shell")));
        }
        if body["shareHome"] != true {
            return Err(Reply::json(
                409,
                &json!({ "message": warning(driver), "confirm": "home" }),
            ));
        }
        let failed = |error: &dyn std::fmt::Display| {
            Reply::error(503, format!("The Bocker VM doesn't answer: {error}"))
        };
        let Link {
            reader,
            writer,
            stop,
        } = upstream::open(&agent).map_err(|error| failed(&error))?;
        let shell = Arc::new(Shell {
            writer: Mutex::new(writer),
            stop,
            container: None,
        });
        let id = self.keep(&shell)?;
        // Before the first frame, so that a failure gives the place back.
        let reply = self.stream(id, shell.clone(), reader);
        shell
            .send(&Frame::Hello(Hello {
                version: VERSION,
                argv: vec![COMMAND.into()],
                cwd: None,
                env: BTreeMap::from([("TERM".into(), "xterm-256color".into())]),
                tty: Some(size),
                credentials: false,
            }))
            .map_err(|error| failed(&error))?;
        Ok(reply)
    }
}

fn ended() -> Reply {
    Reply::error(404, "that shell has ended")
}

fn size(body: &Value) -> Result<Size, Reply> {
    let side = |name: &str| {
        body[name]
            .as_u64()
            .filter(|side| (1..=1000).contains(side))
            .map(|side| side as u16)
            .ok_or_else(|| Reply::error(400, "rows and cols are numbers from 1 to 1000"))
    };
    Ok(Size {
        rows: side("rows")?,
        cols: side("cols")?,
    })
}

/// An update of Bocker leaves the VM that runs, or the WSL distribution, as
/// it is. `lack` says what the older Bocker can't do.
pub fn too_old(driver: Driver, lack: &str) -> String {
    match driver {
        Driver::Vfkit => {
            format!(
                "The Bocker VM still runs an older Bocker, from before your last update, which {lack}. To update the VM, stop it and start it again: use the Dashboard, or run `bocker machine stop` and then `bocker machine start`. This stops your running containers. Containers, images and volumes stay."
            )
        }
        Driver::Wsl => {
            format!(
                "The Bocker VM still has an older Bocker, from before your last update, which {lack}. Only a new VM has the current one: `bocker machine rm --force` and then `bocker machine start` make it. This deletes all containers, images and volumes in the VM, so save what you need first."
            )
        }
    }
}

/// What the user says yes to.
fn warning(driver: Driver) -> &'static str {
    match driver {
        Driver::Vfkit => {
            "The VM shares your whole home folder, at the same path as on this computer. Commands in the shell can read, change and delete all your files in it, and Bocker's own data."
        }
        Driver::Wsl => {
            "The VM shares your Windows drives, under /mnt. Commands in the shell can read, change and delete your files on them, and Bocker's own data."
        }
    }
}

/// The shell's output. That of the VM's is in the agent's frames.
struct Output {
    reader: Box<dyn Read + Send>,
    left: std::collections::VecDeque<u8>,
    id: String,
    shell: Arc<Shell>,
    shells: Arc<Shells>,
}

impl Read for Output {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(shell) = &self.shell.container {
            let read = self.reader.read(buffer);
            if let Ok(0) = read {
                shell.is_over();
            }
            return read;
        }
        while self.left.is_empty() {
            match Frame::read_from(&mut self.reader)? {
                Some(Frame::Stdout(data) | Frame::Stderr(data)) => self.left = data.into(),
                Some(Frame::Error(message)) => {
                    self.left = format!("bocker: {message}\r\n").into_bytes().into();
                }
                Some(Frame::Exit(_)) | None => return Ok(0),
                Some(_) => {}
            }
        }
        self.left.read(buffer)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shells.0.lock().unwrap().remove(&self.id);
        self.shell.end();
    }
}

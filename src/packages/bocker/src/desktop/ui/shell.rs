//! A shell inside the Bocker VM for the page. What it writes streams back as
//! the answer to one request; what the user types comes in requests of their
//! own. So each part passes the checks of every other request, which the
//! browser's WebSocket couldn't: it sends no key in a header.
//!
//! The guest's agent runs the shell, as it runs commands: as the VM's
//! `bocker` user, who isn't root, but who reaches the folders the VM shares.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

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
}

impl Shell {
    fn send(&self, frame: &Frame) -> std::io::Result<()> {
        frame.write_to(&mut *self.writer.lock().unwrap())
    }

    fn end(&self) {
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
    pub fn answer(self: &Arc<Self>, upstream: &Upstream, path: &str, body: &[u8]) -> Reply {
        let Some(driver) = upstream.machine() else {
            return Reply::error(404, "there is no Bocker VM here");
        };
        let Ok(body) = serde_json::from_slice::<Value>(body) else {
            return Reply::error(400, "the request needs a JSON object");
        };
        let done = match path {
            "/api/shell" => return self.open(upstream, driver, &body).unwrap_or_else(|no| no),
            "/api/shell/input" => match body["data"].as_str() {
                Some(text) => Frame::Stdin(text.as_bytes().to_vec()),
                None => return Reply::error(400, "data must be text"),
            },
            "/api/shell/size" => match size(&body) {
                Ok(size) => Frame::Resize(size),
                Err(refusal) => return refusal,
            },
            _ => return Reply::error(404, "there is no such action"),
        };
        let shell = body["id"]
            .as_str()
            .and_then(|id| self.0.lock().unwrap().get(id).cloned());
        match shell.map(|shell| shell.send(&done)) {
            Some(Ok(())) => Reply::json(200, &json!({})),
            _ => Reply::error(404, "that shell has ended"),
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
        });
        let id = secret().map_err(|error| Reply::error(500, format!("{error:#}")))?;
        {
            let mut open = self.0.lock().unwrap();
            if open.len() >= MAX_SHELLS {
                (shell.stop)();
                return Err(Reply::error(
                    429,
                    format!("{MAX_SHELLS} shells are open already. Close one first."),
                ));
            }
            open.insert(id.clone(), shell.clone());
        }
        let output = Output {
            reader,
            left: Vec::new().into(),
            id: id.clone(),
            shell: shell.clone(),
            shells: self.clone(),
        };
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
        Ok(Reply::Stream {
            content_type: "application/octet-stream",
            headers: vec![("X-Bocker-Shell", id)],
            body: Box::new(output),
            stop: Arc::new(move || shell.end()),
        })
    }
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

/// The shell's output, unpacked from the agent's frames.
struct Output {
    reader: Box<dyn Read + Send>,
    left: std::collections::VecDeque<u8>,
    id: String,
    shell: Arc<Shell>,
    shells: Arc<Shells>,
}

impl Read for Output {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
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

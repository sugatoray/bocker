//! Where the interface's containers are: the Engine API in the Bocker VM, one
//! named with `--forward`, or on Linux this program's own.

use std::io::{BufReader, Read, Write};
use std::sync::Arc;

use anyhow::{Result, bail};
use serde_json::Value;

use super::server::Reply;
use crate::bridge::client::Address;
use crate::bridge::http::{self, Answer};
use crate::machine::{self, Driver};

/// The Engine API's port in the guest.
const ENGINE_PORT: u32 = 2375;
/// The largest answer read into memory.
const MAX_ANSWER: u64 = 64 << 20;

pub enum Upstream {
    /// This program's Engine API, on the store here.
    #[cfg(engine)]
    Here(std::path::PathBuf),
    At(Address),
    Machine(Driver),
}

type Stop = Arc<dyn Fn() + Send + Sync>;

/// One connection to the Engine API.
struct Link {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    stop: Stop,
}

/// An answer whose body is still arriving.
pub struct Streaming {
    pub answer: Answer,
    pub body: Box<dyn Read + Send>,
    pub stop: Stop,
}

fn unavailable(message: impl Into<String>) -> Reply {
    Reply::error(503, message)
}

impl Upstream {
    pub fn new(forward: Option<&str>) -> Result<Self> {
        if let Some(forward) = forward {
            return match Address::parse(forward) {
                Ok(address @ Address::Unix(_)) if cfg!(unix) => Ok(Self::At(address)),
                _ => bail!("--forward must be unix:///PATH, not {forward:?}"),
            };
        }
        if let Some(driver) = machine::automatic() {
            return driver.map(Self::Machine);
        }
        #[cfg(engine)]
        {
            Ok(Self::Here(crate::store::Store::open()?.root))
        }
        #[cfg(not(engine))]
        bail!("there is no Bocker VM here; name an Engine API with --forward unix:///PATH")
    }

    /// The VM the interface manages, if there is one.
    pub fn machine(&self) -> Option<Driver> {
        match self {
            Self::Machine(driver) => Some(*driver),
            _ => None,
        }
    }

    /// Opens a connection. It never starts the VM: the page asks for this
    /// again and again, and starting is the user's choice.
    fn connect(&self) -> Result<Link, Reply> {
        let address = match self {
            #[cfg(engine)]
            Self::Here(root) => {
                let (near, far) = std::os::unix::net::UnixStream::pair()
                    .map_err(|error| unavailable(error.to_string()))?;
                let root = root.clone();
                std::thread::spawn(move || crate::engine_api::handle(far, &root));
                return link(near).map_err(|error| unavailable(error.to_string()));
            }
            Self::At(address) => address.clone(),
            Self::Machine(driver) => match machine::service(*driver, ENGINE_PORT) {
                Ok(Some(address)) => address,
                Ok(None) => return Err(unavailable("The Bocker VM is stopped")),
                Err(error) => return Err(unavailable(format!("{error:#}"))),
            },
        };
        open(&address)
            .map_err(|error| unavailable(format!("The Engine API doesn't answer: {error}")))
    }

    /// Sends one request and reads the head of the answer.
    pub fn stream(&self, method: &str, path: &str, body: &Value) -> Result<Streaming, Reply> {
        let mut link = self.connect()?;
        let body = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        request.extend(body);
        let mut reader = BufReader::new(link.reader);
        let answer = link
            .writer
            .write_all(&request)
            .and_then(|()| link.writer.flush())
            .and_then(|()| http::read_answer(&mut reader));
        match answer.and_then(|answer| Ok((answer.body(reader)?, answer))) {
            Ok((body, answer)) => Ok(Streaming {
                answer,
                body: Box::new(Held {
                    body,
                    _writer: link.writer,
                    stop: link.stop.clone(),
                }),
                stop: link.stop,
            }),
            Err(error) => {
                (link.stop)();
                Err(Reply::error(
                    502,
                    format!("The Engine API gave no answer: {error}"),
                ))
            }
        }
    }

    /// Sends one request and reads its whole answer.
    pub fn ask(&self, method: &str, path: &str, body: &Value) -> Result<(u16, Vec<u8>), Reply> {
        let Streaming { answer, body, .. } = self.stream(method, path, body)?;
        read_whole(body).map(|bytes| (answer.status, bytes))
    }
}

pub fn read_whole(body: impl Read) -> Result<Vec<u8>, Reply> {
    let mut bytes = Vec::new();
    match body.take(MAX_ANSWER + 1).read_to_end(&mut bytes) {
        Ok(_) if bytes.len() as u64 <= MAX_ANSWER => Ok(bytes),
        Ok(_) => Err(Reply::error(502, "the answer is too large to show")),
        Err(error) => Err(Reply::error(502, format!("the answer broke off: {error}"))),
    }
}

/// An answer's body, with its connection open until it is dropped.
struct Held<R> {
    body: R,
    _writer: Box<dyn Write + Send>,
    stop: Stop,
}

impl<R: Read> Read for Held<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.body.read(buffer)
    }
}

impl<R> Drop for Held<R> {
    fn drop(&mut self) {
        (self.stop)();
    }
}

#[cfg(unix)]
fn open(address: &Address) -> std::io::Result<Link> {
    link(address.connect()?)
}

#[cfg(unix)]
fn link(stream: std::os::unix::net::UnixStream) -> std::io::Result<Link> {
    let closer = stream.try_clone()?;
    Ok(Link {
        reader: Box::new(stream.try_clone()?),
        writer: Box::new(stream),
        stop: Arc::new(move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        }),
    })
}

/// Windows reaches the guest through a wsl.exe for each connection, which
/// ends with it.
#[cfg(not(unix))]
fn open(address: &Address) -> std::io::Result<Link> {
    let (reader, writer, child) = address.open()?.into_parts();
    let child = std::sync::Mutex::new(child);
    Ok(Link {
        reader,
        writer,
        stop: Arc::new(move || {
            if let Some(mut child) = child.lock().unwrap().take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }),
    })
}

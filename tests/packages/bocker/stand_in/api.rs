//! Bocker's Engine API on the socket of a stand-in engine, for the suites of
//! single endpoints. A suite includes it after `stand_in`.
#![allow(dead_code)]

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::stand_in::Engine;

pub struct Api {
    service: Child,
    socket: PathBuf,
}

/// An answer that is read line by line, so that a stream can be left open.
pub struct Answer {
    pub status: u16,
    pub head: String,
    body: BufReader<UnixStream>,
}

impl Answer {
    /// The next JSON document, or `None` at the end of the answer. The lines
    /// between are the sizes of the chunks.
    pub fn next(&mut self) -> Option<Value> {
        loop {
            let mut line = String::new();
            if self.body.read_line(&mut line).unwrap() == 0 {
                return None;
            }
            if line.starts_with(['{', '[']) {
                return Some(serde_json::from_str(&line).unwrap());
            }
        }
    }
}

impl Api {
    pub fn new(engine: &Engine) -> Self {
        let socket = engine.path("docker.sock");
        let service = engine
            .command(&["system", "service", "--host"])
            .arg(format!("unix://{}", socket.display()))
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "the service didn't start");
            thread::sleep(Duration::from_millis(20));
        }
        Self { service, socket }
    }

    pub fn send(&self, method: &str, path: &str, body: &str) -> Answer {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut body = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(body.read_line(&mut head).unwrap() > 0, "no answer");
        }
        Answer {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head,
            body,
        }
    }

    pub fn open(&self, path: &str) -> Answer {
        self.send("GET", path, "")
    }

    /// The document of a successful `GET`.
    pub fn get(&self, path: &str) -> Value {
        let mut answer = self.open(path);
        let document = answer.next().unwrap();
        assert_eq!(answer.status, 200, "{path}: {document}");
        document
    }

    /// The installed Docker client with this service as its host, or `None`.
    pub fn docker(&self, args: &[&str]) -> Option<Command> {
        let docker = std::env::var("BOCKER_TEST_DOCKER").unwrap_or_else(|_| "docker".into());
        Command::new(&docker).arg("--version").output().ok()?;
        let mut command = Command::new(docker);
        command
            .args(args)
            .env("DOCKER_HOST", format!("unix://{}", self.socket.display()))
            .env("DOCKER_CONFIG", self.socket.with_extension("config"))
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_API_VERSION");
        Some(command)
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}

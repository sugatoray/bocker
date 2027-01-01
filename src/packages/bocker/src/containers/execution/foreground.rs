//! A foreground run without a monitor: its client shows the output, stores it
//! and passes signals on.

use std::{
    io::{self, ErrorKind, Read, Write},
    path::Path,
    process::{Child, ExitStatus},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread,
    time::Instant,
};

use anyhow::{Context, Result};

use super::{
    ATTACH_INTERVAL, OUTPUT_DRAIN_TIMEOUT, proxy, read_pid,
    streams::{STDERR, STDOUT, Sink},
    terminal,
};
use crate::store::Store;

/// As many requests to end as make the client give up, as in Docker.
const LAST_REQUEST: usize = 3;

/// Shows and stores the runtime's output. Each stream reports its end.
pub(super) fn show(runtime: &mut Child, sink: &Sink) -> Result<Receiver<()>> {
    let (done, finished) = channel();
    let stdout = runtime.stdout.take().context("missing stdout")?;
    let stderr = runtime.stderr.take().context("missing stderr")?;
    let (stdout_sink, stdout_done) = (sink.clone(), done.clone());
    thread::spawn(move || {
        copy(stdout, io::stdout(), &stdout_sink, STDOUT);
        let _ = stdout_done.send(());
    });
    let stderr_sink = sink.clone();
    thread::spawn(move || {
        copy(stderr, io::stderr(), &stderr_sink, STDERR);
        let _ = done.send(());
    });
    Ok(finished)
}

/// Copies a stream until its end, or until nobody reads the client's output:
/// the workload then finds its own output closed.
fn copy(mut source: impl Read, mut target: impl Write, sink: &Sink, stream: u8) {
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        // A full disk must not stop the workload.
        let _ = sink.write(stream, &buffer[..count]);
        let shown = target.write_all(&buffer[..count]);
        if shown.and_then(|()| target.flush()).is_err() {
            break;
        }
    }
    let _ = sink.end(stream);
}

impl Store {
    /// Waits for the workload and its output, and meanwhile passes on signals
    /// and, with a terminal, the size of the client's window.
    pub(super) fn wait_foreground(
        &self,
        name: &str,
        execution: &Path,
        mut runtime: Child,
        finished: Receiver<()>,
        tty: bool,
        bundle: &Path,
    ) -> Result<ExitStatus> {
        let (mut requests, mut waiting, mut resized) = (0, Vec::new(), None);
        let mut open = 2;
        let status = loop {
            if let Some(status) = runtime.try_wait()? {
                super::super::namespaces::end_processes(bundle);
                break status;
            }
            for signal in proxy::take() {
                if matches!(signal, "INT" | "TERM") {
                    requests += 1;
                }
                waiting.push(signal);
            }
            if requests >= LAST_REQUEST {
                eprintln!("got {requests} SIGTERM/SIGINTs, forcefully exiting");
                std::process::exit(1);
            }
            // A signal from before the start waits for the workload.
            if !waiting.is_empty()
                && self
                    .state(name)
                    .is_ok_and(|state| state["status"] == "running")
            {
                for signal in waiting.drain(..) {
                    // The workload can end at any time.
                    let _ = self.kill(name, signal);
                }
            }
            if tty
                && let Some(pid) = read_pid(execution)?
                && (resized != Some(pid) || terminal::window_changed())
            {
                terminal::resize(pid);
                resized = Some(pid);
            }
            // The end of the output is mostly the end of the workload too.
            match finished.recv_timeout(ATTACH_INTERVAL) {
                Ok(()) => open -= 1,
                Err(RecvTimeoutError::Disconnected) => thread::sleep(ATTACH_INTERVAL),
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // A background process can keep the output open.
        let deadline = Instant::now() + OUTPUT_DRAIN_TIMEOUT;
        while open > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if finished.recv_timeout(remaining).is_err() {
                break;
            }
            open -= 1;
        }
        Ok(status)
    }
}

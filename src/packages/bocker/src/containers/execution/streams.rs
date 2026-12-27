//! Stored container output that keeps stdout and stderr apart.
//!
//! The detached monitor appends Docker-style multiplexed frames to
//! `output.frames`: an eight-byte header (stream ID, three zero bytes and a
//! big-endian payload length) followed by the payload. Containers launched by
//! older releases kept a raw combined `output.log`, which readers still replay
//! as stdout before any frames.

use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(crate) const FRAMES: &str = "output.frames";
const LEGACY: &str = "output.log";
pub(crate) const STDOUT: u8 = 1;
pub(crate) const STDERR: u8 = 2;
const HEADER: usize = 8;
const CHUNK: usize = 32 * 1024;

fn frame(stream: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HEADER + payload.len());
    frame.extend_from_slice(&[stream, 0, 0, 0]);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// Appends whole frames from several threads to one output file.
#[derive(Clone)]
pub(crate) struct Sink(Arc<Mutex<File>>);

impl Sink {
    pub(crate) fn new(file: File) -> Self {
        Self(Arc::new(Mutex::new(file)))
    }

    pub(crate) fn write(&self, stream: u8, payload: &[u8]) -> io::Result<()> {
        if payload.is_empty() {
            return Ok(());
        }
        // A single append per frame keeps headers and payloads together.
        let mut file = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        file.write_all(&frame(stream, payload))
    }

    /// Copies a pipe into frames until the writer side closes.
    pub(crate) fn pump(&self, stream: u8, mut source: impl Read) -> io::Result<()> {
        let mut buffer = vec![0; CHUNK];
        loop {
            match source.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(n) => self.write(stream, &buffer[..n])?,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

fn open_existing(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Reads stored output incrementally and routes each frame to its stream.
pub(crate) struct Follower {
    frames_path: PathBuf,
    legacy: Option<File>,
    frames: Option<File>,
    pending: Vec<u8>,
}

impl Follower {
    /// Opens stored output from the beginning. Returns `None` when the
    /// container never ran detached.
    pub(crate) fn open(bundle: &Path) -> io::Result<Option<Self>> {
        let frames_path = bundle.join(FRAMES);
        let legacy = open_existing(&bundle.join(LEGACY))?;
        let frames = open_existing(&frames_path)?;
        if legacy.is_none() && frames.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            frames_path,
            legacy,
            frames,
            pending: Vec::new(),
        }))
    }

    /// Opens stored output positioned after everything already written, on a
    /// frame boundary.
    pub(crate) fn at_end(bundle: &Path) -> io::Result<Self> {
        let mut follower = Self::open(bundle)?.unwrap_or_else(|| Self {
            frames_path: bundle.join(FRAMES),
            legacy: None,
            frames: None,
            pending: Vec::new(),
        });
        if let Some(legacy) = &mut follower.legacy {
            legacy.seek(SeekFrom::End(0))?;
        }
        if let Some(frames) = &mut follower.frames {
            skip_complete_frames(frames)?;
        }
        Ok(follower)
    }

    /// Writes all output that has arrived since the previous call.
    pub(crate) fn drain(
        &mut self,
        stdout: &mut impl Write,
        stderr: &mut impl Write,
    ) -> io::Result<()> {
        if let Some(legacy) = &mut self.legacy {
            io::copy(legacy, stdout)?;
        }
        if self.frames.is_none() {
            // A legacy container that is started again begins writing frames.
            self.frames = open_existing(&self.frames_path)?;
        }
        if let Some(frames) = &mut self.frames {
            frames.read_to_end(&mut self.pending)?;
        }
        let mut offset = 0;
        while let Some((stream, length)) = header(&self.pending[offset..]) {
            let end = offset + HEADER + length;
            if end > self.pending.len() {
                break;
            }
            let payload = &self.pending[offset + HEADER..end];
            match stream {
                STDERR => stderr.write_all(payload)?,
                _ => stdout.write_all(payload)?,
            }
            offset = end;
        }
        self.pending.drain(..offset);
        stdout.flush()?;
        stderr.flush()
    }
}

fn header(bytes: &[u8]) -> Option<(u8, usize)> {
    let header: &[u8; HEADER] = bytes.get(..HEADER)?.try_into().ok()?;
    let length = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    Some((header[0], length as usize))
}

/// Moves past complete frames. A frame still being appended is left unread so
/// that the follower stays aligned with the frame headers.
fn skip_complete_frames(file: &mut File) -> io::Result<()> {
    let size = file.metadata()?.len();
    let mut position = 0u64;
    let mut buffer = [0; HEADER];
    loop {
        if position + HEADER as u64 > size {
            break;
        }
        file.seek(SeekFrom::Start(position))?;
        file.read_exact(&mut buffer)?;
        let (_, length) = header(&buffer).expect("complete header");
        let end = position + (HEADER + length) as u64;
        if end > size {
            break;
        }
        position = end;
    }
    file.seek(SeekFrom::Start(position))?;
    Ok(())
}

/// Opens the frame file that a new detached execution appends to.
pub(crate) fn create(bundle: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(bundle.join(FRAMES))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follower_starts_after_complete_frames_and_waits_for_a_partial_one() {
        let bundle = tempfile::tempdir().unwrap();
        let sink = Sink::new(create(bundle.path()).unwrap());
        sink.write(STDOUT, b"old").unwrap();
        let partial = frame(STDERR, b"new");
        let mut file = create(bundle.path()).unwrap();
        file.write_all(&partial[..5]).unwrap();

        let mut follower = Follower::at_end(bundle.path()).unwrap();
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        follower.drain(&mut stdout, &mut stderr).unwrap();
        assert!(stdout.is_empty() && stderr.is_empty());

        file.write_all(&partial[5..]).unwrap();
        sink.write(STDOUT, b"next").unwrap();
        follower.drain(&mut stdout, &mut stderr).unwrap();
        assert_eq!(
            (stdout.as_slice(), stderr.as_slice()),
            (&b"next"[..], &b"new"[..])
        );
    }
}

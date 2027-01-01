//! Stored container output that keeps stdout and stderr apart.
//!
//! The detached monitor appends Docker-style multiplexed frames to
//! `output.frames`: an eight-byte header (stream ID, three zero bytes and a
//! big-endian payload length) followed by the payload. The first of the three
//! bytes is 1 when the payload starts with the time it was written: eight
//! bytes, big-endian, in nanoseconds since 1970. A timed frame without more is
//! the end of its stream in one run. Releases before 0.37.0 wrote no times.
//! Containers launched by even older ones kept a raw combined `output.log`,
//! which readers still replay as stdout before any frames.

use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::containers::log_driver::Limits;

pub(crate) const FRAMES: &str = "output.frames";
const LEGACY: &str = "output.log";
pub(crate) const STDOUT: u8 = 1;
pub(crate) const STDERR: u8 = 2;
const HEADER: usize = 8;
/// The longest part of a line that one file takes beyond its size, so that
/// old lines go as a whole.
const LONGEST: u64 = 16 * 1024;
const CHUNK: usize = 32 * 1024;
/// How much of the stored output a reader holds at once.
const BLOCK: u64 = 1024 * 1024;
const TIMED: u8 = 1;
const TIME: usize = 8;
/// How much of the standard error a sink remembers.
const ERRORS: usize = 16 * 1024;

fn frame(stream: u8, nanos: u64, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HEADER + TIME + payload.len());
    frame.extend_from_slice(&[stream, TIMED, 0, 0]);
    frame.extend_from_slice(&((TIME + payload.len()) as u32).to_be_bytes());
    frame.extend_from_slice(&nanos.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// A piece of stored output.
pub(crate) struct Piece<'a> {
    pub stream: u8,
    /// Nanoseconds since 1970, unless an older release wrote it.
    pub time: Option<u64>,
    /// Empty at the end of the stream in one run.
    pub bytes: &'a [u8],
}

/// Appends whole frames from several threads to one output file.
#[derive(Clone)]
pub(crate) struct Sink(Arc<Mutex<Target>>);

struct Target {
    /// None when nobody needs the output later.
    output: Option<Output>,
    /// The start of the standard error, where youki says why a container
    /// can't start.
    errors: Vec<u8>,
}

/// The current file, and how large it and its older ones may get.
struct Output {
    bundle: PathBuf,
    file: File,
    size: u64,
    limits: Limits,
}

/// The older files of a container, which have a number after the name of the
/// current one. They keep it, so that a reader can find the next.
fn rotated(bundle: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let entries = match fs::read_dir(bundle) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let number = name
            .to_str()
            .and_then(|name| name.strip_prefix(FRAMES)?.strip_prefix('.')?.parse().ok());
        files.extend(number.map(|number| (number, entry.path())));
    }
    files.sort();
    Ok(files)
}

impl Output {
    fn open(bundle: &Path, limits: Limits) -> io::Result<Self> {
        let file = create(bundle)?;
        Ok(Self {
            bundle: bundle.to_owned(),
            size: file.metadata()?.len(),
            file,
            limits,
        })
    }

    /// Begins another file, and removes the oldest beyond the limit.
    fn rotate(&mut self) -> io::Result<()> {
        let mut older = rotated(&self.bundle)?;
        let number = older.last().map_or(1, |(number, _)| number + 1);
        let current = self.bundle.join(FRAMES);
        let old = self.bundle.join(format!("{FRAMES}.{number}"));
        fs::rename(&current, &old)?;
        self.file = create(&self.bundle)?;
        self.size = 0;
        older.push((number, old));
        let excess = older.len().saturating_sub(self.limits.files - 1);
        for (_, path) in &older[..excess] {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    /// How much of the payload goes into the current file, mostly up to the
    /// end of a line.
    fn part(&self, payload: &[u8]) -> usize {
        let Some(limit) = self.limits.size else {
            return payload.len();
        };
        let room = limit.saturating_sub(self.size + (HEADER + TIME) as u64) as usize;
        if payload.len() <= room {
            return payload.len();
        }
        let end = |bytes: &[u8]| bytes.iter().rposition(|byte| *byte == b'\n');
        if let Some(end) = end(&payload[..room]) {
            return end + 1;
        }
        if let Some(end) = payload.iter().position(|byte| *byte == b'\n') {
            return end + 1;
        }
        payload.len()
    }

    fn append(&mut self, stream: u8, nanos: u64, mut payload: &[u8]) -> io::Result<()> {
        loop {
            let (now, later) = payload.split_at(self.part(payload));
            let frame = frame(stream, nanos, now);
            self.file.write_all(&frame)?;
            self.size += frame.len() as u64;
            payload = later;
            let full = self.limits.size.is_some_and(|limit| {
                let line_ends = now.ends_with(b"\n");
                (!later.is_empty() || self.size + (HEADER + TIME) as u64 >= limit)
                    && (line_ends || self.size >= limit.saturating_add(LONGEST))
            });
            if full {
                // Without another file, the output goes on in this one.
                let _ = self.rotate();
            }
            if payload.is_empty() {
                return Ok(());
            }
        }
    }
}

impl Sink {
    /// Stores the output, and lets readers follow it.
    pub(crate) fn open(bundle: &Path, limits: Limits) -> io::Result<Self> {
        Ok(Self::new(Some(Output::open(bundle, limits)?)))
    }

    /// Stores nothing.
    pub(crate) fn discard() -> Self {
        Self::new(None)
    }

    fn new(output: Option<Output>) -> Self {
        Self(Arc::new(Mutex::new(Target {
            output,
            errors: Vec::new(),
        })))
    }

    /// Removes the output of a run that is not to be kept. Who follows it has
    /// the file open, and can still read its rest.
    pub(crate) fn finish(&self) -> io::Result<()> {
        let mut target = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(output) = target.output.as_mut().filter(|output| !output.limits.keep) else {
            return Ok(());
        };
        output.limits.files = 1;
        output.rotate()
    }

    pub(crate) fn write(&self, stream: u8, payload: &[u8]) -> io::Result<()> {
        if payload.is_empty() {
            return Ok(());
        }
        self.append(stream, payload)
    }

    /// The start of what was written to the standard error.
    pub(crate) fn errors(&self) -> String {
        let target = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        String::from_utf8_lossy(&target.errors).into_owned()
    }

    /// Records that a run writes no more to the stream.
    pub(crate) fn end(&self, stream: u8) -> io::Result<()> {
        self.append(stream, &[])
    }

    fn append(&self, stream: u8, payload: &[u8]) -> io::Result<()> {
        // The time is taken under the lock, so that it never goes back. A
        // single append per frame keeps headers and payloads together.
        let mut target = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        if stream == STDERR {
            let room = ERRORS.saturating_sub(target.errors.len());
            let start = &payload[..payload.len().min(room)];
            target.errors.extend_from_slice(start);
        }
        match &mut target.output {
            Some(output) => output.append(stream, now.as_nanos() as u64, payload),
            None => Ok(()),
        }
    }

    /// Copies a pipe into frames until the writer side closes.
    pub(crate) fn pump(&self, stream: u8, mut source: impl Read) -> io::Result<()> {
        let mut buffer = vec![0; CHUNK];
        loop {
            match source.read(&mut buffer) {
                Ok(0) => return self.end(stream),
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
    bundle: PathBuf,
    legacy: Option<File>,
    frames: Option<File>,
    pending: Vec<u8>,
}

/// The file after the older one with this number, or the first of all.
fn next_file(bundle: &Path, after: Option<u64>) -> io::Result<Option<File>> {
    let next = || -> io::Result<_> {
        let mut files = rotated(bundle)?.into_iter();
        Ok(files.find(|(number, _)| after.is_none_or(|after| *number > after)))
    };
    loop {
        if let Some((_, path)) = next()? {
            match open_existing(&path)? {
                Some(file) => return Ok(Some(file)),
                // It was the oldest, and is gone now.
                None => continue,
            }
        }
        let current = open_existing(&bundle.join(FRAMES))?;
        // The file that was the current one may have a number by now.
        let Some((_, path)) = next()? else {
            return Ok(current);
        };
        if let Some(file) = current
            && is_at(&file, &path)?
        {
            return Ok(Some(file));
        }
    }
}

/// Whether an open file is the one at this path.
fn is_at(file: &File, path: &Path) -> io::Result<bool> {
    let open = file.metadata()?;
    match fs::metadata(path) {
        Ok(entry) => Ok((entry.dev(), entry.ino()) == (open.dev(), open.ino())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl Follower {
    /// Opens stored output from the beginning. Returns `None` when the
    /// container never ran detached.
    pub(crate) fn open(bundle: &Path) -> io::Result<Option<Self>> {
        let legacy = open_existing(&bundle.join(LEGACY))?;
        let frames = next_file(bundle, None)?;
        if legacy.is_none() && frames.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            bundle: bundle.to_owned(),
            legacy,
            frames,
            pending: Vec::new(),
        }))
    }

    /// Opens stored output positioned after everything already written, on a
    /// frame boundary.
    pub(crate) fn at_end(bundle: &Path) -> io::Result<Self> {
        let mut frames = open_existing(&bundle.join(FRAMES))?;
        // The writer may be between two files.
        while frames.is_none() && !rotated(bundle)?.is_empty() {
            frames = open_existing(&bundle.join(FRAMES))?;
        }
        let mut follower = Self {
            bundle: bundle.to_owned(),
            legacy: open_existing(&bundle.join(LEGACY))?,
            frames,
            pending: Vec::new(),
        };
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
        self.read(|piece| match piece.stream {
            STDERR => stderr.write_all(piece.bytes),
            _ => stdout.write_all(piece.bytes),
        })?;
        stdout.flush()?;
        stderr.flush()
    }

    /// Hands over all output that has arrived since the previous call.
    pub(crate) fn read(&mut self, mut each: impl FnMut(Piece) -> io::Result<()>) -> io::Result<()> {
        if let Some(legacy) = &mut self.legacy {
            let mut buffer = vec![0; CHUNK];
            loop {
                let count = legacy.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                each(Piece {
                    stream: STDOUT,
                    time: None,
                    bytes: &buffer[..count],
                })?;
            }
        }
        if self.frames.is_none() {
            // A legacy container that is started again begins writing frames.
            self.frames = next_file(&self.bundle, None)?;
        }
        while let Some(frames) = &mut self.frames {
            // Before the rest is read: nothing is added to an older file.
            let current = self.bundle.join(FRAMES);
            let done = current.exists() && !is_at(frames, &current)?;
            Self::read_file(frames, &mut self.pending, &mut each)?;
            if !done {
                break;
            }
            let mut number = None;
            for (older, path) in rotated(&self.bundle)? {
                if is_at(frames, &path)? {
                    number = Some(older);
                }
            }
            self.pending.clear();
            self.frames = next_file(&self.bundle, number)?;
        }
        Ok(())
    }

    fn read_file(
        frames: &mut File,
        pending: &mut Vec<u8>,
        each: &mut impl FnMut(Piece) -> io::Result<()>,
    ) -> io::Result<()> {
        while frames.take(BLOCK).read_to_end(pending)? > 0 {
            let mut offset = 0;
            while let Some((stream, timed, length)) = header(&pending[offset..]) {
                let start = offset + HEADER;
                let Some(payload) = pending.get(start..start + length) else {
                    break;
                };
                offset = start + length;
                let (time, bytes) = match payload.split_first_chunk::<TIME>() {
                    Some((time, bytes)) if timed => (Some(u64::from_be_bytes(*time)), bytes),
                    _ => (None, payload),
                };
                each(Piece {
                    stream,
                    time,
                    bytes,
                })?;
            }
            pending.drain(..offset);
        }
        Ok(())
    }
}

/// The stream of a frame, whether it has a time, and its length.
fn header(bytes: &[u8]) -> Option<(u8, bool, usize)> {
    let header: &[u8; HEADER] = bytes.get(..HEADER)?.try_into().ok()?;
    let length = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    Some((header[0], header[1] == TIMED, length as usize))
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
        let (_, _, length) = header(&buffer).expect("complete header");
        let end = position + (HEADER + length) as u64;
        if end > size {
            break;
        }
        position = end;
    }
    file.seek(SeekFrom::Start(position))?;
    Ok(())
}

/// Opens the current file to append to it.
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
        let limits = Limits {
            size: None,
            files: 1,
            keep: true,
        };
        let sink = Sink::open(bundle.path(), limits).unwrap();
        sink.write(STDOUT, b"old").unwrap();
        let partial = frame(STDERR, 1, b"new");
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

    fn lines(follower: &mut Follower) -> String {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        follower.drain(&mut stdout, &mut stderr).unwrap();
        String::from_utf8(stdout).unwrap()
    }

    #[test]
    fn a_follower_reads_each_line_once_while_the_files_change() {
        let bundle = tempfile::tempdir().unwrap();
        let limits = Limits {
            size: Some(100),
            files: 3,
            keep: true,
        };
        let sink = Sink::open(bundle.path(), limits).unwrap();
        let mut follower = Follower::at_end(bundle.path()).unwrap();
        let (mut written, mut seen) = (String::new(), String::new());
        for number in 0..60 {
            let line = format!("line {number}\n");
            sink.write(STDOUT, line.as_bytes()).unwrap();
            written += &line;
            if number % 4 == 0 {
                seen += &lines(&mut follower);
            }
        }
        seen += &lines(&mut follower);
        assert_eq!(seen, written);

        // Only the last ones are left, from the start of a line.
        let left = lines(&mut Follower::open(bundle.path()).unwrap().unwrap());
        assert!(
            written.ends_with(&left) && left.starts_with("line "),
            "{left}"
        );
        assert!((50..300).contains(&left.len()), "{left}");
        assert_eq!(rotated(bundle.path()).unwrap().len(), 2);

        // A reader that was too slow goes on with the oldest that is left.
        let mut slow = Follower::open(bundle.path()).unwrap().unwrap();
        for number in 60..120 {
            sink.write(STDOUT, format!("line {number}\n").as_bytes())
                .unwrap();
        }
        assert!(lines(&mut slow).ends_with("line 119\n"));
    }

    #[test]
    fn a_large_write_is_cut_at_the_ends_of_lines() {
        let bundle = tempfile::tempdir().unwrap();
        let limits = Limits {
            size: Some(1000),
            files: 2,
            keep: true,
        };
        let sink = Sink::open(bundle.path(), limits).unwrap();
        let text: String = (0..5000).map(|number| format!("line {number}\n")).collect();
        sink.write(STDOUT, text.as_bytes()).unwrap();
        let left = lines(&mut Follower::open(bundle.path()).unwrap().unwrap());
        assert!(text.ends_with(&left) && left.starts_with("line "));
        assert!((900..2100).contains(&left.len()), "{}", left.len());

        // Output without lines does not grow without end either.
        for _ in 0..100 {
            sink.write(STDOUT, &[b'x'; 1000]).unwrap();
        }
        let size = |path: PathBuf| fs::metadata(path).unwrap().len();
        assert!(size(bundle.path().join(FRAMES)) < 20_000);
    }

    #[test]
    fn output_that_is_not_kept_still_reaches_who_follows_it() {
        let bundle = tempfile::tempdir().unwrap();
        let limits = Limits {
            size: Some(1000),
            files: 2,
            keep: false,
        };
        let sink = Sink::open(bundle.path(), limits).unwrap();
        let mut follower = Follower::at_end(bundle.path()).unwrap();
        sink.write(STDOUT, b"secret\n").unwrap();
        sink.finish().unwrap();
        assert_eq!(lines(&mut follower), "secret\n");
        let mut later = Follower::open(bundle.path()).unwrap().unwrap();
        assert_eq!(lines(&mut later), "");
        assert!(rotated(bundle.path()).unwrap().is_empty());
    }
}

use anyhow::{Result, bail};
use std::io::{self, IsTerminal, Read, Write};

pub(crate) fn keys(spec: &str) -> Result<Vec<u8>> {
    spec.split(',')
        .map(|part| {
            let byte = match part.as_bytes() {
                [b] if b.is_ascii_graphic() => *b,
                _ => match part.strip_prefix("ctrl-").map(str::as_bytes) {
                    Some([ch @ (b'a'..=b'z' | b'A'..=b'Z' | b'@' | b'['..=b'_')]) => ch & 31,
                    Some(b"space") => 0,
                    _ => bail!("invalid detach key {part:?}"),
                },
            };
            Ok(byte)
        })
        .collect()
}

/// Opens the input of a workload, or none if it takes none or has exited.
pub(super) fn open_input(path: &std::path::Path) -> io::Result<Option<std::fs::File>> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    // Opening must not hang if the workload just exited.
    let pipe = match std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Nothing has the other end open anymore.
        Err(error) if error.raw_os_error() == Some(libc::ENXIO) => return Ok(None),
        result => result?,
    };
    // Once connected, let the reader apply backpressure to this client.
    if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(pipe))
}

pub(in crate::containers) struct RawInput(libc::termios);
impl RawInput {
    pub(in crate::containers) fn enter() -> io::Result<Option<Self>> {
        if !io::stdin().is_terminal() {
            return Ok(None);
        }
        let mut original = std::mem::MaybeUninit::uninit();
        // tcgetattr writes the entire structure on success.
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, original.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let original = unsafe { original.assume_init() };
        let mut raw = original;
        unsafe { libc::cfmakeraw(&mut raw) };
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(Self(original)))
    }
}
impl Drop for RawInput {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0);
        }
    }
}

// Preserve a possible prefix across reads, even for overlapping key sequences.
// A closed client stdin leaves the output side of the attachment connected.
pub(super) fn forward(output: impl Write, keys: &[u8]) -> io::Result<bool> {
    forward_from(io::stdin().lock(), output, keys)
}

/// Copies input to output until the input ends or the workload closes its
/// side (false), or the input carries the detach keys (true), which are not
/// forwarded.
pub(crate) fn forward_from(input: impl Read, output: impl Write, keys: &[u8]) -> io::Result<bool> {
    match copy_until(input, output, keys) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        result => result,
    }
}

fn copy_until(mut input: impl Read, mut output: impl Write, keys: &[u8]) -> io::Result<bool> {
    if keys.is_empty() {
        io::copy(&mut input, &mut output)?;
        return Ok(false);
    }
    let mut buffer = [0; 4096];
    let mut pending = Vec::new();
    let mut ready = Vec::with_capacity(buffer.len());
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            output.write_all(&pending)?;
            return Ok(false);
        }
        ready.clear();
        for &b in &buffer[..n] {
            pending.push(b);
            while !keys.starts_with(&pending) {
                ready.push(pending.remove(0));
            }
            if pending == keys {
                output.write_all(&ready)?;
                return Ok(true);
            }
        }
        output.write_all(&ready)?;
    }
}

static WINDOW_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn record_window_change(_: i32) {
    WINDOW_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Records SIGWINCH so the client can resize the workload terminal.
pub(in crate::containers) fn watch_window() -> io::Result<()> {
    let handler = record_window_change as *const () as libc::sighandler_t;
    if unsafe { libc::signal(libc::SIGWINCH, handler) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(in crate::containers) fn window_changed() -> bool {
    WINDOW_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

pub(in crate::containers) fn client_window() -> Option<libc::winsize> {
    [libc::STDIN_FILENO, libc::STDOUT_FILENO]
        .into_iter()
        .find_map(|fd| {
            let mut size: libc::winsize = unsafe { std::mem::zeroed() };
            (unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) } == 0
                && size.ws_row > 0
                && size.ws_col > 0)
                .then_some(size)
        })
}

/// Applies the client window size to the workload's terminal. The kernel then
/// signals the workload with SIGWINCH. The rootless workload runs as the
/// invoking user, so its terminal is reachable through procfs. Like Docker,
/// treat a failed resize as non-fatal.
/// Sets the terminal size of a process whose input is a terminal.
pub(super) fn set_size(pid: i32, rows: u16, columns: u16) {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let size = libc::winsize {
        ws_row: rows,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if let Ok(terminal) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(format!("/proc/{pid}/fd/0"))
    {
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) };
    }
}

pub(super) fn resize(pid: i32) {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let Some(size) = client_window() else {
        return;
    };
    let Ok(terminal) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(format!("/proc/{pid}/fd/0"))
    else {
        return;
    };
    unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) };
}

#[cfg(test)]
mod tests {
    use super::{forward_from, open_input};
    use std::os::unix::ffi::OsStrExt;

    // As with `run -it IMAGE true`, which can end before the client connects.
    #[test]
    fn a_finished_workload_takes_no_input() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("stdin");
        assert!(open_input(&path).unwrap().is_none());
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(open_input(&path).unwrap().is_none());
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(open_input(&path).unwrap().is_some());
    }

    // The workload can exit, closing its input, before the client's ends.
    #[test]
    fn input_for_a_finished_workload_is_dropped() {
        for keys in [&b""[..], b"\x10\x11"] {
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            assert!(!forward_from(&b"late input"[..], writer, keys).unwrap());
        }
    }
}

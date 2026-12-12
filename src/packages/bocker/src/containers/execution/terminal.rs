use anyhow::{Result, bail};
use std::io::{self, IsTerminal, Read, Write};

pub(super) fn keys(spec: &str) -> Result<Vec<u8>> {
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

pub(super) struct RawInput(libc::termios);
impl RawInput {
    pub(super) fn enter() -> io::Result<Option<Self>> {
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
pub(super) fn forward(mut output: impl Write, keys: &[u8]) -> io::Result<bool> {
    let mut input = io::stdin().lock();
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

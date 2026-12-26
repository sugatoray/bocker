//! Named pipes, where Docker tools on Windows find an engine
//! (`npipe:////./pipe/NAME`). Each pipe instance serves one connection.
//! Reads and writes are overlapped, because synchronous I/O on one pipe
//! handle is serialised: a read waiting for the client would hold back the
//! replies a relay has to write meanwhile.

use std::io::{self, Read, Write};
use std::ptr;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
    ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::CreateEventW;

struct Handle(HANDLE);

// The handle is used from a reading and a writing thread, each with its own
// OVERLAPPED, which Windows allows.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// `npipe:////./pipe/NAME` (Docker's spelling) as `\\.\pipe\NAME`.
pub fn path(address: &str) -> Option<String> {
    let name = address.strip_prefix("npipe:////./pipe/")?;
    (!name.is_empty() && !name.contains(['/', '\\'])).then(|| format!(r"\\.\pipe\{name}"))
}

/// One instance of a named pipe, served to one client.
#[derive(Clone)]
pub struct Pipe {
    handle: Arc<Handle>,
}

impl Pipe {
    /// Creates an instance of the pipe at `path`. The first instance fails
    /// if another program already serves that name. Only this computer's
    /// programs can connect.
    pub fn create(path: &str, first: bool) -> io::Result<Self> {
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Pipe {
            handle: Arc::new(Handle(handle)),
        })
    }

    /// Waits for a client to connect.
    pub fn accept(&self) -> io::Result<()> {
        let event = Event::new()?;
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = event.0;
        if unsafe { ConnectNamedPipe(self.handle.0, &mut overlapped) } != 0 {
            return Ok(());
        }
        match unsafe { GetLastError() } {
            ERROR_PIPE_CONNECTED => Ok(()),
            ERROR_IO_PENDING => self.finish(&overlapped).map(|_| ()),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    /// Stops a read or write another thread is waiting on.
    pub fn cancel(&self) {
        unsafe { CancelIoEx(self.handle.0, ptr::null()) };
    }

    fn finish(&self, overlapped: &OVERLAPPED) -> io::Result<u32> {
        let mut done = 0;
        if unsafe { GetOverlappedResult(self.handle.0, overlapped, &mut done, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(done)
    }
}

/// Whether an error means the other end is gone (or this one cancelled).
fn closed(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error().map(|code| code as u32),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_OPERATION_ABORTED)
    )
}

impl Read for &Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let event = Event::new()?;
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = event.0;
        let length = buffer.len().min(u32::MAX as usize) as u32;
        let started = unsafe {
            ReadFile(
                self.handle.0,
                buffer.as_mut_ptr(),
                length,
                ptr::null_mut(),
                &mut overlapped,
            )
        };
        if started == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return if closed(&error) { Ok(0) } else { Err(error) };
            }
        }
        match self.finish(&overlapped) {
            Ok(read) => Ok(read as usize),
            Err(error) if closed(&error) => Ok(0),
            Err(error) => Err(error),
        }
    }
}

impl Write for &Pipe {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let event = Event::new()?;
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = event.0;
        let length = buffer.len().min(u32::MAX as usize) as u32;
        let started = unsafe {
            WriteFile(
                self.handle.0,
                buffer.as_ptr(),
                length,
                ptr::null_mut(),
                &mut overlapped,
            )
        };
        if started == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
        }
        self.finish(&overlapped).map(|written| written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for Pipe {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (&*self).write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A manual-reset event for one overlapped operation.
struct Event(HANDLE);

impl Event {
    fn new() -> io::Result<Self> {
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Event(event))
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_pipe_addresses_name_local_pipes() {
        assert_eq!(
            path("npipe:////./pipe/bocker_engine").as_deref(),
            Some(r"\\.\pipe\bocker_engine")
        );
        assert_eq!(path("npipe:////./pipe/"), None);
        assert_eq!(path("unix:///tmp/docker.sock"), None);
    }

    #[test]
    fn a_pipe_carries_bytes_both_ways_at_once() {
        let name = format!(r"\\.\pipe\bocker-test-{}", std::process::id());
        let pipe = Pipe::create(&name, true).unwrap();
        // A second server on the same name is refused.
        assert!(Pipe::create(&name, true).is_err());
        let server = std::thread::spawn(move || {
            pipe.accept().unwrap();
            // A read waits while this side writes: they mustn't block
            // each other.
            let reader = pipe.clone();
            let echo = std::thread::spawn(move || {
                let mut said = Vec::new();
                (&reader).read_to_end(&mut said).unwrap();
                said
            });
            (&pipe).write_all(b"hello from the server").unwrap();
            let said = echo.join().unwrap();
            assert_eq!(said, b"hello from the client");
        });
        let mut client = loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&name)
            {
                Ok(client) => break client,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        let mut heard = [0u8; 21];
        client.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"hello from the server");
        client.write_all(b"hello from the client").unwrap();
        drop(client);
        server.join().unwrap();
    }
}

//! Byte relays with each side's end of input passed on.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::UnixStream;
use std::thread;

use super::protocol::Frame;

/// A connection whose two directions close separately.
pub trait Duplex: Read + Write + Send + Sized + 'static {
    fn duplicate(&self) -> io::Result<Self>;
    fn close(&self, how: Shutdown);
    /// Waits as `Incoming` does, for a socket that needs it.
    fn wait(&self) {}
}

impl Duplex for UnixStream {
    fn duplicate(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn close(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
    fn wait(&self) {
        wait_readable(self);
    }
}

impl Duplex for TcpStream {
    fn duplicate(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn close(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
}

/// Waits until a read of `socket` returns at once, with bytes or the end.
///
/// On macOS, a read of a Unix socket that starts just as the other side calls
/// `shutdown` can miss the end, and then waits for good. A second `shutdown`
/// doesn't wake it, but `poll` never misses the end.
fn wait_readable(socket: &UnixStream) {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut wanted = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // After an error, the read reports what is wrong.
        while unsafe { libc::poll(&mut wanted, 1, -1) } < 0
            && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
        {}
    }
    #[cfg(not(target_os = "macos"))]
    let _ = socket;
}

/// Reads a Unix socket without missing its end on macOS (see
/// `wait_readable`). It ignores the socket's read timeout there.
pub struct Incoming<S>(pub S);

impl<S: std::borrow::Borrow<UnixStream>> Read for Incoming<S> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut socket: &UnixStream = self.0.borrow();
        wait_readable(socket);
        socket.read(buffer)
    }
}

/// Carries `plain`'s bytes over an agent connection as `Data` frames, both
/// ways, until both sides have sent `End`. `reader` reads that connection.
pub fn framed(mut reader: impl Read, agent: UnixStream, plain: impl Duplex) {
    let (Ok(mut source), Ok(mut frames)) = (plain.duplicate(), agent.try_clone()) else {
        return;
    };
    let out = thread::spawn(move || {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            source.wait();
            let frame = match source.read(&mut buffer) {
                Ok(0) => Frame::End,
                Ok(read) => Frame::Data(buffer[..read].to_vec()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => Frame::End,
            };
            if frame.write_to(&mut frames).is_err() {
                // Nothing reads this side any more.
                source.close(Shutdown::Both);
                return;
            }
            if frame == Frame::End {
                return;
            }
        }
    });
    let mut plain = plain;
    loop {
        match Frame::read_from(&mut reader) {
            Ok(Some(Frame::Data(data))) => {
                if plain.write_all(&data).is_err() {
                    // The other side left without reading everything.
                    plain.close(Shutdown::Both);
                    break;
                }
            }
            Ok(Some(Frame::End)) => {
                plain.close(Shutdown::Write);
                break;
            }
            // The agent connection broke without an end.
            _ => {
                plain.close(Shutdown::Both);
                break;
            }
        }
    }
    let _ = out.join();
    let _ = agent.shutdown(Shutdown::Both);
}

/// Copies bytes both ways between two connections, until both have ended.
pub fn join(a: impl Duplex, b: impl Duplex) {
    let (Ok(a_writer), Ok(b_writer)) = (a.duplicate(), b.duplicate()) else {
        return;
    };
    let forward = thread::spawn(move || copy(a, b_writer));
    copy(b, a_writer);
    let _ = forward.join();
}

fn copy(from: impl Duplex, mut to: impl Duplex) {
    struct Waiting<S>(S);
    impl<S: Duplex> Read for Waiting<S> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.wait();
            self.0.read(buffer)
        }
    }
    let _ = io::copy(&mut Waiting(from), &mut to);
    to.close(Shutdown::Write);
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    /// With a plain read, about one end in 2,000 is lost on a busy Mac.
    #[test]
    fn a_reader_hears_an_end_that_comes_as_it_starts() {
        let until = Instant::now() + Duration::from_secs(2);
        let workers: Vec<_> = (0..12)
            .map(|_| {
                thread::spawn(move || {
                    let mut lost = 0;
                    while Instant::now() < until {
                        let (near, far) = UnixStream::pair().unwrap();
                        let (tell, told) = channel();
                        thread::spawn(move || {
                            let read = Incoming(far).read(&mut [0]);
                            let _ = tell.send(read.unwrap());
                        });
                        near.shutdown(Shutdown::Write).unwrap();
                        lost += u32::from(told.recv_timeout(Duration::from_secs(5)) != Ok(0));
                    }
                    lost
                })
            })
            .collect();
        let lost: u32 = workers.into_iter().map(|w| w.join().unwrap()).sum();
        assert_eq!(lost, 0, "readers that never heard the end");
    }
}

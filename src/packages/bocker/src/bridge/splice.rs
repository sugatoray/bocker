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
}

impl Duplex for UnixStream {
    fn duplicate(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn close(&self, how: Shutdown) {
        let _ = self.shutdown(how);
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

/// Carries `plain`'s bytes over an agent connection as `Data` frames, both
/// ways, until both sides have sent `End`. `reader` reads that connection.
pub fn framed(mut reader: impl Read, agent: UnixStream, plain: impl Duplex) {
    let (Ok(mut source), Ok(mut frames)) = (plain.duplicate(), agent.try_clone()) else {
        return;
    };
    let out = thread::spawn(move || {
        let mut buffer = vec![0; 64 * 1024];
        loop {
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

#[cfg_attr(engine, allow(dead_code))]
/// Copies bytes both ways between two Unix sockets, as `splice` does.
pub fn join(a: UnixStream, b: UnixStream) {
    let (Ok(mut a_reader), Ok(mut b_writer)) = (a.try_clone(), b.try_clone()) else {
        return;
    };
    let forward = thread::spawn(move || {
        let _ = io::copy(&mut a_reader, &mut b_writer);
        let _ = b_writer.shutdown(std::net::Shutdown::Write);
    });
    let (mut b_reader, mut a_writer) = (&b, &a);
    let _ = io::copy(&mut b_reader, &mut a_writer);
    let _ = a.shutdown(std::net::Shutdown::Write);
    let _ = forward.join();
}

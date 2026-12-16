//! Byte relays with each side's end of input passed on.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::thread;

/// Copies bytes both ways between a client connection and a TCP connection,
/// passing on each side's end of input, until both sides are done.
pub fn splice(reader: impl Read + Send + 'static, unix: UnixStream, tcp: std::net::TcpStream) {
    let (Ok(mut tcp_reader), Ok(mut unix_writer)) = (tcp.try_clone(), unix.try_clone()) else {
        return;
    };
    let back = thread::spawn(move || {
        let _ = io::copy(&mut tcp_reader, &mut unix_writer);
        let _ = unix.shutdown(std::net::Shutdown::Write);
    });
    let mut reader = reader;
    let mut tcp_writer = &tcp;
    let _ = io::copy(&mut reader, &mut tcp_writer);
    let _ = tcp.shutdown(std::net::Shutdown::Write);
    let _ = back.join();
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

//! The listener of the registry over HTTP.
//!
//! Docker and containerd try HTTPS first with a registry on this computer. They
//! fall back to HTTP at once when the answer to their TLS handshake starts with
//! `HTTP/`. tiny_http waits for the end of a line instead, so Docker waits for
//! its timeout of 10 seconds. tiny_http can't look at a connection before it
//! reads a request, so this listener does, and passes HTTP on to it.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    os::{
        linux::net::SocketAddrExt,
        unix::net::{self as unix, UnixListener, UnixStream},
    },
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};

use crate::bridge::splice;

/// The first byte of a TLS handshake. No HTTP method starts with it.
const TLS_HANDSHAKE: u8 = 0x16;
const NOT_TLS: &str = "This registry speaks HTTP, not HTTPS.\n";
/// As many connections as tiny_http takes: 64 at work and 256 that wait.
const MAX_CONNECTIONS: usize = 320;

/// Listens on `address`, and returns the address it got and a listener with
/// its HTTP connections.
pub fn listen(address: SocketAddr) -> Result<(SocketAddr, UnixListener)> {
    let public = TcpListener::bind(address)?;
    let bound = public.local_addr()?;
    // An abstract socket leaves no file behind. Like a port on loopback, only
    // programs on this computer reach it.
    let mut key = [0; 16];
    getrandom::fill(&mut key).map_err(|error| anyhow::anyhow!("make a socket name: {error}"))?;
    let name = format!("bocker-registry-{:032x}", u128::from_ne_bytes(key));
    let inner = unix::SocketAddr::from_abstract_name(name)?;
    let http = UnixListener::bind_addr(&inner).context("make the registry's inner socket")?;
    thread::spawn(move || accept(&public, &inner));
    Ok((bound, http))
}

fn accept(public: &TcpListener, inner: &unix::SocketAddr) {
    let open = Arc::new(AtomicUsize::new(0));
    for client in public.incoming() {
        let Ok(client) = client else {
            // Such as too many open files. Let some connections end.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if open.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let (open, inner) = (Arc::clone(&open), inner.clone());
        thread::spawn(move || {
            let _ = forward(client, &inner);
            open.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn forward(client: TcpStream, inner: &unix::SocketAddr) -> io::Result<()> {
    let mut first = [0];
    if client.peek(&mut first)? == 0 {
        return Ok(());
    }
    if first[0] == TLS_HANDSHAKE {
        return refuse_tls(client);
    }
    splice::join(client, UnixStream::connect_addr(inner)?);
    Ok(())
}

fn refuse_tls(mut client: TcpStream) -> io::Result<()> {
    write!(
        client,
        "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{NOT_TLS}",
        NOT_TLS.len()
    )?;
    client.shutdown(Shutdown::Write)?;
    // Closing with unread bytes resets the connection, and the client could
    // lose the answer. Read what it sent, within limits.
    client.set_read_timeout(Some(Duration::from_secs(1)))?;
    io::copy(&mut client.take(64 * 1024), &mut io::sink())?;
    Ok(())
}

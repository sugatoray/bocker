//! Many agent connections over one. vfkit takes each connection to its socket
//! for itself, and a burst of them can end its accept loop for good: then
//! nothing reaches the VM until it restarts. So the macOS port forwarder keeps
//! one connection open and carries its own requests, the published ports and
//! the commands over it, as numbered streams.
//!
//! The client sends `Mux`, answered by `Connected`. `Open` then starts a
//! stream, which carries what an agent connection of its own would, as
//! `StreamData` with `StreamEnd` at each side's end. A side sends at most
//! `WINDOW` bytes of a stream before the other side returns them as `Credit`,
//! so one slow reader never holds up the other streams. `StreamStop` says that
//! this side reads no more.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::client::Address;
use super::protocol::Frame;
use super::splice::Incoming;

/// Unread bytes each side may send on a stream.
const WINDOW: usize = 256 * 1024;
const CHUNK: usize = 32 * 1024;
/// How long the agent may take to accept the shared connection.
const ANSWER: Duration = Duration::from_secs(10);

enum Inbound {
    Data(Vec<u8>),
    End,
    /// The shared connection is gone.
    Gone,
}

struct Stream {
    /// This process's end of the stream.
    local: UnixStream,
    inbound: Sender<Inbound>,
    /// Bytes received and not yet written to `local`.
    queued: AtomicUsize,
    /// Bytes this side may still send.
    credit: Mutex<usize>,
    more_credit: Condvar,
    /// The other side reads no more.
    stopped: AtomicBool,
    halves: AtomicU8,
}

impl Stream {
    fn stop(&self) {
        // Under the lock, so that a waiter can't miss it.
        let _credit = self.credit.lock().unwrap();
        self.stopped.store(true, Ordering::SeqCst);
        self.more_credit.notify_all();
    }

    /// How much to read next, once the other side has room; 0 to stop.
    fn room(&self) -> usize {
        let mut credit = self.credit.lock().unwrap();
        while *credit == 0 && !self.stopped.load(Ordering::SeqCst) {
            credit = self.more_credit.wait(credit).unwrap();
        }
        if self.stopped.load(Ordering::SeqCst) {
            0
        } else {
            (*credit).min(CHUNK)
        }
    }
}

struct Streams {
    open: HashMap<u32, Arc<Stream>>,
    next: u32,
    dead: bool,
}

/// One shared connection, from either side.
pub struct Mux {
    connection: UnixStream,
    writing: Mutex<()>,
    streams: Mutex<Streams>,
    /// When the other side last sent something.
    heard: Mutex<Instant>,
}

impl Mux {
    pub fn new(connection: UnixStream) -> Arc<Self> {
        Arc::new(Self {
            connection,
            writing: Mutex::new(()),
            streams: Mutex::new(Streams {
                open: HashMap::new(),
                next: 0,
                dead: false,
            }),
            heard: Mutex::new(Instant::now()),
        })
    }

    fn send(&self, frame: &Frame) -> io::Result<()> {
        let _writing = self.writing.lock().unwrap();
        frame.write_to(&self.connection).inspect_err(|_| {
            // Part of a frame may be out, so nothing can follow it.
            self.close();
        })
    }

    /// Ends the shared connection and every stream on it.
    pub fn close(&self) {
        let _ = self.connection.shutdown(Shutdown::Both);
    }

    fn dead(&self) -> bool {
        self.streams.lock().unwrap().dead
    }

    /// Carries `local` as a new stream.
    fn open(self: &Arc<Self>, local: UnixStream) -> io::Result<()> {
        // Known here before the other side hears of it, so no answer is lost.
        let (id, stream, receiver) = self.register(None, local)?;
        self.send(&Frame::Open(id))?;
        self.carry(id, stream, receiver)
    }

    /// Records a stream, under `id` or the next free number.
    fn register(
        &self,
        id: Option<u32>,
        local: UnixStream,
    ) -> io::Result<(u32, Arc<Stream>, Receiver<Inbound>)> {
        let (sender, receiver) = channel();
        let stream = Arc::new(Stream {
            local,
            inbound: sender,
            queued: AtomicUsize::new(0),
            credit: Mutex::new(WINDOW),
            more_credit: Condvar::new(),
            stopped: AtomicBool::new(false),
            halves: AtomicU8::new(2),
        });
        let mut streams = self.streams.lock().unwrap();
        if streams.dead {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let id = id.unwrap_or_else(|| {
            while streams.open.contains_key(&streams.next) {
                streams.next = streams.next.wrapping_add(1);
            }
            let id = streams.next;
            streams.next = id.wrapping_add(1);
            id
        });
        if streams.open.contains_key(&id) {
            return Err(io::Error::other("this stream is open already"));
        }
        streams.open.insert(id, stream.clone());
        Ok((id, stream, receiver))
    }

    /// Starts moving a stream's bytes, both ways.
    fn carry(
        self: &Arc<Self>,
        id: u32,
        stream: Arc<Stream>,
        receiver: Receiver<Inbound>,
    ) -> io::Result<()> {
        let (mux, sending) = (self.clone(), stream.clone());
        let receiving = self.clone();
        thread::Builder::new()
            .spawn(move || mux.outbound(id, &sending))
            .and_then(|_| {
                thread::Builder::new().spawn(move || receiving.inbound(id, &stream, &receiver))
            })
            .map(drop)
            // Without both threads, the stream can't end in order.
            .inspect_err(|_| self.close())
    }

    /// Sends what the local side writes.
    fn outbound(&self, id: u32, stream: &Stream) {
        let mut buffer = vec![0; CHUNK];
        loop {
            let room = stream.room();
            if room == 0 {
                break;
            }
            let read = match Incoming(&stream.local).read(&mut buffer[..room]) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            *stream.credit.lock().unwrap() -= read;
            if self
                .send(&Frame::StreamData(id, buffer[..read].to_vec()))
                .is_err()
            {
                break;
            }
        }
        let _ = self.send(&Frame::StreamEnd(id));
        self.finish(id, stream);
    }

    /// Writes what the other side sent to the local side.
    fn inbound(&self, id: u32, stream: &Stream, receiver: &Receiver<Inbound>) {
        let mut reads = true;
        loop {
            match receiver.recv() {
                Ok(Inbound::Data(data)) => {
                    if reads && (&stream.local).write_all(&data).is_err() {
                        reads = false;
                        let _ = self.send(&Frame::StreamStop(id));
                    }
                    stream.queued.fetch_sub(data.len(), Ordering::SeqCst);
                    if reads {
                        let _ = self.send(&Frame::Credit(id, data.len() as u32));
                    }
                }
                Ok(Inbound::End) => {
                    let _ = stream.local.shutdown(Shutdown::Write);
                    break;
                }
                Ok(Inbound::Gone) | Err(_) => {
                    let _ = stream.local.shutdown(Shutdown::Both);
                    break;
                }
            }
        }
        self.finish(id, stream);
    }

    /// Forgets the stream once both its directions have ended.
    fn finish(&self, id: u32, stream: &Stream) {
        if stream.halves.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.streams.lock().unwrap().open.remove(&id);
            // Both threads may still hold the socket for a moment.
            let _ = stream.local.shutdown(Shutdown::Both);
        }
    }

    /// Hands out what arrives, until the connection ends or breaks the
    /// protocol. `accept` serves a stream that the other side opens.
    pub fn run(self: &Arc<Self>, mut reader: impl Read, accept: Option<&dyn Fn(UnixStream)>) {
        while let Ok(Some(frame)) = Frame::read_from(&mut reader) {
            *self.heard.lock().unwrap() = Instant::now();
            if self.dispatch(frame, accept).is_err() {
                break;
            }
        }
        let open = {
            let mut streams = self.streams.lock().unwrap();
            streams.dead = true;
            std::mem::take(&mut streams.open)
        };
        self.close();
        for stream in open.into_values() {
            stream.stop();
            let _ = stream.local.shutdown(Shutdown::Both);
            let _ = stream.inbound.send(Inbound::Gone);
        }
    }

    fn dispatch(
        self: &Arc<Self>,
        frame: Frame,
        accept: Option<&dyn Fn(UnixStream)>,
    ) -> io::Result<()> {
        // A stream that ended here can still get frames the other side sent
        // before it knew.
        let find = |id: u32| self.streams.lock().unwrap().open.get(&id).cloned();
        match frame {
            Frame::Open(id) => {
                let accept = accept.ok_or(io::ErrorKind::InvalidData)?;
                match UnixStream::pair() {
                    Ok((near, far)) => {
                        let (id, stream, receiver) = self.register(Some(id), far)?;
                        self.carry(id, stream, receiver)?;
                        accept(near);
                    }
                    // Too many open files: only this stream fails.
                    Err(_) => {
                        self.send(&Frame::StreamStop(id))?;
                        self.send(&Frame::StreamEnd(id))?;
                    }
                }
            }
            Frame::StreamData(id, data) => {
                if let Some(stream) = find(id) {
                    let queued = stream.queued.fetch_add(data.len(), Ordering::SeqCst);
                    if queued + data.len() > WINDOW {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let _ = stream.inbound.send(Inbound::Data(data));
                }
            }
            Frame::StreamEnd(id) => {
                if let Some(stream) = find(id) {
                    let _ = stream.inbound.send(Inbound::End);
                }
            }
            Frame::StreamStop(id) => {
                if let Some(stream) = find(id) {
                    stream.stop();
                    let _ = stream.local.shutdown(Shutdown::Read);
                }
            }
            Frame::Credit(id, bytes) => {
                if let Some(stream) = find(id) {
                    let mut credit = stream.credit.lock().unwrap();
                    *credit = (*credit + bytes as usize).min(WINDOW);
                    stream.more_credit.notify_all();
                }
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        Ok(())
    }
}

enum State {
    Closed,
    Shared(Arc<Mux>),
    /// The VM is from an older Bocker, so each stream needs its own
    /// connection.
    Unshared,
}

/// The way to an agent over one shared connection, opened when it is first
/// needed and again after it broke.
pub struct Link {
    agent: Address,
    state: Mutex<State>,
}

impl Link {
    pub fn new(agent: Address) -> Self {
        Self {
            agent,
            state: Mutex::new(State::Closed),
        }
    }

    /// The shared connection, or none if the agent can't share one.
    fn shared(&self) -> io::Result<Option<Arc<Mux>>> {
        let mut state = self.state.lock().unwrap();
        match &*state {
            State::Shared(mux) if !mux.dead() => return Ok(Some(mux.clone())),
            State::Unshared => return Ok(None),
            _ => {}
        }
        let mut connection = self.agent.connect()?;
        connection.set_read_timeout(Some(ANSWER))?;
        Frame::Mux.write_to(&mut connection)?;
        match Frame::read_from(&mut connection)? {
            Some(Frame::Connected) => {}
            Some(Frame::Error(_)) => {
                *state = State::Unshared;
                return Ok(None);
            }
            _ => return Err(io::Error::other("the guest agent didn't answer")),
        }
        connection.set_read_timeout(None)?;
        let reader = io::BufReader::new(Incoming(connection.try_clone()?));
        let mux = Mux::new(connection);
        let running = mux.clone();
        thread::Builder::new().spawn(move || running.run(reader, None))?;
        *state = State::Shared(mux.clone());
        Ok(Some(mux))
    }

    /// Makes `local` a connection to the agent.
    pub fn attach(&self, local: UnixStream) -> io::Result<()> {
        match self.shared()? {
            Some(mux) => mux.open(local),
            None => {
                let agent = self.agent.connect()?;
                thread::Builder::new().spawn(move || super::splice::join(local, agent))?;
                Ok(())
            }
        }
    }

    /// A new connection to the agent.
    pub fn connect(&self) -> io::Result<UnixStream> {
        let (near, far) = UnixStream::pair()?;
        self.attach(far)?;
        Ok(near)
    }

    /// Drops the shared connection, with its streams, if the agent has sent
    /// nothing on it for `silence`. A busy agent still sends something. The
    /// next use opens another connection.
    pub fn drop_silent(&self, silence: Duration) {
        let mut state = self.state.lock().unwrap();
        if let State::Shared(mux) = &*state
            && mux.heard.lock().unwrap().elapsed() >= silence
        {
            mux.close();
            *state = State::Closed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Muxes = Arc<Mutex<Vec<Arc<Mux>>>>;

    /// A link to an agent that runs `serve` for each stream, the number of
    /// connections that agent accepted, and its side of them.
    fn link(serve: fn(UnixStream)) -> (tempfile::TempDir, Arc<Link>, Arc<AtomicUsize>, Muxes) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let muxes = Arc::new(Mutex::new(Vec::new()));
        let (count, seen) = (accepted.clone(), muxes.clone());
        thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                assert_eq!(Frame::read_from(&mut connection).unwrap(), Some(Frame::Mux));
                Frame::Connected.write_to(&mut connection).unwrap();
                let reader = connection.try_clone().unwrap();
                let mux = Mux::new(connection);
                seen.lock().unwrap().push(mux.clone());
                thread::spawn(move || {
                    mux.run(
                        reader,
                        Some(&move |stream| {
                            thread::spawn(move || serve(stream));
                        }),
                    )
                });
            }
        });
        let agent = Address::Unix(path.to_string_lossy().into_owned());
        (temp, Arc::new(Link::new(agent)), accepted, muxes)
    }

    fn echo(stream: UnixStream) {
        let mut writer = stream.try_clone().unwrap();
        let _ = super::super::client::pump(&mut Incoming(stream), &mut writer);
        let _ = writer.shutdown(Shutdown::Write);
    }

    fn settle(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("{what}");
    }

    #[test]
    fn many_streams_share_one_connection_and_leave_nothing_behind() {
        let (_temp, link, accepted, muxes) = link(echo);
        let clients: Vec<_> = (0..40u8)
            .map(|n| {
                let mut stream = link.connect().unwrap();
                thread::spawn(move || {
                    // More than a window, so credit has to come back.
                    let sent = vec![n; 3 * WINDOW + 17];
                    let mut writer = stream.try_clone().unwrap();
                    let body = sent.clone();
                    let writing = thread::spawn(move || {
                        writer.write_all(&body).unwrap();
                        writer.shutdown(Shutdown::Write).unwrap();
                    });
                    let mut got = Vec::new();
                    stream.read_to_end(&mut got).unwrap();
                    writing.join().unwrap();
                    assert!(got == sent, "stream {n} got other bytes");
                })
            })
            .collect();
        for client in clients {
            client.join().unwrap();
        }
        for _ in 0..400 {
            drop(link.connect().unwrap());
        }
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
        let near = link.shared().unwrap().unwrap();
        let far = muxes.lock().unwrap()[0].clone();
        settle("streams stayed open", || {
            [&near, &far]
                .iter()
                .all(|mux| mux.streams.lock().unwrap().open.is_empty())
        });
    }

    #[test]
    fn a_reader_that_stops_holds_up_no_other_stream() {
        let (_temp, link, ..) = link(echo);
        let slow = link.connect().unwrap();
        let mut writer = slow.try_clone().unwrap();
        thread::spawn(move || {
            let _ = writer.write_all(&vec![1; 64 * WINDOW]);
        });
        thread::sleep(Duration::from_millis(200));
        let mut other = link.connect().unwrap();
        other
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        other.write_all(b"hello").unwrap();
        let mut reply = [0; 5];
        other.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"hello");
    }

    /// A server that never stops must notice that its client left.
    #[test]
    fn a_client_that_leaves_stops_the_writer() {
        let (_temp, link, _, muxes) =
            link(|mut stream| while stream.write_all(&[0; 4096]).is_ok() {});
        let mut stream = link.connect().unwrap();
        stream.read_exact(&mut [0; 100]).unwrap();
        drop(stream);
        let far = muxes.lock().unwrap()[0].clone();
        settle("the writer goes on", || {
            far.streams.lock().unwrap().open.is_empty()
        });
    }

    #[test]
    fn a_broken_connection_ends_its_streams_and_is_replaced() {
        let (_temp, link, accepted, muxes) = link(echo);
        let mut stream = link.connect().unwrap();
        stream.write_all(b"x").unwrap();
        stream.read_exact(&mut [0; 1]).unwrap();
        muxes.lock().unwrap()[0].close();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
        let near = match &*link.state.lock().unwrap() {
            State::Shared(mux) => mux.clone(),
            _ => panic!("no shared connection"),
        };
        settle("the link looks alive", || near.dead());
        let mut stream = link.connect().unwrap();
        stream.write_all(b"y").unwrap();
        let mut reply = [0; 1];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"y");
        assert_eq!(accepted.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn only_a_silent_connection_is_dropped() {
        let (_temp, link, accepted, _muxes) = link(echo);
        let mut stream = link.connect().unwrap();
        stream.write_all(b"x").unwrap();
        stream.read_exact(&mut [0; 1]).unwrap();
        link.drop_silent(Duration::from_secs(60));
        drop(link.connect().unwrap());
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
        thread::sleep(Duration::from_millis(100));
        link.drop_silent(Duration::from_millis(50));
        drop(link.connect().unwrap());
        assert_eq!(accepted.load(Ordering::SeqCst), 2);
    }
}

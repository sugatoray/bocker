//! The bridge's wire format: frames of a one-byte kind, a big-endian u32
//! length and a payload. The client opens with one `Hello` frame, then sends
//! input, resizes and signals; the agent sends output and ends with `Exit` or
//! `Error`. One connection carries one command.
//!
//! A connection can instead start with `Ports`, answered by `Listening`, or
//! with `Dial`, answered by `Connected` (or `Error`), after which the
//! connection carries that guest TCP port's bytes both ways as `Data` frames,
//! with `End` at each side's end of input. `Service` does the same for a
//! service in the guest, by its vsock port. For UDP, `UdpPorts` is answered by
//! `Listening`, and `DialUdp` by `Connected`, after which each datagram travels
//! as one `Datagram` frame both ways, until the client sends `End`. The macOS
//! port forwarder and sockets use them.
//!
//! `PowerOff`, answered by `Connected` (or `Error`), shuts the guest down.
//!
//! While a command runs, the agent can pass on its questions about registry
//! logins (`Credentials`), which the client answers (`CredentialsAnswer`) from
//! its computer's credential store. The client's `Hello` says that it does.
//!
//! `Mux`, answered by `Connected`, makes one connection carry many: see
//! `mux.rs`.
//!
//! `End` is a frame because vfkit doesn't pass on that one side closed: the
//! other side never sees the end of a connection it is still reading.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
/// Larger frames are refused, so a corrupt length can't exhaust memory.
pub const MAX_FRAME: usize = 1 << 20;

/// POSIX signal numbers, which are the same on Linux, macOS and Windows
/// clients. Other signals aren't forwarded.
pub const SIGNALS: [u8; 4] = [1, 2, 3, 15];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
    pub argv: Vec<String>,
    /// The working directory as the guest sees it, or none when the client's
    /// directory isn't shared.
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    /// The client's terminal size, when the command should get a terminal.
    pub tty: Option<Size>,
    /// Whether the client answers `Credentials`. An older one doesn't say.
    #[serde(default)]
    pub credentials: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Hello(Hello),
    Stdin(Vec<u8>),
    StdinEof,
    Resize(Size),
    Signal(u8),
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Exit(i32),
    Error(String),
    /// Which guest TCP ports to forward.
    Ports,
    /// Connect to this guest TCP address.
    Dial(std::net::SocketAddr),
    /// The guest's listening TCP addresses on loopback or every address.
    Listening(Vec<std::net::SocketAddr>),
    /// `Dial`, `DialUdp` or `Service` succeeded.
    Connected,
    /// Which guest UDP ports to forward (answered by `Listening`).
    UdpPorts,
    /// Send datagrams to this guest UDP address (answered by `Connected`).
    DialUdp(std::net::SocketAddr),
    /// One UDP datagram, either way, after `DialUdp`.
    Datagram(Vec<u8>),
    /// Connect to the guest service on this vsock port (2375 the Engine API,
    /// 2376 BuildKit).
    Service(u32),
    /// Bytes of the connection that `Dial` or `Service` opened.
    Data(Vec<u8>),
    /// No more `Data` or `Datagram` frames come from this side.
    End,
    /// Carry many agent connections over this one (answered by `Connected`).
    Mux,
    /// Start this stream.
    Open(u32),
    /// Bytes of a stream.
    StreamData(u32, Vec<u8>),
    /// No more bytes of this stream come from this side.
    StreamEnd(u32),
    /// This side reads no more of this stream.
    StreamStop(u32),
    /// This side has read so many bytes of the stream.
    Credit(u32, u32),
    /// Stop the containers and power the guest off (answered by `Connected`).
    PowerOff,
    /// A command's request to the client's credential store, as JSON.
    Credentials(Vec<u8>),
    /// The client's answer to `Credentials`, as JSON.
    CredentialsAnswer(Vec<u8>),
}

const HELLO: u8 = 1;
const STDIN: u8 = 2;
const STDIN_EOF: u8 = 3;
const RESIZE: u8 = 4;
const SIGNAL: u8 = 5;
const PORTS: u8 = 6;
const DIAL: u8 = 7;
const UDP_PORTS: u8 = 8;
const DIAL_UDP: u8 = 9;
const DATAGRAM: u8 = 10;
const SERVICE: u8 = 11;
const DATA: u8 = 12;
const END: u8 = 13;
const MUX: u8 = 14;
const OPEN: u8 = 15;
const STDOUT: u8 = 16;
const STDERR: u8 = 17;
const EXIT: u8 = 18;
const ERROR: u8 = 19;
const LISTENING: u8 = 20;
const CONNECTED: u8 = 21;
const STREAM_DATA: u8 = 22;
const STREAM_END: u8 = 23;
const STREAM_STOP: u8 = 24;
const CREDIT: u8 = 25;
const POWER_OFF: u8 = 26;
const CREDENTIALS: u8 = 27;
const CREDENTIALS_ANSWER: u8 = 28;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, payload) = match self {
            Frame::Hello(hello) => (
                HELLO,
                serde_json::to_vec(hello).expect("a hello serializes"),
            ),
            Frame::Stdin(data) => (STDIN, data.clone()),
            Frame::StdinEof => (STDIN_EOF, Vec::new()),
            Frame::Resize(size) => (
                RESIZE,
                [size.rows.to_be_bytes(), size.cols.to_be_bytes()].concat(),
            ),
            Frame::Signal(number) => (SIGNAL, vec![*number]),
            Frame::Stdout(data) => (STDOUT, data.clone()),
            Frame::Stderr(data) => (STDERR, data.clone()),
            Frame::Exit(code) => (EXIT, code.to_be_bytes().to_vec()),
            Frame::Error(message) => (ERROR, message.as_bytes().to_vec()),
            Frame::Ports => (PORTS, Vec::new()),
            Frame::Dial(address) => (DIAL, address.to_string().into_bytes()),
            Frame::Listening(addresses) => (
                LISTENING,
                serde_json::to_vec(addresses).expect("addresses serialize"),
            ),
            Frame::Connected => (CONNECTED, Vec::new()),
            Frame::UdpPorts => (UDP_PORTS, Vec::new()),
            Frame::DialUdp(address) => (DIAL_UDP, address.to_string().into_bytes()),
            Frame::Datagram(data) => (DATAGRAM, data.clone()),
            Frame::Service(port) => (SERVICE, port.to_be_bytes().to_vec()),
            Frame::Data(data) => (DATA, data.clone()),
            Frame::End => (END, Vec::new()),
            Frame::Mux => (MUX, Vec::new()),
            Frame::Open(id) => (OPEN, id.to_be_bytes().to_vec()),
            Frame::StreamData(id, data) => (STREAM_DATA, [&id.to_be_bytes()[..], data].concat()),
            Frame::StreamEnd(id) => (STREAM_END, id.to_be_bytes().to_vec()),
            Frame::StreamStop(id) => (STREAM_STOP, id.to_be_bytes().to_vec()),
            Frame::Credit(id, bytes) => (CREDIT, [id.to_be_bytes(), bytes.to_be_bytes()].concat()),
            Frame::PowerOff => (POWER_OFF, Vec::new()),
            Frame::Credentials(data) => (CREDENTIALS, data.clone()),
            Frame::CredentialsAnswer(data) => (CREDENTIALS_ANSWER, data.clone()),
        };
        let mut frame = Vec::with_capacity(5 + payload.len());
        frame.push(kind);
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(&payload);
        frame
    }

    pub fn write_to(&self, mut writer: impl Write) -> io::Result<()> {
        writer.write_all(&self.encode())?;
        writer.flush()
    }

    /// Reads one frame. `None` means the peer closed the connection between
    /// frames.
    pub fn read_from(mut reader: impl Read) -> io::Result<Option<Frame>> {
        let mut header = [0; 5];
        let mut filled = 0;
        while filled < header.len() {
            match reader.read(&mut header[filled..])? {
                0 if filled == 0 => return Ok(None),
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => filled += n,
            }
        }
        let length = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
        if length > MAX_FRAME {
            return Err(invalid(format!(
                "a {length}-byte frame is larger than {MAX_FRAME} bytes"
            )));
        }
        let mut payload = vec![0; length];
        reader.read_exact(&mut payload)?;
        let fixed = |size: usize| -> io::Result<()> {
            if payload.len() == size {
                Ok(())
            } else {
                Err(invalid(format!(
                    "frame {} has {} bytes, not {size}",
                    header[0],
                    payload.len()
                )))
            }
        };
        let number = |at: usize| -> io::Result<u32> {
            payload
                .get(at..at + 4)
                .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
                .ok_or_else(|| invalid(format!("frame {} is too short", header[0])))
        };
        let frame = match header[0] {
            HELLO => Frame::Hello(
                serde_json::from_slice(&payload).map_err(|e| invalid(format!("hello: {e}")))?,
            ),
            STDIN => Frame::Stdin(payload),
            STDIN_EOF => {
                fixed(0)?;
                Frame::StdinEof
            }
            RESIZE => {
                fixed(4)?;
                Frame::Resize(Size {
                    rows: u16::from_be_bytes([payload[0], payload[1]]),
                    cols: u16::from_be_bytes([payload[2], payload[3]]),
                })
            }
            SIGNAL => {
                fixed(1)?;
                if !SIGNALS.contains(&payload[0]) {
                    return Err(invalid(format!("signal {} isn't forwarded", payload[0])));
                }
                Frame::Signal(payload[0])
            }
            STDOUT => Frame::Stdout(payload),
            STDERR => Frame::Stderr(payload),
            EXIT => {
                fixed(4)?;
                Frame::Exit(i32::from_be_bytes(payload.try_into().unwrap()))
            }
            ERROR => Frame::Error(String::from_utf8_lossy(&payload).into_owned()),
            PORTS => {
                fixed(0)?;
                Frame::Ports
            }
            DIAL => Frame::Dial(
                std::str::from_utf8(&payload)
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| invalid("dial: not an address"))?,
            ),
            UDP_PORTS => {
                fixed(0)?;
                Frame::UdpPorts
            }
            DIAL_UDP => Frame::DialUdp(
                std::str::from_utf8(&payload)
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| invalid("dial udp: not an address"))?,
            ),
            DATAGRAM => Frame::Datagram(payload),
            SERVICE => {
                fixed(4)?;
                Frame::Service(u32::from_be_bytes(payload.try_into().unwrap()))
            }
            DATA => Frame::Data(payload),
            END => {
                fixed(0)?;
                Frame::End
            }
            MUX => {
                fixed(0)?;
                Frame::Mux
            }
            OPEN => {
                fixed(4)?;
                Frame::Open(number(0)?)
            }
            STREAM_DATA => {
                let id = number(0)?;
                payload.drain(..4);
                Frame::StreamData(id, payload)
            }
            STREAM_END => {
                fixed(4)?;
                Frame::StreamEnd(number(0)?)
            }
            STREAM_STOP => {
                fixed(4)?;
                Frame::StreamStop(number(0)?)
            }
            CREDIT => {
                fixed(8)?;
                Frame::Credit(number(0)?, number(4)?)
            }
            POWER_OFF => {
                fixed(0)?;
                Frame::PowerOff
            }
            CREDENTIALS => Frame::Credentials(payload),
            CREDENTIALS_ANSWER => Frame::CredentialsAnswer(payload),
            LISTENING => Frame::Listening(
                serde_json::from_slice(&payload).map_err(|e| invalid(format!("listening: {e}")))?,
            ),
            CONNECTED => {
                fixed(0)?;
                Frame::Connected
            }
            other => return Err(invalid(format!("unknown frame kind {other}"))),
        };
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(frame: Frame) {
        let bytes = frame.encode();
        assert_eq!(Frame::read_from(&bytes[..]).unwrap(), Some(frame));
    }

    #[test]
    fn frames_round_trip() {
        round_trip(Frame::Hello(Hello {
            version: VERSION,
            argv: vec!["run".into(), "-it".into(), "alpine".into()],
            cwd: Some("/Users/me/project".into()),
            env: BTreeMap::from([("TERM".into(), "xterm".into())]),
            tty: Some(Size { rows: 24, cols: 80 }),
            credentials: true,
        }));
        round_trip(Frame::Stdin(b"input".to_vec()));
        round_trip(Frame::StdinEof);
        round_trip(Frame::Resize(Size {
            rows: 50,
            cols: 200,
        }));
        round_trip(Frame::Signal(2));
        round_trip(Frame::Stdout(vec![0, 255, 10]));
        round_trip(Frame::Stderr(Vec::new()));
        round_trip(Frame::Exit(-1));
        round_trip(Frame::Exit(130));
        round_trip(Frame::Error("no such command".into()));
        round_trip(Frame::Ports);
        round_trip(Frame::Dial("127.0.0.1:5000".parse().unwrap()));
        round_trip(Frame::Dial("[::1]:80".parse().unwrap()));
        round_trip(Frame::Listening(vec![
            "127.0.0.1:5000".parse().unwrap(),
            "[::]:8080".parse().unwrap(),
        ]));
        round_trip(Frame::Connected);
        round_trip(Frame::UdpPorts);
        round_trip(Frame::DialUdp("127.0.0.1:5353".parse().unwrap()));
        round_trip(Frame::Datagram(b"a datagram".to_vec()));
        round_trip(Frame::Datagram(Vec::new()));
        round_trip(Frame::Service(2375));
        round_trip(Frame::Data(b"bytes".to_vec()));
        round_trip(Frame::End);
        round_trip(Frame::Mux);
        round_trip(Frame::Open(7));
        round_trip(Frame::StreamData(7, b"bytes".to_vec()));
        round_trip(Frame::StreamData(u32::MAX, Vec::new()));
        round_trip(Frame::StreamEnd(7));
        round_trip(Frame::StreamStop(7));
        round_trip(Frame::Credit(7, 65536));
        round_trip(Frame::PowerOff);
        round_trip(Frame::Credentials(b"{}".to_vec()));
        round_trip(Frame::CredentialsAnswer(b"{}".to_vec()));
    }

    /// The agent must not send frames that an older client doesn't know.
    #[test]
    fn an_older_client_answers_no_credentials() {
        let hello = r#"{"version":1,"argv":[],"cwd":null,"env":{},"tty":null}"#;
        assert!(!serde_json::from_str::<Hello>(hello).unwrap().credentials);
    }

    #[test]
    fn layout_is_kind_length_payload() {
        assert_eq!(Frame::Exit(3).encode(), [18, 0, 0, 0, 4, 0, 0, 0, 3]);
        assert_eq!(
            Frame::Resize(Size { rows: 1, cols: 258 }).encode(),
            [4, 0, 0, 0, 4, 0, 1, 1, 2]
        );
    }

    #[test]
    fn end_of_stream_between_frames_is_not_an_error() {
        assert_eq!(Frame::read_from(&[][..]).unwrap(), None);
        let truncated = &Frame::Stdout(b"abc".to_vec()).encode()[..6];
        assert_eq!(
            Frame::read_from(truncated).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            Frame::read_from(&[16, 0][..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn refuses_bad_frames() {
        let oversized = [16, 0x7f, 0xff, 0xff, 0xff];
        assert!(
            Frame::read_from(&oversized[..])
                .unwrap_err()
                .to_string()
                .contains("larger than")
        );
        assert!(
            Frame::read_from(&[99, 0, 0, 0, 0][..])
                .unwrap_err()
                .to_string()
                .contains("unknown frame kind 99")
        );
        assert!(
            Frame::read_from(&[5, 0, 0, 0, 1, 9][..])
                .unwrap_err()
                .to_string()
                .contains("signal 9")
        );
        assert!(Frame::read_from(&[18, 0, 0, 0, 1, 0][..]).is_err());
        assert!(Frame::read_from(&[22, 0, 0, 0, 1, 0][..]).is_err());
        assert!(
            Frame::read_from(&[1, 0, 0, 0, 2, b'{', b'x'][..])
                .unwrap_err()
                .to_string()
                .starts_with("hello:")
        );
    }
}

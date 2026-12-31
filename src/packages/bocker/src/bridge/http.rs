//! A small HTTP/1.1 reader and writer, for the Engine API's server and for
//! the browser interface, which is a server too and a client of that API. It
//! carries one request per connection, streams chunked bodies both ways, and
//! leaves the raw connection to attach and exec handlers ("hijacking"), which
//! need to read and write at the same time.

// The client-only build uses less of it.
#![cfg_attr(not(engine), allow(dead_code))]

use std::io::{self, BufRead, Read, Write};
use std::sync::Mutex;

const MAX_HEAD: usize = 64 * 1024;
/// The largest body read into memory. Archive bodies (load, import, build)
/// are streamed instead.
pub(crate) const MAX_BODY: u64 = 16 << 20;

/// A request body a handler reads as it arrives.
pub(crate) type BodyStream = Box<dyn Read + Send>;

pub(crate) struct Request {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
    /// The body, for requests whose body is read into memory.
    pub body: Vec<u8>,
    /// The body, for requests that stream it.
    pub stream: Mutex<Option<BodyStream>>,
}

impl Request {
    /// The headers as the client sent them, in order.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The streamed body, or the in-memory one. Can be taken once.
    pub fn take_body(&self) -> BodyStream {
        let stream = self.stream.lock().ok().and_then(|mut s| s.take());
        stream.unwrap_or_else(|| Box::new(io::Cursor::new(self.body.clone())))
    }

    fn framing(&self) -> io::Result<Framing> {
        Ok(framing(&self.headers)?.unwrap_or(Framing::Length(0)))
    }

    /// True when the client asked to take over the connection (`Upgrade: tcp`).
    pub fn wants_upgrade(&self) -> bool {
        self.header("upgrade").is_some()
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// How the headers say the body is delimited, if they do.
fn framing(headers: &[(String, String)]) -> io::Result<Option<Framing>> {
    if header(headers, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        return Ok(Some(Framing::Chunked {
            left: 0,
            done: false,
        }));
    }
    header(headers, "content-length")
        .map(|length| {
            length
                .parse()
                .map(Framing::Length)
                .map_err(|_| invalid("malformed Content-Length"))
        })
        .transpose()
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read_line(reader: &mut impl BufRead, budget: &mut usize) -> io::Result<String> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(*budget as u64)
        .read_until(b'\n', &mut line)?;
    *budget = budget.saturating_sub(read);
    if !line.ends_with(b"\n") {
        return Err(invalid("request head too long or cut short"));
    }
    let text = String::from_utf8(line).map_err(|_| invalid("request head is not UTF-8"))?;
    Ok(text.trim_end_matches(['\r', '\n']).to_owned())
}

/// Reads header lines up to the empty line that ends the head.
fn read_headers(
    reader: &mut impl BufRead,
    budget: &mut usize,
) -> io::Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader, budget)?;
        if line.is_empty() {
            return Ok(headers);
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| invalid(format!("malformed header {line:?}")))?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
}

/// Reads one request, or None when the client closed without sending one.
pub(crate) fn read_request(reader: &mut impl BufRead) -> io::Result<Option<Request>> {
    if reader.fill_buf()?.is_empty() {
        return Ok(None);
    }
    let mut budget = MAX_HEAD;
    let line = read_line(reader, &mut budget)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid(format!("malformed request line {line:?}")));
    };
    if !version.starts_with("HTTP/1.") {
        return Err(invalid(format!("unsupported protocol {version:?}")));
    }
    let headers = read_headers(reader, &mut budget)?;
    let request = Request {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        body: Vec::new(),
        stream: Mutex::new(None),
    };
    request.framing()?;
    Ok(Some(request))
}

/// A response's head. Its body is still to be read, from `Answer::body`.
pub(crate) struct Answer {
    pub status: u16,
    headers: Vec<(String, String)>,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    pub fn body<R: BufRead>(&self, inner: R) -> io::Result<Body<R>> {
        let framing = match self.status {
            204 | 304 => Framing::Length(0),
            _ => framing(&self.headers)?.unwrap_or(Framing::Close),
        };
        Ok(Body {
            inner,
            framing,
            drain: false,
        })
    }
}

/// Reads the head of a server's answer.
pub(crate) fn read_answer(reader: &mut impl BufRead) -> io::Result<Answer> {
    let mut budget = MAX_HEAD;
    let line = read_line(reader, &mut budget)?;
    let status = line
        .strip_prefix("HTTP/1.")
        .and_then(|rest| rest.split(' ').nth(1))
        .and_then(|status| status.parse().ok())
        .ok_or_else(|| invalid(format!("malformed status line {line:?}")))?;
    Ok(Answer {
        status,
        headers: read_headers(reader, &mut budget)?,
    })
}

/// How a body is delimited.
enum Framing {
    Length(u64),
    /// By the end of the connection (answers only).
    Close,
    Chunked {
        left: u64,
        done: bool,
    },
}

/// A body, decoded from its framing as it is read. Whatever a handler leaves
/// unread of a request is read and discarded (up to a limit) when it is
/// dropped, so the client can finish sending and read the answer instead of
/// having the connection reset.
pub(crate) struct Body<R: BufRead> {
    inner: R,
    framing: Framing,
    drain: bool,
}

impl<R: BufRead> Body<R> {
    pub fn new(inner: R, request: &Request) -> io::Result<Self> {
        Ok(Self {
            inner,
            framing: request.framing()?,
            drain: true,
        })
    }
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match &mut self.framing {
            Framing::Close => self.inner.read(buf),
            Framing::Length(left) => {
                if *left == 0 {
                    return Ok(0);
                }
                let want = buf.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let read = self.inner.read(&mut buf[..want])?;
                if read == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *left -= read as u64;
                Ok(read)
            }
            Framing::Chunked { left, done } => {
                if *done {
                    return Ok(0);
                }
                if *left == 0 {
                    let mut budget = MAX_HEAD;
                    let size = read_line(&mut self.inner, &mut budget)?;
                    let size = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16)
                        .map_err(|_| invalid("malformed chunk size"))?;
                    if size == 0 {
                        // Trailers end with an empty line.
                        while !read_line(&mut self.inner, &mut budget)?.is_empty() {}
                        *done = true;
                        return Ok(0);
                    }
                    *left = size;
                }
                let want = buf.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let read = self.inner.read(&mut buf[..want])?;
                if read == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *left -= read as u64;
                if *left == 0 {
                    let mut end = [0; 2];
                    self.inner.read_exact(&mut end)?;
                }
                Ok(read)
            }
        }
    }
}

impl<R: BufRead> Drop for Body<R> {
    fn drop(&mut self) {
        if !self.drain {
            return;
        }
        let _ = io::copy(&mut self.by_ref().take(DRAIN_LIMIT), &mut io::sink());
    }
}

/// How much of a refused body is read and discarded, so the client can
/// finish sending and read the answer.
const DRAIN_LIMIT: u64 = 256 << 20;

/// Reads a whole body into memory, up to [`MAX_BODY`]. A larger body is an
/// error of kind `FileTooLarge`, after the rest of it (up to a limit) has
/// been read and discarded.
pub(crate) fn read_body(reader: &mut impl BufRead, request: &Request) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut source = Body::new(reader, request)?;
    source.by_ref().take(MAX_BODY + 1).read_to_end(&mut body)?;
    if body.len() as u64 > MAX_BODY {
        // Dropping the body reads and discards the rest of it.
        drop(source);
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("request body is larger than {} MiB", MAX_BODY >> 20),
        ));
    }
    Ok(body)
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        101 => "UPGRADED",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Request Entity Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

/// Writes a status line and headers, ending the head.
pub(crate) fn write_head(
    out: &mut impl Write,
    status: u16,
    headers: &[(&str, String)],
) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.flush()
}

/// Writes each `write` call as one HTTP chunk, so streamed output reaches
/// the client at once. `finish` sends the last, empty chunk.
pub(crate) struct Chunked<W: Write>(pub W);

impl<W: Write> Write for Chunked<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        write!(self.0, "{:x}\r\n", data.len())?;
        self.0.write_all(data)?;
        self.0.write_all(b"\r\n")?;
        self.0.flush()?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<W: Write> Chunked<W> {
    pub fn finish(mut self) -> io::Result<()> {
        self.0.write_all(b"0\r\n\r\n")?;
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &[u8]) -> io::Result<Option<Request>> {
        let mut reader = raw;
        let Some(mut request) = read_request(&mut reader)? else {
            return Ok(None);
        };
        request.body = read_body(&mut reader, &request)?;
        Ok(Some(request))
    }

    #[test]
    fn reads_requests_with_and_without_bodies() {
        let request = parse(b"GET /_ping HTTP/1.1\r\nHost: x\r\nUpgrade: tcp\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(
            (request.method.as_str(), request.target.as_str()),
            ("GET", "/_ping")
        );
        assert!(request.wants_upgrade());
        assert_eq!(request.header("HOST"), Some("x"));
        assert!(request.body.is_empty());

        let request = parse(b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcdef")
            .unwrap()
            .unwrap();
        assert_eq!(request.body, b"abc");

        let request = parse(
            b"POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(request.body, b"abcde");
        assert!(parse(b"").unwrap().is_none());
        assert!(parse(b"nonsense\r\n\r\n").is_err());
    }

    #[test]
    fn reads_answers_by_length_chunks_or_the_end() {
        for (raw, status, expected) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nabc", 200, "ab"),
            (
                "HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n",
                404,
                "ab",
            ),
            ("HTTP/1.0 200 OK\r\n\r\nabc", 200, "abc"),
            ("HTTP/1.1 204 No Content\r\n\r\n", 204, ""),
        ] {
            let mut reader = raw.as_bytes();
            let answer = read_answer(&mut reader).unwrap();
            assert_eq!(answer.status, status);
            let mut body = String::new();
            let mut source = answer.body(reader).unwrap();
            source.read_to_string(&mut body).unwrap();
            assert_eq!(body, expected, "{raw:?}");
        }
        assert!(read_answer(&mut &b"SSH-2.0-x\r\n\r\n"[..]).is_err());
    }

    #[test]
    fn writes_chunks() {
        let mut out = Chunked(Vec::new());
        out.write_all(b"hello").unwrap();
        out.write_all(b"").unwrap();
        let Chunked(inner) = &out;
        assert_eq!(inner.as_slice(), b"5\r\nhello\r\n");
        let mut bytes = Vec::new();
        let mut chunked = Chunked(&mut bytes);
        chunked.write_all(b"ab").unwrap();
        chunked.finish().unwrap();
        assert_eq!(bytes, b"2\r\nab\r\n0\r\n\r\n");
    }
}

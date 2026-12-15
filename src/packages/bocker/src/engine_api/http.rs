//! A small HTTP/1.1 server for the Engine API on a Unix socket. It answers
//! one request per connection, streams chunked bodies, and hands the raw
//! socket to attach and exec handlers ("hijacking"), which need to read and
//! write at the same time.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;

const MAX_HEAD: usize = 64 * 1024;

pub(crate) struct Request {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// True when the client asked to take over the connection (`Upgrade: tcp`).
    pub fn wants_upgrade(&self) -> bool {
        self.header("upgrade").is_some()
    }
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

/// Reads one request, or None when the client closed without sending one.
pub(crate) fn read_request(reader: &mut BufReader<UnixStream>) -> io::Result<Option<Request>> {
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
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader, &mut budget)?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| invalid(format!("malformed header {line:?}")))?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
    let mut request = Request {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        body: Vec::new(),
    };
    if request
        .header("transfer-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("chunked"))
    {
        loop {
            let mut budget = MAX_HEAD;
            let size = read_line(reader, &mut budget)?;
            let size = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| invalid("malformed chunk size"))?;
            if size == 0 {
                // Trailers end with an empty line.
                while !read_line(reader, &mut budget)?.is_empty() {}
                break;
            }
            let start = request.body.len();
            request.body.resize(start + size, 0);
            reader.read_exact(&mut request.body[start..])?;
            let mut end = [0; 2];
            reader.read_exact(&mut end)?;
        }
    } else if let Some(length) = request.header("content-length") {
        let length: usize = length
            .parse()
            .map_err(|_| invalid("malformed Content-Length"))?;
        request.body.resize(length, 0);
        reader.read_exact(&mut request.body)?;
    }
    Ok(Some(request))
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        101 => "UPGRADED",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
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
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(raw).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        read_request(&mut BufReader::new(server))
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

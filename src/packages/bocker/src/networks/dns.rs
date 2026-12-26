//! The small part of DNS the embedded resolver needs: one question per
//! query, and A and PTR answers. Everything else is forwarded unparsed.

use std::net::Ipv4Addr;

use anyhow::{Result, ensure};

pub const A: u16 = 1;
pub const PTR: u16 = 12;
const CLASS_IN: u16 = 1;
/// Docker's TTL for container names.
const TTL: u32 = 600;

pub const NOERROR: u8 = 0;
pub const SERVFAIL: u8 = 2;

/// A parsed query: its header fields, the question and where it ends.
#[derive(Debug, PartialEq)]
pub struct Query {
    pub id: u16,
    pub flags: u16,
    /// Lowercase, without the trailing dot.
    pub name: String,
    pub kind: u16,
    pub class: u16,
    /// The question's bytes, copied into the reply.
    question: Vec<u8>,
}

pub enum Record {
    A(Ipv4Addr),
    Ptr(String),
}

fn u16_at(message: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([message[at], message[at + 1]])
}

pub fn parse(message: &[u8]) -> Result<Query> {
    ensure!(message.len() >= 12, "short DNS message");
    let flags = u16_at(message, 2);
    ensure!(flags & 0x8000 == 0, "not a DNS query");
    ensure!(u16_at(message, 4) == 1, "a DNS query needs one question");
    let mut at = 12;
    let mut labels = Vec::new();
    loop {
        ensure!(at < message.len(), "truncated DNS name");
        let length = usize::from(message[at]);
        at += 1;
        if length == 0 {
            break;
        }
        // Compression never appears in a question's first name.
        ensure!(length < 64, "unsupported DNS label");
        ensure!(at + length <= message.len(), "truncated DNS label");
        labels.push(String::from_utf8_lossy(&message[at..at + length]).to_ascii_lowercase());
        at += length;
    }
    ensure!(at + 4 <= message.len(), "truncated DNS question");
    Ok(Query {
        id: u16_at(message, 0),
        flags,
        name: labels.join("."),
        kind: u16_at(message, at),
        class: u16_at(message, at + 2),
        question: message[12..at + 4].to_vec(),
    })
}

fn encode_name(name: &str, out: &mut Vec<u8>) {
    for label in name.split('.').filter(|label| !label.is_empty()) {
        let bytes = &label.as_bytes()[..label.len().min(63)];
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.push(0);
}

/// A reply to `query` with `records`, which answer its question.
pub fn reply(query: &Query, rcode: u8, records: &[Record]) -> Vec<u8> {
    // QR, the query's opcode and RD, then RA and the response code.
    let flags = 0x8000 | (query.flags & 0x7900) | 0x0080 | u16::from(rcode & 0xf);
    let mut out = Vec::with_capacity(512);
    for field in [query.id, flags, 1, records.len() as u16, 0, 0] {
        out.extend_from_slice(&field.to_be_bytes());
    }
    out.extend_from_slice(&query.question);
    for record in records {
        // The answer's name points at the question's.
        out.extend_from_slice(&[0xc0, 12]);
        let (kind, data) = match record {
            Record::A(address) => (A, address.octets().to_vec()),
            Record::Ptr(name) => {
                let mut data = Vec::new();
                encode_name(name, &mut data);
                (PTR, data)
            }
        };
        for field in [kind, CLASS_IN] {
            out.extend_from_slice(&field.to_be_bytes());
        }
        out.extend_from_slice(&TTL.to_be_bytes());
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(&data);
    }
    out
}

/// The address a `d.c.b.a.in-addr.arpa` name stands for.
pub fn reverse_address(name: &str) -> Option<Ipv4Addr> {
    let digits = name.strip_suffix(".in-addr.arpa")?;
    let octets: Vec<u8> = digits
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    let [d, c, b, a] = <[u8; 4]>::try_from(octets).ok()?;
    Some(Ipv4Addr::new(a, b, c, d))
}

/// The ID of a DNS message, and a copy with another one.
pub fn id(message: &[u8]) -> Option<u16> {
    (message.len() >= 12).then(|| u16_at(message, 0))
}

pub fn with_id(message: &[u8], id: u16) -> Vec<u8> {
    let mut copy = message.to_vec();
    copy[..2].copy_from_slice(&id.to_be_bytes());
    copy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str, kind: u16) -> Vec<u8> {
        let mut message = vec![0xab, 0xcd, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_name(name, &mut message);
        message.extend_from_slice(&kind.to_be_bytes());
        message.extend_from_slice(&CLASS_IN.to_be_bytes());
        message
    }

    #[test]
    fn queries_parse_to_a_lowercase_name_and_type() {
        let parsed = parse(&query("Web.Example.", A)).unwrap();
        assert_eq!(parsed.id, 0xabcd);
        assert_eq!(parsed.name, "web.example");
        assert_eq!((parsed.kind, parsed.class), (A, CLASS_IN));
    }

    #[test]
    fn malformed_messages_are_refused() {
        assert!(parse(&[0; 5]).is_err());
        let mut answer = query("web", A);
        answer[2] |= 0x80;
        assert!(parse(&answer).is_err(), "a response is not a query");
        let mut two = query("web", A);
        two[5] = 2;
        assert!(parse(&two).is_err());
        let truncated = query("web", A);
        assert!(parse(&truncated[..truncated.len() - 2]).is_err());
        let mut long = query("web", A);
        long[12] = 70;
        assert!(parse(&long).is_err());
    }

    #[test]
    fn replies_answer_the_question_with_records() {
        let parsed = parse(&query("web", A)).unwrap();
        let message = reply(
            &parsed,
            NOERROR,
            &[
                Record::A(Ipv4Addr::new(10, 0, 0, 2)),
                Record::A(Ipv4Addr::new(10, 0, 0, 3)),
            ],
        );
        assert_eq!(&message[..2], &[0xab, 0xcd]);
        // QR, RD and RA set, NOERROR, one question, two answers.
        assert_eq!(u16_at(&message, 2), 0x8180);
        assert_eq!((u16_at(&message, 4), u16_at(&message, 6)), (1, 2));
        let question_end = 12 + 5 + 4;
        assert_eq!(&message[12..question_end], &query("web", A)[12..]);
        assert_eq!(
            &message[question_end..question_end + 16],
            &[0xc0, 12, 0, 1, 0, 1, 0, 0, 2, 0x58, 0, 4, 10, 0, 0, 2]
        );
        let ptr = reply(&parsed, NOERROR, &[Record::Ptr("db".into())]);
        assert!(ptr.ends_with(&[0, 4, 2, b'd', b'b', 0]));
        let failed = reply(&parse(&query("x", A)).unwrap(), SERVFAIL, &[]);
        assert_eq!(u16_at(&failed, 2) & 0xf, 2);
    }

    #[test]
    fn reverse_names_map_to_addresses() {
        assert_eq!(
            reverse_address("2.0.30.172.in-addr.arpa"),
            Some(Ipv4Addr::new(172, 30, 0, 2))
        );
        assert_eq!(reverse_address("2.0.30.in-addr.arpa"), None);
        assert_eq!(reverse_address("example.com"), None);
    }

    #[test]
    fn ids_are_swapped_for_forwarding() {
        let message = query("web", A);
        assert_eq!(id(&message), Some(0xabcd));
        assert_eq!(id(&with_id(&message, 7)), Some(7));
        assert_eq!(id(&[1, 2]), None);
    }
}

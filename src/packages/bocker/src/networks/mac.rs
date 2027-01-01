//! MAC addresses of containers on user-defined networks.

use std::{fmt, io::Read, str::FromStr};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Mac(pub [u8; 6]);

impl Mac {
    /// A random address that no manufacturer has, and that is not a group's.
    pub fn random() -> Result<Self> {
        let mut bytes = [0; 6];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        bytes[0] = bytes[0] & !1 | 2;
        Ok(Self(bytes))
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

impl FromStr for Mac {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let separator = if text.contains('-') { '-' } else { ':' };
        let bytes: Option<Vec<u8>> = text
            .split(separator)
            .map(|part| {
                let digits = part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit());
                digits.then(|| u8::from_str_radix(part, 16).ok())?
            })
            .collect();
        let bytes: [u8; 6] = bytes
            .and_then(|bytes| bytes.try_into().ok())
            .with_context(|| format!("{text:?} is not a MAC address, such as 02:42:ac:11:00:02"))?;
        ensure!(
            bytes[0] & 1 == 0 && bytes != [0; 6],
            "{text} cannot be the MAC address of one container: the first part must be even, \
             and not all can be zero"
        );
        Ok(Self(bytes))
    }
}

impl TryFrom<String> for Mac {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<Mac> for String {
    fn from(mac: Mac) -> Self {
        mac.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_and_written_as_docker_does() {
        for text in ["02:42:ac:11:00:0a", "02-42-AC-11-00-0A"] {
            assert_eq!(
                text.parse::<Mac>().unwrap().to_string(),
                "02:42:ac:11:00:0a"
            );
        }
        for wrong in [
            "",
            "bad",
            "02:42:ac:11:00",
            "02:42:ac:11:00:0a:01",
            "02:42:ac:11:00:+a",
            "03:42:ac:11:00:09",
            "00:00:00:00:00:00",
        ] {
            assert!(wrong.parse::<Mac>().is_err(), "{wrong}");
        }
        let random = Mac::random().unwrap();
        assert_eq!(random.to_string().parse::<Mac>().unwrap(), random);
    }
}

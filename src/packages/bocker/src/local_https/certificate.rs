//! The certificate for this computer's own names, and its files.

use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints, SerialNumber,
};
use serde::{Deserialize, Serialize};

const NAMES: [&str; 3] = ["localhost", "127.0.0.1", "::1"];
const DAY: u64 = 24 * 60 * 60;
/// Apple refuses server certificates for more than 825 days.
const DAYS: u64 = 820;

#[derive(Clone, Serialize, Deserialize)]
pub struct Info {
    /// The signer's name, which no other certificate has.
    pub name: String,
    /// The signer's serial number, in hexadecimal.
    pub serial: String,
    /// In seconds since 1970.
    expires: u64,
}

/// A certificate in PEM with its key, and the one that signed it. Trusting
/// the signer, and not the certificate itself, is what every system and
/// browser supports.
#[derive(Serialize, Deserialize)]
pub struct Local {
    #[serde(skip)]
    folder: PathBuf,
    pub info: Info,
    pub authority: String,
    pub certificate: String,
    pub key: String,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

impl Local {
    /// Makes a new one in `folder`. The signing key lives only in this
    /// function: whoever gets such a key could pose as any website on a
    /// computer that trusts it. The signer may also sign only for `NAMES`.
    pub fn create(folder: &Path) -> Result<Self> {
        let mut serial = [0; 16];
        getrandom::fill(&mut serial).context("read random bytes")?;
        // Positive, and as long in every notation.
        serial[0] = serial[0] & 0x3f | 0x40;
        let hex: String = serial.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = format!("Bocker on this computer {}", &hex[..12]);
        let (start, expires) = (now() - DAY, now() + DAYS * DAY);
        let time = |seconds| rcgen::date_time_ymd(1970, 1, 1) + Duration::from_secs(seconds);
        let titled = |title: &str| {
            let mut names = DistinguishedName::new();
            names.push(DnType::CommonName, title);
            names
        };

        let mut signer = CertificateParams::default();
        signer.distinguished_name = titled(&name);
        signer.serial_number = Some(SerialNumber::from_slice(&serial));
        (signer.not_before, signer.not_after) = (time(start), time(expires));
        signer.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        signer.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        signer.name_constraints = Some(NameConstraints {
            permitted_subtrees: NAMES
                .iter()
                .map(|name| match name.parse::<IpAddr>() {
                    Ok(address) => {
                        let bits = if address.is_ipv4() { 32 } else { 128 };
                        GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(address, bits))
                    }
                    Err(_) => GeneralSubtree::DnsName((*name).to_owned()),
                })
                .collect(),
            excluded_subtrees: Vec::new(),
        });
        let signing_key = KeyPair::generate()?;
        let authority = signer.self_signed(&signing_key)?.pem();

        let mut server = CertificateParams::new(NAMES.map(String::from))?;
        server.distinguished_name = titled("localhost");
        (server.not_before, server.not_after) = (time(start), time(expires));
        server.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        server.use_authority_key_identifier_extension = true;
        let key = KeyPair::generate()?;
        let certificate = server
            .signed_by(&key, &Issuer::from_params(&signer, &signing_key))?
            .pem();

        let local = Self {
            folder: folder.to_path_buf(),
            info: Info {
                name,
                serial: hex,
                expires,
            },
            authority,
            certificate,
            key: key.serialize_pem(),
        };
        local.save()?;
        Ok(local)
    }

    pub fn load(folder: &Path) -> Result<Option<Self>> {
        let read = |name: &str| {
            let path = folder.join(name);
            fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
        };
        // Written last, so without it the others are not complete.
        if !folder.join("info.json").exists() {
            return Ok(None);
        }
        Ok(Some(Self {
            folder: folder.to_path_buf(),
            info: serde_json::from_str(&read("info.json")?).context("read info.json")?,
            authority: read("ca.pem")?,
            certificate: read("cert.pem")?,
            key: read("key.pem")?,
        }))
    }

    fn save(&self) -> Result<()> {
        Self::delete(&self.folder)?;
        crate::machine::create_private(&self.folder)
            .with_context(|| format!("create {}", self.folder.display()))?;
        let info = serde_json::to_string(&self.info)?;
        for (name, text) in [
            ("ca.pem", &self.authority),
            ("cert.pem", &self.certificate),
            ("key.pem", &self.key),
            ("info.json", &info),
        ] {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let path = self.folder.join(name);
            options
                .open(&path)
                .and_then(|mut file| file.write_all(text.as_bytes()))
                .with_context(|| format!("write {}", path.display()))?;
        }
        Ok(())
    }

    pub fn delete(folder: &Path) -> Result<()> {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).with_context(|| format!("delete {}", folder.display()))
            }
            _ => Ok(()),
        }
    }

    /// All of it as text, for a guest.
    pub fn bundle(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn install(folder: &Path, bundle: &str) -> Result<()> {
        let mut local: Self = serde_json::from_str(bundle).context("read the certificate")?;
        ensure!(
            ureq::tls::Certificate::from_pem(local.authority.as_bytes()).is_ok(),
            "the certificate is damaged"
        );
        local.folder = folder.to_path_buf();
        local.save()
    }

    pub fn days_left(&self) -> i64 {
        (self.info.expires as i64 - now() as i64).div_euclid(DAY as i64)
    }

    /// The file that programs with their own list of trusted ones can take.
    pub fn authority_path(&self) -> PathBuf {
        self.folder.join("ca.pem")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rustls::{
        client::danger::ServerCertVerifier,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    };

    use super::*;

    /// Asks the verifier of this system, so on macOS and Windows also whether
    /// it understands the limits on the signer. It trusts the signer for this
    /// one test only.
    #[test]
    fn the_system_accepts_it_for_this_computer_only() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("https");
        let local = Local::create(&folder).unwrap();
        let der = |pem: &str| CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots(
            [der(&local.authority)],
            provider,
        )
        .unwrap();
        let verify = |name: &str| {
            verifier.verify_server_cert(
                &der(&local.certificate),
                &[],
                &ServerName::try_from(name.to_owned()).unwrap(),
                &[],
                UnixTime::now(),
            )
        };
        for name in NAMES {
            verify(name).unwrap_or_else(|error| panic!("{name}: {error}"));
        }
        for name in ["example.com", "127.0.0.2"] {
            assert!(verify(name).is_err(), "{name}");
        }
        assert!(PrivateKeyDer::from_pem_slice(local.key.as_bytes()).is_ok());
    }

    #[test]
    fn a_copy_is_the_same_and_an_incomplete_one_counts_as_none() {
        let temp = tempfile::tempdir().unwrap();
        let (here, there) = (temp.path().join("here"), temp.path().join("there"));
        let local = Local::create(&here).unwrap();
        Local::install(&there, &local.bundle().unwrap()).unwrap();
        let copy = Local::load(&there).unwrap().unwrap();
        assert_eq!(copy.bundle().unwrap(), local.bundle().unwrap());
        assert!(copy.authority_path().starts_with(&there));
        assert!((DAYS as i64 - 1..=DAYS as i64).contains(&copy.days_left()));
        assert!(Local::install(&there, "{}").is_err());
        fs::remove_file(there.join("info.json")).unwrap();
        assert!(Local::load(&there).unwrap().is_none());
    }
}

//! The lists of trusted certificates on this computer: the system's, and
//! those of browsers that keep their own.

use std::{
    ffi::{OsStr, OsString},
    fmt, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};

use super::certificate::Local;

pub enum Place {
    /// The user's login keychain. macOS asks for the user's password.
    Keychain {
        security: PathBuf,
        keychain: PathBuf,
    },
    /// The user's root store. Windows shows the certificate and asks.
    Windows { certutil: PathBuf },
    /// A folder that a program of the distribution reads, as root.
    System {
        folder: PathBuf,
        extension: &'static str,
        added: &'static [&'static str],
        removed: &'static [&'static str],
    },
    /// An NSS database, which Chrome and Firefox have on Linux.
    Nss {
        browser: &'static str,
        folder: PathBuf,
    },
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keychain { .. } => f.write_str("your login keychain"),
            Self::Windows { .. } => f.write_str("your trusted root certificates"),
            Self::System { folder, .. } => {
                write!(f, "the system's certificates in {}", folder.display())
            }
            Self::Nss { browser, folder } => write!(f, "{browser}, in {}", folder.display()),
        }
    }
}

/// A folder, the extension that its files need, and the commands that read it
/// again after a certificate came and after one went.
type System = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);
const TRUST: &[&str] = &["trust", "extract-compat"];
const EXTRACT: &[&str] = &["update-ca-trust", "extract"];
const UPDATE: &[&str] = &["update-ca-certificates"];
/// Without `--fresh`, a link to the deleted file stays in /etc/ssl/certs.
const FRESH: &[&str] = &["update-ca-certificates", "--fresh"];
const SYSTEMS: [System; 4] = [
    ("etc/pki/ca-trust/source/anchors", "pem", EXTRACT, EXTRACT),
    ("usr/local/share/ca-certificates", "crt", UPDATE, FRESH),
    (
        "etc/ca-certificates/trust-source/anchors",
        "crt",
        TRUST,
        TRUST,
    ),
    ("usr/share/pki/trust/anchors", "pem", UPDATE, FRESH),
];

/// The lists on this computer, with the certificate or without.
pub fn places() -> Vec<Place> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home
            .map(|home| Place::Keychain {
                security: "/usr/bin/security".into(),
                keychain: home.join("Library/Keychains/login.keychain-db"),
            })
            .into_iter()
            .collect();
    }
    if cfg!(windows) {
        // Not the certutil of NSS, which can come first in PATH.
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let certutil = PathBuf::from(windows).join("System32").join("certutil.exe");
        return vec![Place::Windows { certutil }];
    }
    // Tests have a folder in place of the system's.
    let root = std::env::var_os("BOCKER_TEST_TRUST_ROOT").map_or("/".into(), PathBuf::from);
    let system = SYSTEMS
        .iter()
        .find(|(folder, ..)| root.join(folder).is_dir());
    let mut places: Vec<_> = system
        .map(|(folder, extension, added, removed)| Place::System {
            folder: root.join(folder),
            extension,
            added,
            removed,
        })
        .into_iter()
        .collect();
    if let Some(home) = home {
        let data =
            std::env::var_os("XDG_DATA_HOME").map_or(home.join(".local/share"), PathBuf::from);
        places.extend(databases(&home, &data));
    }
    places
}

/// The databases of Chrome and the browsers made from it, and one in each
/// Firefox profile.
fn databases(home: &Path, data: &Path) -> Vec<Place> {
    let mut found = Vec::new();
    let mut add = |browser, folder: PathBuf| {
        if folder.join("cert9.db").is_file() {
            found.push(Place::Nss { browser, folder });
        }
    };
    add("Chrome or Chromium", home.join(".pki/nssdb"));
    add("Chrome or Chromium", data.join("pki/nssdb"));
    add("Chromium", home.join("snap/chromium/current/.pki/nssdb"));
    for profiles in [
        ".mozilla/firefox",
        ".config/mozilla/firefox",
        "snap/firefox/common/.mozilla/firefox",
        ".var/app/org.mozilla.firefox/.mozilla/firefox",
    ] {
        let profiles = fs::read_dir(home.join(profiles)).into_iter().flatten();
        let mut profiles: Vec<_> = profiles.flatten().map(|entry| entry.path()).collect();
        profiles.sort();
        for profile in profiles {
            add("Firefox", profile);
        }
    }
    found
}

/// `PATH` of a user often lacks the folders of the system's own tools.
fn find(program: &str) -> io::Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin".into(), "/sbin".into()])
        .map(|folder| folder.join(program))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{program} is not installed"),
            )
        })
}

fn nss_certutil() -> Result<PathBuf> {
    find("certutil").context(
        "install it (the package libnss3-tools, nss-tools or nss), and run the command again",
    )
}

/// Runs a program that may ask the user something. Its own output is no help
/// to them unless it fails.
fn execute(program: &Path, args: &[OsString]) -> Result<()> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .with_context(|| format!("run {}", program.display()))?;
    if !output.status.success() {
        let said = [output.stderr, output.stdout].concat();
        let words = [&[program.as_os_str().to_owned()][..], args].concat();
        bail!(
            "`{}` failed ({}) {}",
            words.join(OsStr::new(" ")).display(),
            output.status,
            String::from_utf8_lossy(&said).trim()
        );
    }
    Ok(())
}

/// Bocker itself refuses to run as root.
fn as_root<S: Into<OsString> + Clone>(program: &str, args: &[S]) -> Result<()> {
    let program = find(program)?;
    let sudo = find("sudo").with_context(|| format!("{} needs root", program.display()))?;
    let args: Vec<_> = [program.into_os_string()]
        .into_iter()
        .chain(args.iter().cloned().map(Into::into))
        .collect();
    // sudo asks on the terminal itself.
    execute(&sudo, &args)
}

/// Whether a program that changes nothing succeeds, and what it prints.
fn query(program: &Path, args: &[OsString]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

macro_rules! args {
    ($($arg:expr),* $(,)?) => { [$(OsString::from($arg)),*] };
}

fn nss(folder: &Path) -> OsString {
    let mut database = OsString::from("sql:");
    database.push(folder);
    database
}

impl Place {
    /// What the user has to do for a change.
    pub fn asks(&self) -> &'static str {
        match self {
            Self::Keychain { .. } => " (macOS asks for your password)",
            Self::Windows { .. } => " (Windows asks if you are sure)",
            Self::System { .. } => " (sudo may ask for your password)",
            Self::Nss { .. } => "",
        }
    }

    fn file(&self, local: &Local) -> Option<PathBuf> {
        match self {
            Self::System {
                folder, extension, ..
            } => {
                // Its own name, as other users may have one too.
                Some(folder.join(format!("bocker-{}.{extension}", local.info.serial)))
            }
            _ => None,
        }
    }

    pub fn trusts(&self, local: &Local) -> bool {
        let name = &local.info.name;
        match self {
            Self::Keychain { security, .. } => {
                query(security, &args!["dump-trust-settings"]).is_some_and(|all| all.contains(name))
            }
            Self::Windows { certutil } => query(
                certutil,
                &args!["-user", "-store", "Root", &local.info.serial],
            )
            .is_some(),
            Self::System { .. } => self.file(local).is_some_and(|file| file.exists()),
            Self::Nss { folder, .. } => match nss_certutil() {
                Ok(certutil) => {
                    query(&certutil, &args!["-L", "-d", nss(folder), "-n", name]).is_some()
                }
                // The name in the file is a sign that it may still be there.
                Err(_) => fs::read(folder.join("cert9.db")).is_ok_and(|bytes| {
                    bytes
                        .windows(name.len())
                        .any(|part| part == name.as_bytes())
                }),
            },
        }
    }

    fn add(&self, local: &Local) -> Result<()> {
        let authority = local.authority_path();
        match self {
            // For websites only, and for this user only.
            Self::Keychain { security, keychain } => execute(
                security,
                &args![
                    "add-trusted-cert", "-r", "trustRoot", "-p", "ssl", "-k", keychain, authority,
                ],
            )
            .context("macOS did not add it. It asks for your password on the Mac's own screen, so this doesn't work over SSH"),
            Self::Windows { certutil } => {
                execute(certutil, &args!["-user", "-addstore", "Root", authority])
            }
            Self::System { added, .. } => {
                let file = self.file(local).context("no file for the certificate")?;
                as_root("install", &args!["-m", "644", authority, file])?;
                as_root(added[0], &added[1..])
            }
            // C: may sign for websites, and nothing else.
            Self::Nss { folder, .. } => execute(
                &nss_certutil()?,
                &args![
                    "-A", "-d", nss(folder), "-n", &local.info.name, "-t", "C,,", "-i", authority,
                ],
            ),
        }
    }

    fn remove(&self, local: &Local) -> Result<()> {
        let name = &local.info.name;
        match self {
            Self::Keychain { security, keychain } => {
                if self.trusts(local) {
                    execute(
                        security,
                        &args!["remove-trusted-cert", local.authority_path()],
                    )?;
                }
                // The certificate stays in the keychain when its trust goes.
                let found = query(security, &args!["find-certificate", "-c", name, keychain]);
                if found.is_some() {
                    execute(security, &args!["delete-certificate", "-c", name, keychain])?;
                }
            }
            _ if !self.trusts(local) => {}
            Self::Windows { certutil } => execute(
                certutil,
                &args!["-user", "-delstore", "Root", &local.info.serial],
            )?,
            Self::System { removed, .. } => {
                let file = self.file(local).context("no file for the certificate")?;
                as_root("rm", &args!["-f", &file])?;
                if let Err(error) = as_root(removed[0], &removed[1..]) {
                    // Back, so that the next try knows that there is work.
                    let _ = as_root("install", &args!["-m", "644", local.authority_path(), file]);
                    return Err(error);
                }
            }
            Self::Nss { folder, .. } => execute(
                &nss_certutil()?,
                &args!["-D", "-d", nss(folder), "-n", name],
            )?,
        }
        Ok(())
    }
}

/// Changes each place, also after one fails.
fn each<'a>(
    places: impl IntoIterator<Item = &'a Place>,
    change: impl Fn(&Place) -> Result<()>,
) -> Result<()> {
    let failed: Vec<_> = places
        .into_iter()
        .filter_map(|place| {
            change(place)
                .err()
                .map(|error| format!("{place}: {error:#}"))
        })
        .collect();
    ensure!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

pub fn add(local: &Local, places: &[&Place]) -> Result<()> {
    each(places.iter().copied(), |place| place.add(local))
        .context("some of this computer doesn't trust the certificate yet")
}

pub fn remove(local: &Local) -> Result<()> {
    let places = places();
    for place in places.iter().filter(|place| place.trusts(local)) {
        println!("Removing it from {place}{}.", place.asks());
    }
    each(&places, |place| place.remove(local))
        .context("some of this computer still trusts the certificate, so Bocker keeps its files")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A stand-in for the system's tool that logs what it is asked, and
    /// knows the certificate once it has been added.
    fn tool(folder: &Path, added: &str, removed: &str) -> PathBuf {
        let path = folder.join("tool");
        let (log, state) = (folder.join("log"), folder.join("state"));
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{log}'\ncase \"$*\" in\n  *{added}*) cp \"$FILE\" '{state}' ;;\n  *{removed}*) rm '{state}' ;;\n  *) cat '{state}' ;;\nesac\n",
            log = log.display(),
            state = state.display()
        )
        .replace("\"$FILE\"", &format!("'{}'", folder.join("name").display()));
        // A copy by another process, so that no other test's child holds it
        // open for writing when it starts.
        let source = folder.join("source");
        fs::write(&source, script).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            Command::new("cp")
                .args([&source, &path])
                .status()
                .unwrap()
                .success()
        );
        path
    }

    fn goes_and_comes(place: impl Fn(PathBuf) -> Place, added: &str, removed: &str) -> String {
        let temp = tempfile::tempdir().unwrap();
        let local = Local::create(&temp.path().join("https")).unwrap();
        fs::write(temp.path().join("name"), &local.info.name).unwrap();
        let place = place(tool(temp.path(), added, removed));
        assert!(!place.trusts(&local));
        place.add(&local).unwrap();
        assert!(place.trusts(&local));
        place.remove(&local).unwrap();
        assert!(!place.trusts(&local));
        let log = fs::read_to_string(temp.path().join("log")).unwrap();
        log.replace(&local.authority_path().display().to_string(), "CA")
            .replace(&local.info.name, "NAME")
            .replace(&local.info.serial, "SERIAL")
    }

    #[test]
    fn a_keychain_trusts_it_for_this_user_and_for_websites() {
        let place = |security| Place::Keychain {
            security,
            keychain: "KEYCHAIN".into(),
        };
        let log = goes_and_comes(place, "add-trusted-cert", "delete-certificate");
        for line in [
            "add-trusted-cert -r trustRoot -p ssl -k KEYCHAIN CA",
            "remove-trusted-cert CA",
            "delete-certificate -c NAME KEYCHAIN",
        ] {
            assert!(log.lines().any(|said| said == line), "{line}: {log}");
        }
    }

    #[test]
    fn windows_trusts_it_for_this_user() {
        let log = goes_and_comes(
            |certutil| Place::Windows { certutil },
            "-addstore",
            "-delstore",
        );
        for line in ["-user -addstore Root CA", "-user -delstore Root SERIAL"] {
            assert!(log.lines().any(|said| said == line), "{line}: {log}");
        }
    }
}

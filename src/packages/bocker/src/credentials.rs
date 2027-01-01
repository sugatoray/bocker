//! Registry logins in the credential store of this computer: the macOS
//! keychain, the Windows Credential Manager, or the Secret Service of a Linux
//! desktop. Each login is one entry of Bocker's own, under the registry's
//! address, so that Docker's and Git's logins stay as they are.
//!
//! On macOS and Windows a command runs in the Bocker VM, which can't reach the
//! store. It asks through the guest agent (`adopt`), and the client on this
//! computer answers (`answer`), for as long as the command runs.

use serde::{Deserialize, Serialize};

#[cfg_attr(target_os = "macos", path = "credentials/macos.rs")]
#[cfg_attr(windows, path = "credentials/windows.rs")]
#[cfg_attr(
    not(any(target_os = "macos", windows)),
    path = "credentials/secret_service.rs"
)]
mod system;

/// The descriptor on which the guest agent takes a command's questions.
#[cfg(engine)]
pub const CHANNEL: &str = "BOCKER_CREDENTIALS_FD";
/// `auto`, or `file` to save logins as readable text without a warning.
const CHOICE: &str = "BOCKER_CREDENTIAL_STORE";

/// Why the store didn't do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// The user wants the file.
    Declined,
    /// There is no store here, or this session can't reach it.
    Unavailable(String),
    /// The store refused.
    Failed(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Declined => write!(f, "{CHOICE} is file"),
            Problem::Unavailable(reason) | Problem::Failed(reason) => f.write_str(reason),
        }
    }
}

/// What to do with the login of one registry, by its address such as
/// `https://ghcr.io`.
#[derive(Serialize, Deserialize)]
pub enum Request {
    Save { registry: String, login: String },
    Load { registry: String },
    Forget { registry: String },
}

/// The login of a `Load`, if there is one.
type Answer = Result<Option<String>, Problem>;

fn chosen(choice: Option<&str>) -> Result<(), Problem> {
    match choice {
        None | Some("" | "auto") => Ok(()),
        Some("file") => Err(Problem::Declined),
        Some(other) => Err(Problem::Failed(format!(
            "{CHOICE} must be auto or file, not {other:?}"
        ))),
    }
}

fn perform(request: &Request) -> Answer {
    match request {
        Request::Save { registry, login } => {
            let choice =
                std::env::var_os(CHOICE).map(|choice| choice.to_string_lossy().into_owned());
            chosen(choice.as_deref())?;
            system::save(registry, login).map(|()| None)
        }
        Request::Load { registry } => system::load(registry),
        Request::Forget { registry } => system::forget(registry).map(|()| None),
    }
}

/// Answers a question from the Bocker VM with this computer's store.
pub fn answer(question: &[u8]) -> Vec<u8> {
    let answer = match serde_json::from_slice(question) {
        Ok(request) => perform(&request),
        Err(error) => Err(Problem::Failed(format!("unknown request: {error}"))),
    };
    serde_json::to_vec(&answer).expect("an answer serializes")
}

/// The `X-Registry-Auth` header with this computer's login for the registry
/// of `image`. The VM's Engine API has no way to ask for it.
pub fn engine_header(image: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::URL_SAFE};
    let login = system::load(&address(image)?).ok()??;
    Some(URL_SAFE.encode(login))
}

/// Where the Engine API pulls `image` from, as `bocker login` saves it.
fn address(image: &str) -> Option<String> {
    let host = match image.split_once('/') {
        Some((host, _)) if host.contains(['.', ':']) || host == "localhost" => host,
        _ => "docker.io",
    };
    let host = match host {
        "docker.io" | "index.docker.io" => "registry-1.docker.io",
        host => host,
    };
    let url = url::Url::parse(&format!("https://{host}")).ok()?;
    let local = match url.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(name) => name == "localhost",
    };
    let url = match local {
        true => url::Url::parse(&format!("http://{host}")).ok()?,
        false => url,
    };
    Some(url.origin().ascii_serialization())
}

#[cfg(engine)]
pub use asking::{adopt, forget, in_vm, load, save};

/// The engine's side: a command asks the client through the guest agent, or
/// uses the store itself when it runs on this computer.
#[cfg(engine)]
mod asking {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    use std::sync::{Mutex, OnceLock};

    use super::{Answer, CHANNEL, Problem, Request, perform};
    use crate::bridge::protocol::Frame;

    static AGENT: OnceLock<Mutex<UnixStream>> = OnceLock::new();

    /// Takes the guest agent's connection out of the environment, before this
    /// process starts a thread or another program.
    pub fn adopt() {
        let Some(number) = std::env::var_os(CHANNEL) else {
            return;
        };
        // SAFETY: no other thread runs yet.
        unsafe { std::env::remove_var(CHANNEL) };
        let Some(number) = number.to_str().and_then(|n| n.parse::<i32>().ok()) else {
            return;
        };
        // Containers and helpers must not get it. This also fails for a
        // number that isn't an open descriptor.
        if number > 2 && unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) } == 0 {
            // SAFETY: the agent opened the descriptor for this process only.
            let _ = AGENT.set(Mutex::new(UnixStream::from(unsafe {
                OwnedFd::from_raw_fd(number)
            })));
        }
    }

    /// Whether this command runs in the Bocker VM for a client that answers.
    pub fn in_vm() -> bool {
        AGENT.get().is_some()
    }

    fn ask(request: &Request) -> Answer {
        let Some(agent) = AGENT.get() else {
            return perform(request);
        };
        let agent = agent.lock().unwrap();
        let question = serde_json::to_vec(request).expect("a request serializes");
        let lost = |error: &dyn std::fmt::Display| {
            Problem::Failed(format!(
                "this computer's credential store gave no answer: {error}"
            ))
        };
        Frame::Credentials(question)
            .write_to(&*agent)
            .map_err(|error| lost(&error))?;
        match Frame::read_from(&*agent) {
            Ok(Some(Frame::CredentialsAnswer(answer))) => {
                serde_json::from_slice(&answer).map_err(|error| lost(&error))?
            }
            Ok(_) => Err(lost(&"the client left")),
            Err(error) => Err(lost(&error)),
        }
    }

    pub fn save(registry: &str, login: String) -> Result<(), Problem> {
        ask(&Request::Save {
            registry: registry.to_owned(),
            login,
        })
        .map(drop)
    }

    pub fn load(registry: &str) -> Answer {
        ask(&Request::Load {
            registry: registry.to_owned(),
        })
    }

    /// Removes a login. One that isn't there is no problem.
    pub fn forget(registry: &str) -> Result<(), Problem> {
        ask(&Request::Forget {
            registry: registry.to_owned(),
        })
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_address_that_login_saves() {
        for (image, expected) in [
            ("nginx", "https://registry-1.docker.io"),
            ("me/app:1", "https://registry-1.docker.io"),
            ("docker.io/me/app", "https://registry-1.docker.io"),
            ("ghcr.io/me/app:1", "https://ghcr.io"),
            (
                "Registry.example.org:5000/a",
                "https://registry.example.org:5000",
            ),
            ("registry.example.org:443/a", "https://registry.example.org"),
            ("localhost/a", "http://localhost"),
            ("127.0.0.1:5000/a@sha256:12", "http://127.0.0.1:5000"),
            ("[::1]:5000/a", "http://[::1]:5000"),
        ] {
            assert_eq!(address(image).as_deref(), Some(expected), "{image}");
        }
    }

    #[test]
    fn the_file_is_the_users_choice() {
        for auto in [None, Some(""), Some("auto")] {
            assert_eq!(chosen(auto), Ok(()));
        }
        assert_eq!(chosen(Some("file")), Err(Problem::Declined));
        assert!(matches!(chosen(Some("File")), Err(Problem::Failed(_))));
    }

    #[test]
    fn an_unknown_question_gets_an_answer() {
        let answer: Answer = serde_json::from_slice(&answer(b"{\"Rename\":{}}")).unwrap();
        assert!(matches!(answer, Err(Problem::Failed(_))));
    }

    /// With the real store. Linux has none on a server, so there
    /// `registry_push.rs` uses a stand-in.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn the_systems_store_keeps_replaces_and_forgets_a_login() {
        let registry = format!("https://test-{}.invalid", std::process::id());
        assert_eq!(system::load(&registry), Ok(None));
        assert_eq!(system::forget(&registry), Ok(()));
        for login in ["{\"password\":\"one\"}", "{\"password\":\"zwei ü\"}"] {
            assert_eq!(system::save(&registry, login), Ok(()));
            assert_eq!(system::load(&registry), Ok(Some(login.to_owned())));
        }
        assert_eq!(system::forget(&registry), Ok(()));
        assert_eq!(system::load(&registry), Ok(None));
    }
}

//! `bocker registry https` and `registry serve --https`. No test may change
//! the certificates that this computer trusts: `BOCKER_TEST_TRUST_ROOT` stands
//! in for `/`, `HOME` is a temporary folder, and `PATH` holds stand-ins.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

const BOCKER: &str = env!("CARGO_BIN_EXE_bocker");
const ANCHORS: &str = "usr/local/share/ca-certificates";

/// NSS's certutil, with a file for each certificate in the database's folder.
const CERTUTIL: &str = r#"#!/bin/sh
echo "certutil $*" >> "$LOG"
while [ $# -gt 0 ]; do
  case "$1" in
    -A|-D|-L) action=$1 ;;
    -n) name=$2; shift ;;
    -i) input=$2; shift ;;
    -d) database=${2#sql:}; shift ;;
    -t) shift ;;
  esac
  shift
done
[ ! -e "$database/locked" ] || { echo "the database is locked" >&2; exit 1; }
case "$action" in
  -A) cp "$input" "$database/$name" ;;
  -D) rm "$database/$name" ;;
  -L) cat "$database/$name" ;;
esac
"#;

struct Computer {
    temp: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        for folder in ["bin", "user", &format!("root/{ANCHORS}")] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let computer = Self { temp };
        computer.program("certutil", CERTUTIL);
        computer.program(
            "update-ca-certificates",
            "#!/bin/sh\necho \"update-ca-certificates $*\" >> \"$LOG\"\n",
        );
        computer.program(
            "sudo",
            "#!/bin/sh\necho \"sudo $*\" >> \"$LOG\"\nexec \"$@\"\n",
        );
        for tool in ["cp", "rm", "cat", "install", "sh"] {
            let real = ["/usr/bin", "/bin"]
                .map(|folder| Path::new(folder).join(tool))
                .into_iter()
                .find(|path| path.exists())
                .unwrap();
            symlink(real, root.join("bin").join(tool)).unwrap();
        }
        computer
    }

    fn program(&self, name: &str, text: &str) {
        // A copy by another process: a program that this one still has open
        // for writing, also through another test's child, can't start.
        let source = self.path(name);
        fs::write(&source, text).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        let target = self.path("bin").join(name);
        let _ = fs::remove_file(&target);
        succeeded(Command::new("cp").args([source, target]).output().unwrap());
    }

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn files(&self) -> PathBuf {
        self.path("store/registry/https")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BOCKER);
        command
            .args(args)
            .env("BOCKER_HOME", self.path("store"))
            .env("BOCKER_TEST_TRUST_ROOT", self.path("root"))
            .env("HOME", self.path("user"))
            .env("PATH", self.path("bin"))
            .env("LOG", self.path("log"))
            .env("DOCKER_CONFIG", self.path("no-docker-config"))
            .env("BOCKER_CREDENTIAL_STORE", "file")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("BOCKER_HOST")
            .env_remove("BOCKER_MACHINE_DRIVER")
            .env_remove("SSL_CERT_FILE")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        succeeded(self.run(args))
    }

    fn fails(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?} succeeded");
        text(&output.stderr)
    }

    fn log(&self) -> String {
        fs::read_to_string(self.path("log")).unwrap_or_default()
    }

    /// A browser's NSS database in the user's home folder.
    fn browser(&self, folder: &str) -> PathBuf {
        let path = self.path("user").join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("cert9.db"), "").unwrap();
        path
    }

    fn anchors(&self) -> Vec<PathBuf> {
        listing(&self.path("root").join(ANCHORS))
    }
}

fn listing(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).unwrap();
    entries.map(|entry| entry.unwrap().path()).collect()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn succeeded(output: Output) -> String {
    assert!(output.status.success(), "{}", text(&output.stderr));
    text(&output.stdout)
}

fn with_input(mut command: Command, input: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn openssl(args: &[&str]) -> String {
    succeeded(Command::new("openssl").args(args).output().unwrap())
}

struct Running {
    child: Child,
    url: String,
}

impl Running {
    fn serve(mut command: Command) -> Self {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let url = line.split_whitespace().last().unwrap_or_default();
        Self {
            child,
            url: url.to_owned(),
        }
    }

    fn address(&self) -> &str {
        self.url.strip_prefix("https://").expect(&self.url)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn setup_makes_a_certificate_for_this_computer_and_keeps_no_signing_key() {
    let computer = Computer::new();
    let said = computer.ok(&["registry", "https", "setup", "--no-trust"]);
    assert!(said.contains("bocker registry serve --https"), "{said}");
    let files = computer.files();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&files), 0o700);
    assert_eq!(mode(&files.join("key.pem")), 0o600);

    let authority = files.join("ca.pem");
    let (authority, certificate) = (
        authority.to_str().unwrap(),
        files.join("cert.pem").to_str().unwrap().to_owned(),
    );
    for name in [
        ["-verify_hostname", "localhost"],
        ["-verify_ip", "127.0.0.1"],
        ["-verify_ip", "::1"],
    ] {
        let mut args = vec!["verify", "-x509_strict", "-purpose", "sslserver"];
        args.extend(["-CAfile", authority]);
        args.extend(name);
        args.push(&certificate);
        openssl(&args);
    }
    // The one key on the disk belongs to the certificate of this computer.
    let keys: Vec<_> = listing(&files)
        .into_iter()
        .filter(|path| fs::read_to_string(path).unwrap().contains("PRIVATE KEY"))
        .collect();
    assert_eq!(keys, [files.join("key.pem")]);
    let public = |args: &[&str]| openssl(args).replace(char::is_whitespace, "");
    let key = public(&["pkey", "-pubout", "-in", keys[0].to_str().unwrap()]);
    assert_eq!(
        key,
        public(&["x509", "-noout", "-pubkey", "-in", &certificate])
    );
    assert_ne!(
        key,
        public(&["x509", "-noout", "-pubkey", "-in", authority])
    );
    // Even that lost key could sign for nothing but this computer.
    let described = openssl(&["x509", "-noout", "-text", "-in", authority]);
    for limit in [
        "X509v3 Name Constraints: critical",
        "DNS:localhost",
        "IP:127.0.0.1/255.255.255.255",
        "CA:TRUE, pathlen:0",
    ] {
        assert!(described.contains(limit), "{limit}: {described}");
    }
    // Apple refuses a certificate for longer than 825 days.
    let days = |days: u32| (days * 24 * 60 * 60).to_string();
    openssl(&[
        "x509",
        "-checkend",
        &days(810),
        "-noout",
        "-in",
        &certificate,
    ]);
    let long = [
        "x509",
        "-checkend",
        &days(825),
        "-noout",
        "-in",
        &certificate,
    ];
    let long = Command::new("openssl").args(long).output().unwrap();
    assert!(!long.status.success());
    // Nothing was trusted.
    assert!(computer.anchors().is_empty());
    assert!(!computer.log().contains("-A"), "{}", computer.log());
}

#[test]
fn serves_over_https_when_asked_and_bocker_trusts_it() {
    let computer = Computer::new();
    let serve = ["registry", "serve", "--port", "0", "--https"];
    let missing = computer.fails(&serve);
    assert!(missing.contains("bocker registry https setup"), "{missing}");
    computer.ok(&["registry", "https", "setup", "--no-trust"]);
    for wrong in [
        vec!["--listen", "0.0.0.0"],
        vec!["--tls-cert", "a", "--tls-key", "b"],
    ] {
        let refused = computer.fails(&[&serve[..], &wrong].concat());
        assert!(!refused.contains("panicked"), "{refused}");
    }

    let account = ["registry", "user", "add", "sam", "--password-stdin"];
    succeeded(with_input(computer.command(&account), "secret"));
    // HTTP stays the default.
    let plain = Running::serve(computer.command(&serve[..4]));
    assert!(plain.url.starts_with("http://127.0.0.1:"), "{}", plain.url);
    drop(plain);

    let server = Running::serve(computer.command(&serve));
    let registry = server.address();
    assert!(registry.starts_with("127.0.0.1:"), "{registry}");
    let localhost = registry.replace("127.0.0.1", "localhost");
    // No --insecure-registry, and nothing outside Bocker trusts it. The
    // accounts work as over HTTP: a user without grants may do everything.
    for address in [registry, &localhost] {
        let login = ["login", address, "-u", "sam", "--password-stdin"];
        succeeded(with_input(computer.command(&login), "secret"));
    }
    let image = format!("{registry}/team/app:1");
    let context = computer.path("context");
    fs::create_dir(&context).unwrap();
    fs::write(context.join("Dockerfile"), "FROM scratch\nCOPY a /a\n").unwrap();
    fs::write(context.join("a"), "a").unwrap();
    computer.ok(&["build", "-t", &image, context.to_str().unwrap()]);
    computer.ok(&["push", &image]);
    computer.ok(&["rmi", &image]);
    computer.ok(&["pull", &image]);

    // Another store has no reason to trust it.
    let mut stranger = computer.command(&["login", registry, "-u", "sam", "--password-stdin"]);
    stranger.env("BOCKER_HOME", computer.path("other"));
    let refused = with_input(stranger, "secret");
    assert!(!refused.status.success());
    assert!(text(&refused.stderr).contains("UnknownIssuer"));
}

#[test]
fn an_expired_certificate_is_not_served_and_setup_replaces_it() {
    let computer = Computer::new();
    computer.ok(&["registry", "https", "setup", "--yes"]);
    let [old] = &computer.anchors()[..] else {
        panic!("{:?}", computer.anchors())
    };
    let info = computer.files().join("info.json");
    let mut changed: Value = serde_json::from_slice(&fs::read(&info).unwrap()).unwrap();
    changed["expires"] = 1_000_000_000.into();
    fs::write(&info, changed.to_string()).unwrap();
    let expired = computer.fails(&["registry", "serve", "--port", "0", "--https"]);
    assert!(expired.contains("expired"), "{expired}");
    assert!(expired.contains("bocker registry https setup"), "{expired}");

    computer.ok(&["registry", "https", "setup", "--yes"]);
    let now = computer.anchors();
    assert_eq!(now.len(), 1, "the old one is trusted no more: {now:?}");
    assert_ne!(&now[0], old);
}

#[test]
fn setup_asks_before_it_changes_what_the_computer_trusts() {
    let computer = Computer::new();
    computer.browser(".pki/nssdb");
    // Without a terminal nobody can agree.
    let said = computer.ok(&["registry", "https", "setup"]);
    assert!(said.contains("--yes"), "{said}");
    assert!(computer.anchors().is_empty());
    assert!(!computer.log().contains(" -A"), "{}", computer.log());
    let status = computer.ok(&["registry", "https", "status"]);
    assert!(status.contains("not trusted"), "{status}");
}

#[test]
fn trusts_the_certificate_everywhere_and_remove_undoes_it_all() {
    let computer = Computer::new();
    let none = computer.ok(&["registry", "https", "status"]);
    assert!(none.contains("bocker registry https setup"), "{none}");
    let browsers = [
        computer.browser(".pki/nssdb"),
        computer.browser(".local/share/pki/nssdb"),
        computer.browser(".mozilla/firefox/abc.default"),
        computer.browser("snap/firefox/common/.mozilla/firefox/def.default"),
    ];
    let before: Vec<_> = browsers.iter().map(|folder| listing(folder)).collect();

    computer.ok(&["registry", "https", "setup", "--yes"]);
    let authority = fs::read(computer.files().join("ca.pem")).unwrap();
    let anchors = computer.anchors();
    assert_eq!(anchors.len(), 1, "{anchors:?}");
    assert_eq!(anchors[0].extension().unwrap(), "crt");
    assert_eq!(fs::read(&anchors[0]).unwrap(), authority);
    for folder in &browsers {
        let added = listing(folder)
            .into_iter()
            .find(|path| path.file_name().unwrap() != "cert9.db")
            .expect("the browser has the certificate");
        assert_eq!(fs::read(added).unwrap(), authority);
    }
    assert!(computer.log().contains("update-ca-certificates"));
    let status = computer.ok(&["registry", "https", "status"]);
    assert!(!status.contains("not trusted"), "{status}");

    // A second setup keeps the certificate, and has nothing to add.
    let log = computer.log();
    computer.ok(&["registry", "https", "setup", "--yes"]);
    assert_eq!(
        fs::read(computer.files().join("ca.pem")).unwrap(),
        authority
    );
    let after = computer.log();
    assert!(!after[log.len()..].contains(" -A"), "{after}");

    computer.ok(&["registry", "https", "remove"]);
    assert!(computer.anchors().is_empty());
    let after: Vec<_> = browsers.iter().map(|folder| listing(folder)).collect();
    assert_eq!(after, before);
    assert!(!computer.files().exists());
    // Debian keeps a link to the deleted file otherwise.
    assert!(computer.log().contains("update-ca-certificates --fresh"));
    computer.ok(&["registry", "https", "remove"]);
}

/// The files name the certificate that is still trusted, so they stay until
/// it is trusted nowhere.
#[test]
fn a_failed_removal_can_be_tried_again() {
    let computer = Computer::new();
    let browser = computer.browser(".pki/nssdb");
    computer.ok(&["registry", "https", "setup", "--yes"]);
    computer.program("update-ca-certificates", "#!/bin/sh\nexit 3\n");
    let failed = computer.fails(&["registry", "https", "remove"]);
    assert!(failed.contains("update-ca-certificates"), "{failed}");
    assert!(computer.files().join("ca.pem").exists());
    // One failure doesn't keep the others.
    assert_eq!(listing(&browser), [browser.join("cert9.db")]);
    computer.program("update-ca-certificates", "#!/bin/sh\n");
    computer.ok(&["registry", "https", "remove"]);
    assert!(!computer.files().exists());
    assert!(computer.anchors().is_empty());
}

#[test]
fn says_which_browsers_it_cannot_reach_without_certutil() {
    let computer = Computer::new();
    computer.browser(".pki/nssdb");
    fs::remove_file(computer.path("bin/certutil")).unwrap();
    let output = computer.run(&["registry", "https", "setup", "--yes"]);
    assert!(!output.status.success());
    let said = text(&output.stderr);
    assert!(said.contains("libnss3-tools"), "{said}");
    assert_eq!(computer.anchors().len(), 1);
}

/// On macOS and Windows the registry runs in the VM, and the browser doesn't.
/// So the certificate is made and trusted here, and the guest gets a copy.
#[test]
fn a_registry_in_a_guest_serves_the_certificate_of_this_computer() {
    let host = Computer::new();
    let guest = Computer::new();
    let socket = guest.path("agent.sock");
    let listen = format!("unix:{}", socket.display());
    let agent = Running {
        child: guest
            .command(&["guest-agent", "--listen", &listen])
            .spawn()
            .unwrap(),
        url: String::new(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "the agent made no socket");
        thread::sleep(Duration::from_millis(20));
    }
    let client = |args: &[&str]| {
        let mut command = host.command(args);
        command.env("BOCKER_HOST", format!("unix://{}", socket.display()));
        command
    };
    let serve = ["registry", "serve", "--port", "0", "--https"];
    let missing = client(&serve).output().unwrap();
    assert!(!missing.status.success());
    assert!(text(&missing.stderr).contains("bocker registry https setup"));

    succeeded(
        client(&["registry", "https", "setup", "--yes"])
            .output()
            .unwrap(),
    );
    assert_eq!(host.anchors().len(), 1);
    assert!(!guest.files().exists());

    let server = Running::serve(client(&serve));
    assert!(
        server.url.starts_with("https://127.0.0.1:"),
        "{}",
        server.url
    );
    for name in ["ca.pem", "cert.pem", "key.pem"] {
        assert_eq!(
            fs::read(host.files().join(name)).unwrap(),
            fs::read(guest.files().join(name)).unwrap()
        );
    }
    let key = fs::metadata(guest.files().join("key.pem")).unwrap();
    assert_eq!(key.permissions().mode() & 0o777, 0o600);
    // `login` runs in the guest too.
    let account = ["registry", "user", "add", "sam", "--password-stdin"];
    succeeded(with_input(client(&account), "secret"));
    let login = ["login", server.address(), "-u", "sam", "--password-stdin"];
    succeeded(with_input(client(&login), "secret"));
    drop(server);

    succeeded(client(&["registry", "https", "remove"]).output().unwrap());
    assert!(!host.files().exists() && !guest.files().exists());
    assert!(host.anchors().is_empty() && guest.anchors().is_empty());
    drop(agent);
}

//! The client side: send this command line to the agent named by
//! BOCKER_HOST, relay input, output, terminal size and signals, and exit with
//! the command's status.

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::{FromRawFd, OwnedFd};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread;

use super::paths::{self, Shares};
use super::protocol::{self, Frame, Hello, Size};

/// Where the agent listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Unix(String),
    Vsock {
        cid: u32,
        port: u32,
    },
    /// A WSL distribution: each command runs its agent through wsl.exe and
    /// speaks the protocol on the agent's standard input and output.
    Wsl {
        distro: String,
    },
    /// A service in a WSL distribution (2375 the Engine API, 2376
    /// BuildKit): each connection runs the guest's relay through wsl.exe,
    /// which carries its bytes on its standard input and output.
    WslService {
        distro: String,
        port: u32,
    },
    /// A service in the vfkit guest, by its vsock port, through the guest
    /// agent at this Unix socket. vfkit also has a socket for the service,
    /// but doesn't pass on the end of input there.
    #[cfg(unix)]
    AgentService {
        agent: String,
        port: u32,
    },
}

/// Asks the guest agent at `path` for the service on `port`, and returns a
/// socket that carries the service's bytes.
#[cfg(unix)]
fn agent_service(path: &str, port: u32) -> io::Result<UnixStream> {
    let mut agent = UnixStream::connect(path)?;
    agent.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    Frame::Service(port).write_to(&mut agent)?;
    match Frame::read_from(&mut agent)? {
        Some(Frame::Connected) => {}
        Some(Frame::Error(message)) => return Err(io::Error::other(message)),
        _ => {
            return Err(io::Error::other(
                "the guest agent didn't connect; if the Bocker VM is from an older Bocker, restart it (bocker machine stop, then start)",
            ));
        }
    }
    agent.set_read_timeout(None)?;
    let (near, far) = UnixStream::pair()?;
    let reader = super::splice::Incoming(agent.try_clone()?);
    thread::spawn(move || super::splice::framed(reader, agent, far));
    Ok(near)
}

/// Copies `reader` to `writer` until the end of input, a read at a time.
/// Unlike `io::copy`, it never splices a pipe into a socket: Linux can hold
/// the pipe's lock through a blocked splice, leaving a reader of the same
/// pipe stuck where even SIGKILL waits.
pub fn pump(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<u64> {
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        writer.write_all(&buffer[..read])?;
        writer.flush()?;
        total += read as u64;
    }
}

/// What the guest's WSL relay writes first once its service answers.
pub const RELAY_READY: u8 = 0x06;

/// One command's connection to an agent.
pub struct Connection {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    /// wsl.exe, for a WSL address.
    child: Option<std::process::Child>,
}

impl Connection {
    /// The reading and writing halves, and wsl.exe (for a WSL address),
    /// which the caller then stops.
    pub fn into_parts(
        mut self,
    ) -> (
        Box<dyn Read + Send>,
        Box<dyn Write + Send>,
        Option<std::process::Child>,
    ) {
        let child = self.child.take();
        let reader = std::mem::replace(&mut self.reader, Box::new(io::empty()));
        let writer = std::mem::replace(&mut self.writer, Box::new(io::sink()));
        (reader, writer, child)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Address {
    pub fn parse(value: &str) -> Result<Self, String> {
        let invalid = || {
            format!(
                "BOCKER_HOST must be unix:///PATH, vsock://CID:PORT or wsl://DISTRIBUTION, not {value:?}"
            )
        };
        if let Some(rest) = value.strip_prefix("wsl://") {
            let (distro, port) = match rest.split_once(':') {
                Some((distro, port)) => (distro, Some(port.parse().map_err(|_| invalid())?)),
                None => (rest, None),
            };
            if distro.is_empty() || distro.contains(['/', ' ']) {
                return Err(invalid());
            }
            let distro = distro.to_owned();
            return Ok(match port {
                Some(port) => Address::WslService { distro, port },
                None => Address::Wsl { distro },
            });
        }
        if let Some(path) = value.strip_prefix("unix://") {
            return if path.starts_with('/') {
                Ok(Address::Unix(path.to_owned()))
            } else {
                Err(invalid())
            };
        }
        if let Some(rest) = value.strip_prefix("vsock://") {
            let (cid, port) = rest.split_once(':').ok_or_else(invalid)?;
            return Ok(Address::Vsock {
                cid: cid.parse().map_err(|_| invalid())?,
                port: port.parse().map_err(|_| invalid())?,
            });
        }
        Err(invalid())
    }

    #[cfg(unix)]
    pub fn connect(&self) -> io::Result<UnixStream> {
        match self {
            Address::Unix(path) => UnixStream::connect(path),
            Address::Vsock { cid, port } => vsock_connect(*cid, *port),
            Address::Wsl { .. } => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a WSL distribution carries only Bocker commands, not sockets",
            )),
            Address::AgentService { agent, port } => agent_service(agent, *port),
            Address::WslService { .. } => {
                let (mut reader, mut writer, child) = self.open()?.into_parts();
                let (near, far) = UnixStream::pair()?;
                let mut inbound = far.try_clone()?;
                // Bytes for the guest go to wsl.exe; its end of input ends
                // the guest's side of the connection.
                thread::spawn(move || {
                    let _ = pump(&mut inbound, &mut writer);
                });
                let mut outbound = far;
                thread::spawn(move || {
                    let _ = pump(&mut reader, &mut outbound);
                    let _ = outbound.shutdown(std::net::Shutdown::Both);
                    if let Some(mut child) = child {
                        let _ = child.wait();
                    }
                });
                Ok(near)
            }
        }
    }

    /// Opens a connection for one command.
    pub fn open(&self) -> io::Result<Connection> {
        match self {
            Address::Wsl { distro } => {
                let wsl = crate::machine::wsl::program().map_err(io::Error::other)?;
                let mut child = std::process::Command::new(wsl)
                    .args(["-d", distro, "-u", "root", "--"])
                    .arg(crate::machine::wsl::AGENT)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::inherit())
                    .spawn()?;
                Ok(Connection {
                    writer: Box::new(child.stdin.take().unwrap()),
                    reader: Box::new(child.stdout.take().unwrap()),
                    child: Some(child),
                })
            }
            Address::WslService { distro, port } => {
                let wsl = crate::machine::wsl::program().map_err(io::Error::other)?;
                // The guest maps Windows paths in Engine API requests to
                // where WSL mounts them, so it gets the shares.
                let shares = std::env::var("BOCKER_SHARES")
                    .ok()
                    .or_else(crate::machine::wsl::shares)
                    .unwrap_or_default();
                let mut child = std::process::Command::new(wsl)
                    .args(["-d", distro, "-u", "root", "--exec"])
                    .arg(crate::machine::wsl::RELAY)
                    .arg(port.to_string())
                    .arg(shares)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::inherit())
                    .spawn()?;
                let mut reader = child.stdout.take().unwrap();
                // The relay says the guest's service answers before any of
                // the service's own bytes; without that, it failed (its
                // reason is on standard error).
                let mut ready = [0u8];
                if reader.read_exact(&mut ready).is_err() || ready[0] != RELAY_READY {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other(format!(
                        "the guest's service on port {port} didn't start"
                    )));
                }
                Ok(Connection {
                    writer: Box::new(child.stdin.take().unwrap()),
                    reader: Box::new(reader),
                    child: Some(child),
                })
            }
            #[cfg(unix)]
            _ => {
                let stream = self.connect()?;
                Ok(Connection {
                    reader: Box::new(stream.try_clone()?),
                    writer: Box::new(stream),
                    child: None,
                })
            }
            #[cfg(not(unix))]
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "on Windows, Bocker reaches the Bocker VM only through WSL (wsl://DISTRIBUTION)",
            )),
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Address::Unix(path) => write!(f, "unix://{path}"),
            Address::Vsock { cid, port } => write!(f, "vsock://{cid}:{port}"),
            Address::Wsl { distro } => write!(f, "wsl://{distro}"),
            Address::WslService { distro, port } => write!(f, "wsl://{distro}:{port}"),
            #[cfg(unix)]
            Address::AgentService { agent, port } => {
                write!(f, "unix://{agent} (guest port {port})")
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn vsock_connect(cid: u32, port: u32) -> io::Result<UnixStream> {
    let fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut address: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
    address.svm_family = libc::AF_VSOCK as libc::sa_family_t;
    address.svm_cid = cid;
    address.svm_port = port;
    let result = unsafe {
        libc::connect(
            fd,
            (&address as *const libc::sockaddr_vm).cast(),
            std::mem::size_of::<libc::sockaddr_vm>() as libc::socklen_t,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    // std's UnixStream only reads, writes and shuts down the socket, which
    // works the same for vsock.
    Ok(UnixStream::from(socket))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn vsock_connect(_cid: u32, _port: u32) -> io::Result<UnixStream> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "vsock addresses work only on Linux",
    ))
}

/// Client variables that describe the client's own system and would be
/// wrong in the guest. Everything else is forwarded, because `-e NAME`,
/// `--env-file` and Compose interpolation read the client's environment.
pub fn forwarded(name: &str) -> bool {
    const LOCAL: [&str; 14] = [
        "PATH", "HOME", "PWD", "OLDPWD", "SHELL", "USER", "LOGNAME", "TMPDIR", "TMP", "TEMP",
        "HOSTNAME", "SHLVL", "MAIL", "_",
    ];
    const PREFIXES: [&str; 5] = ["LD_", "DYLD_", "XDG_", "SSH_", "BOCKER_"];
    let upper = name.to_ascii_uppercase();
    !name.is_empty()
        && !LOCAL.contains(&upper.as_str())
        && !PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

use terminal::{RawTerminal, forward_signals, in_foreground, terminal_size};

/// The client's terminal and signals on macOS and Linux.
#[cfg(unix)]
mod terminal {
    use std::sync::{Arc, Mutex};
    use std::thread;

    use super::{Frame, Size, Write, send};

    pub fn terminal_size() -> Option<Size> {
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        for fd in [libc::STDOUT_FILENO, libc::STDIN_FILENO] {
            if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) } == 0 && size.ws_row > 0 {
                return Some(Size {
                    rows: size.ws_row,
                    cols: size.ws_col,
                });
            }
        }
        None
    }

    pub fn in_foreground() -> bool {
        unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) == libc::getpgrp() }
    }

    /// Raw mode on the client terminal while the guest's terminal is in use.
    pub struct RawTerminal(libc::termios);

    impl RawTerminal {
        pub fn enter() -> Option<Self> {
            let mut original: libc::termios = unsafe { std::mem::zeroed() };
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut original) } != 0 {
                return None;
            }
            let mut raw = original;
            unsafe { libc::cfmakeraw(&mut raw) };
            (unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) } == 0)
                .then_some(Self(original))
        }

        pub fn restore(&self) {
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0) };
        }
    }

    extern "C" fn ignore(_: i32) {}

    /// Blocks the signals that `forward_signals` passes on, in this thread
    /// and those it starts, so that they wait for its `sigwait`.
    fn block_signals() -> libc::sigset_t {
        let mut signals: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            // macOS drops a signal whose action is to ignore it, even while
            // it is blocked. That is SIGWINCH's default, so give it a handler.
            let handler = ignore as *const () as libc::sighandler_t;
            libc::signal(libc::SIGWINCH, handler);
            libc::sigemptyset(&mut signals);
            for number in [
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGWINCH,
            ] {
                libc::sigaddset(&mut signals, number);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut());
        }
        signals
    }

    /// Forwards SIGHUP, SIGINT, SIGQUIT and SIGTERM to the guest command,
    /// and terminal size changes (SIGWINCH). They arrive in one thread;
    /// every other thread blocks them.
    pub fn forward_signals(writer: Arc<Mutex<Box<dyn Write + Send>>>) {
        let signals = block_signals();
        thread::spawn(move || {
            loop {
                let mut number = 0;
                if unsafe { libc::sigwait(&signals, &mut number) } != 0 {
                    return;
                }
                let frame = if number == libc::SIGWINCH {
                    match terminal_size() {
                        Some(size) => Frame::Resize(size),
                        None => continue,
                    }
                } else {
                    Frame::Signal(number as u8)
                };
                if send(&writer, &frame).is_err() {
                    return;
                }
            }
        });
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_window_change_waits_for_the_forwarding_thread() {
            // In a thread of its own, because the signals stay blocked there.
            std::thread::spawn(|| unsafe {
                super::block_signals();
                assert_eq!(libc::raise(libc::SIGWINCH), 0);
                let mut pending: libc::sigset_t = std::mem::zeroed();
                libc::sigpending(&mut pending);
                assert_eq!(libc::sigismember(&pending, libc::SIGWINCH), 1);
            })
            .join()
            .unwrap();
        }
    }
}

/// The client's console and Ctrl+C on Windows. The console passes keys
/// through raw with virtual terminal input, and shows the guest's escape
/// sequences with virtual terminal processing.
#[cfg(windows)]
mod terminal {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Console::{
        CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT,
        DISABLE_NEWLINE_AUTO_RETURN, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
        ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
        GetConsoleScreenBufferInfo, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        SetConsoleCtrlHandler, SetConsoleMode,
    };

    use super::{Frame, Size, Write, send};

    pub fn terminal_size() -> Option<Size> {
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        let output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if unsafe { GetConsoleScreenBufferInfo(output, &mut info) } == 0 {
            return None;
        }
        let rows = info.srWindow.Bottom - info.srWindow.Top + 1;
        let cols = info.srWindow.Right - info.srWindow.Left + 1;
        (rows > 0 && cols > 0).then_some(Size {
            rows: rows as u16,
            cols: cols as u16,
        })
    }

    /// Windows has no background process groups.
    pub fn in_foreground() -> bool {
        true
    }

    fn mode(handle: HANDLE) -> Option<CONSOLE_MODE> {
        let mut mode = 0;
        (unsafe { GetConsoleMode(handle, &mut mode) } != 0).then_some(mode)
    }

    pub struct RawTerminal {
        input: (HANDLE, CONSOLE_MODE),
        output: (HANDLE, CONSOLE_MODE),
    }

    // The handles are the process's standard ones, valid for its lifetime.
    unsafe impl Send for RawTerminal {}
    unsafe impl Sync for RawTerminal {}

    impl RawTerminal {
        pub fn enter() -> Option<Self> {
            let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
            let output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
            let (input_mode, output_mode) = (mode(input)?, mode(output)?);
            let raw_input = (input_mode
                & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT))
                | ENABLE_VIRTUAL_TERMINAL_INPUT;
            let raw_output =
                output_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN;
            if unsafe { SetConsoleMode(input, raw_input) } == 0 {
                return None;
            }
            unsafe { SetConsoleMode(output, raw_output) };
            Some(Self {
                input: (input, input_mode),
                output: (output, output_mode),
            })
        }

        pub fn restore(&self) {
            unsafe {
                SetConsoleMode(self.input.0, self.input.1);
                SetConsoleMode(self.output.0, self.output.1);
            }
        }
    }

    static EVENTS: OnceLock<Mutex<mpsc::Sender<u8>>> = OnceLock::new();

    unsafe extern "system" fn handler(event: u32) -> i32 {
        let signal = match event {
            CTRL_C_EVENT => 2,
            CTRL_BREAK_EVENT => 3,
            CTRL_CLOSE_EVENT => 1,
            _ => return 0,
        };
        if let Some(events) = EVENTS.get() {
            let _ = events.lock().unwrap().send(signal);
        }
        1
    }

    /// Forwards Ctrl+C (SIGINT), Ctrl+Break (SIGQUIT) and closing the
    /// console (SIGHUP) to the guest command, and console size changes,
    /// which Windows has no signal for, by checking twice a second.
    pub fn forward_signals(writer: Arc<Mutex<Box<dyn Write + Send>>>) {
        let (sender, receiver) = mpsc::channel();
        let _ = EVENTS.set(Mutex::new(sender));
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
        let signal_writer = writer.clone();
        thread::spawn(move || {
            for signal in receiver {
                if send(&signal_writer, &Frame::Signal(signal)).is_err() {
                    return;
                }
            }
        });
        thread::spawn(move || {
            let mut last = terminal_size();
            loop {
                thread::sleep(Duration::from_millis(500));
                let now = terminal_size();
                if now != last {
                    if let Some(size) = now.clone()
                        && send(&writer, &Frame::Resize(size)).is_err()
                    {
                        return;
                    }
                    last = now;
                }
            }
        });
    }
}

pub(super) fn send(writer: &Mutex<Box<dyn Write + Send>>, frame: &Frame) -> io::Result<()> {
    let mut writer = writer.lock().unwrap();
    frame.write_to(&mut *writer)?;
    writer.flush()
}

fn hello(args: Vec<String>, tty: Option<Size>, shares: Option<&str>) -> Result<Hello, String> {
    let shares = match shares {
        Some(spec) => Some(Shares::parse(spec, paths::Style::native())?),
        None => None,
    };
    let cwd = std::env::current_dir()
        .ok()
        .map(|dir| dir.to_string_lossy().into_owned());
    let (argv, cwd) = match &shares {
        Some(shares) => (
            paths::rewrite(&crate::cli_command(), &args, shares)?,
            cwd.and_then(|dir| shares.to_guest(&dir)),
        ),
        None => (args, cwd),
    };
    let mut env = guest_environment(std::env::vars(), shares.as_ref());
    env.insert(CLIENT_VERSION.to_owned(), client_version());
    if tty.is_none() && io::stdin().is_terminal() {
        env.insert(TERMINAL_INPUT.to_owned(), "1".to_owned());
    }
    Ok(Hello {
        version: protocol::VERSION,
        argv,
        cwd,
        env,
        tty,
        credentials: true,
    })
}

/// Tells the guest's `bocker version` which client a command came from.
pub const CLIENT_VERSION: &str = "BOCKER_CLIENT_VERSION";

/// Carries the client's home folder, as the guest sees it, if it is shared.
pub const CLIENT_HOME: &str = "BOCKER_CLIENT_HOME";

/// Tells a guest command without a terminal that the client's input is one, as
/// in `bocker run -it alpine ls | head`.
pub const TERMINAL_INPUT: &str = "BOCKER_TERMINAL_INPUT";

/// This program's version, system and CPU type, with Go's names for them as
/// Docker shows: `0.33.0 darwin arm64`.
pub fn client_version() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    };
    format!("{} {os} {arch}", env!("CARGO_PKG_VERSION"))
}

/// The variables sent to the guest. COMPOSE_FILE names host files, as
/// `compose -f` does, and `~` in a Compose file is the home folder here.
fn guest_environment(
    variables: impl Iterator<Item = (String, String)>,
    shares: Option<&Shares>,
) -> BTreeMap<String, String> {
    const SEPARATOR: &str = "COMPOSE_PATH_SEPARATOR";
    let style = shares.map_or(paths::Style::native(), Shares::style);
    let home_name = match style {
        paths::Style::Posix => "HOME",
        paths::Style::Windows => "USERPROFILE",
    };
    let (mut home, mut sent) = (None, BTreeMap::new());
    for (name, value) in variables {
        if name == home_name {
            home = Some(value.clone());
        }
        if forwarded(&name) {
            sent.insert(name, value);
        }
    }
    if let Some(home) = shares
        .zip(home)
        .and_then(|(shares, home)| shares.to_guest(&home))
    {
        sent.insert(CLIENT_HOME.into(), home);
    }
    let separator = sent
        .get(SEPARATOR)
        .filter(|separator| !separator.is_empty())
        .cloned();
    if let Some(files) = sent.get_mut("COMPOSE_FILE") {
        let default = match style {
            paths::Style::Posix => ":",
            paths::Style::Windows => ";",
        };
        let used = separator.as_deref().unwrap_or(default);
        let translated: Vec<String> = files
            .split(used)
            .map(|file| {
                shares
                    .and_then(|shares| shares.to_guest(file))
                    .unwrap_or_else(|| file.to_owned())
            })
            .collect();
        *files = translated.join(used);
        // The guest's own default is ":".
        if separator.is_none() && default != ":" && translated.len() > 1 {
            sent.insert(SEPARATOR.into(), default.into());
        }
    }
    sent
}

/// Whether a guest agent answers at `address`: it runs `bocker --version`
/// and exits 0 within `timeout`. A socket that accepts and then drops the
/// connection, as vfkit's does before the guest is up, doesn't answer.
pub fn answers(address: &Address, timeout: std::time::Duration) -> bool {
    status(address, "--version", timeout) == Some(0)
}

/// Whether the guest's Bocker has `command`, or nothing when it doesn't say
/// so within `timeout`. The guest can be older than this program: a running
/// VM keeps its Bocker when this one is updated.
pub fn has_command(address: &Address, command: &str, timeout: std::time::Duration) -> Option<bool> {
    // An unknown command is a usage error, also with `--help`.
    match status(address, &format!("{command} --help"), timeout)? {
        0 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Asks the guest agent at `address` to stop the containers and power the VM
/// off, and says whether it will. An older agent refuses.
#[cfg(unix)]
pub fn power_off(address: &Address, timeout: std::time::Duration) -> bool {
    within(address, timeout, |connection| {
        Frame::PowerOff.write_to(&mut connection.writer).ok()?;
        matches!(
            Frame::read_from(&mut connection.reader),
            Ok(Some(Frame::Connected))
        )
        .then_some(())
    })
    .is_some()
}

/// What `talk` says about a connection to `address`, or nothing after
/// `timeout`.
fn within<T: Send + 'static>(
    address: &Address,
    timeout: std::time::Duration,
    talk: impl FnOnce(&mut Connection) -> Option<T> + Send + 'static,
) -> Option<T> {
    // Include opening the socket in the deadline: a full accept queue
    // can block connect before the agent receives a request.
    let address = address.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(
            address
                .open()
                .ok()
                .and_then(|mut connection| talk(&mut connection)),
        );
    });
    rx.recv_timeout(timeout).ok().flatten()
}

/// The exit status of `bocker ARGS` in the guest, its output unread.
fn status(address: &Address, args: &str, timeout: std::time::Duration) -> Option<i32> {
    let argv = args.split(' ').map(str::to_owned).collect();
    within(address, timeout, |connection| converse(connection, argv))
}

fn converse(connection: &mut Connection, argv: Vec<String>) -> Option<i32> {
    let hello = Hello {
        version: protocol::VERSION,
        argv,
        cwd: None,
        env: BTreeMap::new(),
        tty: None,
        credentials: false,
    };
    Frame::Hello(hello).write_to(&mut connection.writer).ok()?;
    Frame::StdinEof.write_to(&mut connection.writer).ok()?;
    connection.writer.flush().ok()?;
    loop {
        match Frame::read_from(&mut connection.reader) {
            Ok(Some(Frame::Exit(status))) => return Some(status),
            Ok(Some(Frame::Error(_))) | Ok(None) | Err(_) => return None,
            Ok(Some(_)) => {}
        }
    }
}

/// Runs `args` through the agent at `host` and returns the exit status.
/// `shares` is a `BOCKER_SHARES` value, for path rewriting.
pub fn run(host: &str, args: Vec<String>, shares: Option<&str>) -> i32 {
    // As in Docker for a daemon that doesn't answer.
    let fail = |message: String| {
        eprintln!("bocker: {message}");
        1
    };
    let failure = crate::failure_status(&args);
    let address = match Address::parse(host) {
        Ok(address) => address,
        Err(message) => return fail(message),
    };
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal() && in_foreground();
    let tty = if interactive { terminal_size() } else { None };
    let hello = match hello(args, tty.clone(), shares) {
        Ok(hello) => hello,
        Err(message) => {
            fail(message);
            return failure;
        }
    };
    let mut connection = match address.open() {
        Ok(connection) => connection,
        Err(error) => return fail(format!("can't reach the Bocker VM at {host}: {error}")),
    };
    let writer: Box<dyn Write + Send> =
        std::mem::replace(&mut connection.writer, Box::new(io::sink()));
    let writer = Arc::new(Mutex::new(writer));
    if let Err(error) = send(&writer, &Frame::Hello(hello)) {
        return fail(format!("can't talk to the Bocker VM at {host}: {error}"));
    }

    forward_signals(writer.clone());

    let raw = if tty.is_some() {
        RawTerminal::enter()
    } else {
        None
    };
    // A background client leaves the terminal alone, as the shell expects.
    if tty.is_some() || !io::stdin().is_terminal() || in_foreground() {
        let input_writer = writer.clone();
        thread::spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buffer = vec![0; 32 * 1024];
            loop {
                match stdin.read(&mut buffer) {
                    Ok(0) | Err(_) => {
                        let _ = send(&input_writer, &Frame::StdinEof);
                        return;
                    }
                    Ok(n) => {
                        if send(&input_writer, &Frame::Stdin(buffer[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                }
            }
        });
    }

    let finish = |code: i32| {
        if let Some(raw) = &raw {
            raw.restore();
        }
        code
    };
    let reader: Box<dyn Read + Send> =
        std::mem::replace(&mut connection.reader, Box::new(io::empty()));
    let mut reader = io::BufReader::new(reader);
    loop {
        match Frame::read_from(&mut reader) {
            Ok(Some(Frame::Stdout(data))) => {
                let mut out = io::stdout().lock();
                let _ = out.write_all(&data).and_then(|()| out.flush());
            }
            Ok(Some(Frame::Stderr(data))) => {
                let _ = io::stderr().lock().write_all(&data);
            }
            Ok(Some(Frame::Credentials(question))) => {
                // The system may ask the user first, so output goes on.
                let writer = writer.clone();
                thread::spawn(move || {
                    let answer = crate::credentials::answer(&question);
                    let _ = send(&writer, &Frame::CredentialsAnswer(answer));
                });
            }
            Ok(Some(Frame::Exit(code))) => return finish(code),
            Ok(Some(Frame::Error(message))) => {
                let code = finish(failure);
                eprintln!("bocker: {message}");
                return code;
            }
            Ok(Some(other)) => {
                let code = finish(failure);
                eprintln!("bocker: unexpected message from the Bocker VM: {other:?}");
                return code;
            }
            Ok(None) | Err(_) => {
                let code = finish(failure);
                eprintln!("bocker: lost the connection to the Bocker VM");
                return code;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addresses() {
        assert_eq!(
            Address::parse("unix:///run/bocker.sock"),
            Ok(Address::Unix("/run/bocker.sock".into()))
        );
        assert_eq!(
            Address::parse("vsock://3:1024"),
            Ok(Address::Vsock { cid: 3, port: 1024 })
        );
        assert_eq!(
            Address::parse("wsl://bocker"),
            Ok(Address::Wsl {
                distro: "bocker".into()
            })
        );
        // A service in the distribution, as Docker tools reach it.
        let service = Address::parse("wsl://bocker:2375").unwrap();
        assert_eq!(
            service,
            Address::WslService {
                distro: "bocker".into(),
                port: 2375
            }
        );
        assert_eq!(service.to_string(), "wsl://bocker:2375");
        for bad in [
            "unix://relative",
            "vsock://3",
            "vsock://x:1",
            "tcp://h:1",
            "wsl://",
            "wsl://:2375",
            "wsl://bocker:port",
            "",
        ] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn translates_the_compose_file_variable_for_the_guest() {
        let shares = Shares::parse("C:\\Users=/mnt/c/Users", paths::Style::Windows).unwrap();
        let sent = |value: &str, shares: Option<&Shares>| {
            let variables = [("COMPOSE_FILE", value), ("OTHER", r"C:\Users\x")]
                .map(|(name, value)| (name.to_owned(), value.to_owned()));
            let sent = guest_environment(variables.into_iter(), shares);
            assert_eq!(sent["OTHER"], r"C:\Users\x");
            sent["COMPOSE_FILE"].clone()
        };
        assert_eq!(
            sent(r"C:\Users\me\app.yaml", Some(&shares)),
            "/mnt/c/Users/me/app.yaml"
        );
        assert_eq!(sent("app.yaml", Some(&shares)), "app.yaml");
        // Compose may not run at all, so an unshared file is no error here.
        assert_eq!(sent(r"D:\app.yaml", Some(&shares)), r"D:\app.yaml");
        assert_eq!(sent(r"C:\Users\a", None), r"C:\Users\a");
    }

    #[test]
    fn tells_the_guest_where_the_home_folder_is() {
        let windows = Shares::parse("C:\\Users=/mnt/c/Users", paths::Style::Windows).unwrap();
        let posix = Shares::parse("/Users/me=/home/me", paths::Style::Posix).unwrap();
        let sent = |name: &str, home: &str, shares: Option<&Shares>| {
            let variables = [(name.to_owned(), home.to_owned())].into_iter();
            guest_environment(variables, shares).remove("BOCKER_CLIENT_HOME")
        };
        let home = |path: &str| Some(path.to_owned());
        assert_eq!(sent("HOME", "/Users/me", Some(&posix)), home("/home/me"));
        assert_eq!(
            sent("USERPROFILE", r"C:\Users\me", Some(&windows)),
            home("/mnt/c/Users/me")
        );
        assert_eq!(sent("HOME", "/elsewhere", Some(&posix)), None);
        assert_eq!(sent("HOME", "/Users/me", None), None);
    }

    #[test]
    fn translates_every_file_of_a_compose_file_list() {
        let windows = Shares::parse("C:\\Users=/mnt/c/Users", paths::Style::Windows).unwrap();
        let posix = Shares::parse("/Users/me=/home/me", paths::Style::Posix).unwrap();
        let sent = |file: &str, separator: Option<&str>, shares: &Shares| {
            let variables = [
                ("COMPOSE_FILE", Some(file)),
                ("COMPOSE_PATH_SEPARATOR", separator),
            ]
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())));
            let mut sent = guest_environment(variables, Some(shares));
            (
                sent.remove("COMPOSE_FILE").unwrap(),
                sent.remove("COMPOSE_PATH_SEPARATOR"),
            )
        };
        let own =
            |file: &str, separator: Option<&str>| (file.to_owned(), separator.map(str::to_owned));
        assert_eq!(
            sent("/Users/me/a.yaml:b.yaml:/Users/me/c.yaml", None, &posix),
            own("/home/me/a.yaml:b.yaml:/home/me/c.yaml", None)
        );
        assert_eq!(
            sent("/Users/me/a.yaml,/Users/me/b.yaml", Some(","), &posix),
            own("/home/me/a.yaml,/home/me/b.yaml", Some(","))
        );
        // Windows separates with ";", which the guest has to be told. An
        // unshared file keeps its drive's colon.
        assert_eq!(
            sent(r"C:\Users\a.yaml;b.yaml;D:\c.yaml", None, &windows),
            own(r"/mnt/c/Users/a.yaml;b.yaml;D:\c.yaml", Some(";"))
        );
        assert_eq!(
            sent(r"C:\Users\a.yaml;C:\Users\b.yaml", Some(""), &windows),
            own("/mnt/c/Users/a.yaml;/mnt/c/Users/b.yaml", Some(";"))
        );
        assert_eq!(
            sent(r"C:\Users\a.yaml|b.yaml", Some("|"), &windows),
            own("/mnt/c/Users/a.yaml|b.yaml", Some("|"))
        );
    }

    #[test]
    fn keeps_client_specific_variables_out_of_the_guest() {
        for local in [
            "PATH",
            "Path",
            "HOME",
            "PWD",
            "SHELL",
            "TMPDIR",
            "LD_PRELOAD",
            "DYLD_LIBRARY_PATH",
            "XDG_RUNTIME_DIR",
            "SSH_AUTH_SOCK",
            "BOCKER_HOST",
            "BOCKER_HOME",
            "",
        ] {
            assert!(!forwarded(local), "{local}");
        }
        for kept in [
            "TERM",
            "LANG",
            "GREETING",
            "COMPOSE_PROJECT_NAME",
            "HTTP_PROXY",
        ] {
            assert!(forwarded(kept), "{kept}");
        }
    }
}

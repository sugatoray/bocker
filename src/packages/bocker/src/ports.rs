use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Publish {
    host: IpAddr,
    published: u16,
    target: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Binding {
    pub address: SocketAddr,
    pub target: u16,
}

impl FromStr for Publish {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let port = text.strip_suffix("/tcp").unwrap_or(text);
        ensure!(!port.contains('/'), "only TCP port publishing is supported");
        let mut fields = port.rsplitn(3, ':');
        let target: u16 = fields
            .next()
            .unwrap_or_default()
            .parse()
            .context("invalid container port")?;
        ensure!(target != 0, "invalid container port: expected 1-65535");
        let published = fields
            .next()
            .filter(|field| !field.is_empty())
            .map(str::parse)
            .transpose()
            .context("invalid published host port")?
            .unwrap_or(0);
        let host = fields
            .next()
            .map(|field| {
                field
                    .strip_prefix('[')
                    .and_then(|value| value.strip_suffix(']'))
                    .unwrap_or(field)
                    .parse()
            })
            .transpose()
            .context("invalid host IP address")?
            .unwrap_or(Ipv4Addr::LOCALHOST.into());
        Ok(Self {
            host,
            published,
            target,
        })
    }
}

fn io_ok(status: libc::c_int) -> Result<()> {
    if status == -1 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn loopback_up() -> Result<()> {
    let mapping = fs::read_to_string("/proc/self/uid_map")?;
    let mut fields = mapping.split_whitespace();
    ensure!(
        fields.next() == Some("0")
            && fields
                .next()
                .and_then(|value| value.parse::<u32>().ok())
                .is_some_and(|uid| uid != 0)
            && fields.next() == Some("1")
            && fields.next().is_none(),
        "loopback setup requires a rootless user namespace"
    );
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // ifreq consists of a zero-terminated interface name and an ioctl-specific union.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    request.ifr_name[0] = b'l' as libc::c_char;
    request.ifr_name[1] = b'o' as libc::c_char;
    let fd = socket.as_raw_fd();
    unsafe {
        io_ok(libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &mut request))?;
        request.ifr_ifru.ifru_flags |= libc::IFF_UP as libc::c_short;
        io_ok(libc::ioctl(fd, libc::SIOCSIFFLAGS as _, &mut request))
    }
    .context("bring up container loopback")
}

pub struct Relay {
    child: Child,
    output: BufReader<ChildStdout>,
    bundle: std::path::PathBuf,
    active: bool,
}

impl Relay {
    pub fn reserve(bundle: &Path) -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("internal-port-proxy")
            .arg(bundle)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(bundle.join("ports.log"))?)
            .process_group(0)
            .spawn()?;
        let output = BufReader::new(child.stdout.take().context("missing relay output")?);
        let mut relay = Self {
            child,
            output,
            bundle: bundle.to_owned(),
            active: false,
        };
        relay.message("reserved")?;
        Ok(relay)
    }

    fn message(&mut self, expected: &str) -> Result<()> {
        let mut line = String::new();
        self.output.read_line(&mut line)?;
        ensure!(
            line.trim_end() == expected,
            "port relay failed: {}",
            fs::read_to_string(self.bundle.join("ports.log"))
                .unwrap_or_default()
                .trim()
        );
        Ok(())
    }

    pub fn activate(mut self, pid: i32) -> Result<()> {
        let mut input = self.child.stdin.take().context("missing relay input")?;
        writeln!(input, "{pid}")?;
        drop(input);
        self.message("ready")?;
        self.active = true;
        Ok(())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if !self.active {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn namespace_files(pid: i32) -> Result<(File, File)> {
    let path = std::path::PathBuf::from(format!("/proc/{pid}/ns"));
    let start = Instant::now();
    loop {
        match File::open(path.join("user"))
            .and_then(|user| File::open(path.join("net")).map(|net| (user, net)))
        {
            Ok(namespaces) => return Ok(namespaces),
            Err(error) if start.elapsed() >= Duration::from_secs(3) => {
                return Err(error).context("open container network namespaces");
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

pub fn proxy(bundle: &Path) -> Result<()> {
    let publish: Vec<Publish> = serde_json::from_reader(File::open(bundle.join("publish.json"))?)?;
    let mut listeners = Vec::with_capacity(publish.len());
    let mut bindings = Vec::with_capacity(publish.len());
    for rule in publish {
        let address = SocketAddr::new(rule.host, rule.published);
        let listener =
            TcpListener::bind(address).with_context(|| format!("publish TCP {address}"))?;
        listener.set_nonblocking(true)?;
        bindings.push(Binding {
            address: listener.local_addr()?,
            target: rule.target,
        });
        listeners.push(listener);
    }

    println!("reserved");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let pid: i32 = line.trim().parse().context("invalid container PID")?;
    ensure!(pid > 0, "invalid container PID");

    // Listeners remain in the host namespace after setns. The pidfd tells the
    // relay when to close them, even if the container was killed externally.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as libc::c_int;
    io_ok(raw).context("open container process handle")?;
    let process = unsafe { File::from_raw_fd(raw) };
    let (user, net) = namespace_files(pid)?;
    let mut liveness = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let status = unsafe { libc::poll(&mut liveness, 1, 0) };
    io_ok(status)?;
    ensure!(
        status == 0,
        "container exited before the relay could connect"
    );
    io_ok(unsafe { libc::setns(user.as_raw_fd(), libc::CLONE_NEWUSER) })
        .context("join container user namespace")?;
    io_ok(unsafe { libc::setns(net.as_raw_fd(), libc::CLONE_NEWNET) })
        .context("join container network namespace")?;
    drop((user, net));
    let mut file = tempfile::NamedTempFile::new_in(bundle)?;
    serde_json::to_writer(file.as_file_mut(), &bindings)?;
    file.persist(bundle.join("ports.json"))?;
    println!("ready");
    io::stdout().flush()?;

    let active = Arc::new(AtomicUsize::new(0));
    let mut poll = Vec::with_capacity(listeners.len() + 1);
    poll.push(libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    });
    poll.extend(listeners.iter().map(|listener| libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }));
    loop {
        let ready = unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as libc::nfds_t, -1) };
        if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        io_ok(ready)?;
        if poll[0].revents != 0 {
            // Release the published addresses before dropping in-flight workers.
            return Ok(());
        }
        for ((listener, binding), event) in listeners.iter().zip(&bindings).zip(&poll[1..]) {
            if event.revents & libc::POLLIN == 0 {
                continue;
            }
            let Ok((client, _)) = listener.accept() else {
                continue;
            };
            if active.load(Ordering::Relaxed) >= 128 {
                continue;
            }
            active.fetch_add(1, Ordering::Relaxed);
            let active = Arc::clone(&active);
            let target = binding.target;
            thread::spawn(move || {
                let _ = forward(client, target);
                active.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }
}

fn forward(mut client: TcpStream, target: u16) -> Result<()> {
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, target));
    let mut server = TcpStream::connect_timeout(&target, Duration::from_secs(5))?;
    let mut upload = client.try_clone()?;
    let mut destination = server.try_clone()?;
    thread::scope(|scope| {
        scope.spawn(|| {
            let _ = io::copy(&mut upload, &mut destination);
            let _ = destination.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut server, &mut client);
        let _ = client.shutdown(Shutdown::Write);
    });
    Ok(())
}

pub fn bindings(bundle: &Path) -> Result<Vec<Binding>> {
    let path = bundle.join("ports.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

//! The `resolv.conf`, `hosts` and `hostname` files Bocker gives a container, written
//! into its bundle at each start and bind-mounted, the first two read-only.
//!
//! On a user-defined network both are always generated, with the embedded
//! resolver as the nameserver. Otherwise `--dns`, `--dns-search`,
//! `--dns-option` and `--add-host` decide: an isolated container keeps the
//! image's files unless one of them is given, and a host-network container
//! gets the host's `resolv.conf` (and its own `hosts` only with
//! `--add-host`), as in Docker.
//!
//! Every container gets its `hostname`, which it can change, as in Docker.

use std::{
    fs,
    net::{IpAddr, Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::containers::Container;

/// The embedded resolver's address, as in Docker.
pub const RESOLVER: &str = "127.0.0.11";

/// `--add-host` IP that stands for the host's own address.
const HOST_GATEWAY: &str = "host-gateway";

/// The files, and where they are in a container. Where the image has none, the
/// runtime makes an empty one to mount on.
pub(crate) const FILES: [(&str, &str); 3] = [
    ("resolv.conf", "/etc/resolv.conf"),
    ("hosts", "/etc/hosts"),
    ("hostname", "/etc/hostname"),
];

/// A container's `--dns`, `--dns-search`, `--dns-option` and `--add-host`
/// values, as stored in its record.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct DnsSettings {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<IpAddr>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_search: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_options: Vec<String>,
    /// `HOST:IP`, with `IP` possibly `host-gateway`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_hosts: Vec<String>,
}

impl DnsSettings {
    /// Whether the container's `resolv.conf` differs from the default.
    fn changes_resolv(&self) -> bool {
        !(self.dns.is_empty() && self.dns_search.is_empty() && self.dns_options.is_empty())
    }
}

/// `--dns`: an IP address, with Docker's message otherwise.
pub fn parse_dns(text: &str) -> std::result::Result<IpAddr, String> {
    text.parse()
        .map_err(|_| format!("{text} is not an ip address"))
}

/// `--add-host HOST:IP` or `HOST=IP`, with an IPv6 address optionally in
/// brackets, normalized to `HOST:IP`.
pub fn parse_extra_host(text: &str) -> Result<String> {
    let (host, ip) = text
        .split_once('=')
        .or_else(|| text.split_once(':'))
        .filter(|(host, _)| !host.is_empty() && !host.contains(char::is_whitespace))
        .with_context(|| format!("bad format for add-host: {text:?}"))?;
    let ip = ip
        .strip_prefix('[')
        .and_then(|ip| ip.strip_suffix(']'))
        .unwrap_or(ip);
    if ip != HOST_GATEWAY && ip.parse::<IpAddr>().is_err() {
        bail!("invalid IP address in add-host: {ip:?}");
    }
    Ok(format!("{host}:{ip}"))
}

/// The address `host-gateway` stands for: `BOCKER_HOST_GATEWAY_IP`, or the
/// host's address on its default route. Containers reach it through
/// outbound access on a network, or directly with host networking.
fn host_gateway() -> Result<IpAddr> {
    if let Ok(text) = std::env::var("BOCKER_HOST_GATEWAY_IP") {
        return text
            .parse()
            .with_context(|| format!("invalid BOCKER_HOST_GATEWAY_IP {text:?}"));
    }
    // Connecting a UDP socket picks a route without sending anything.
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket
        .connect("192.0.2.1:9")
        .ok()
        .and_then(|()| socket.local_addr().ok())
        .map(|address| address.ip())
        .filter(|ip| !ip.is_unspecified() && !ip.is_loopback())
        .context("cannot find the host's address for host-gateway; set BOCKER_HOST_GATEWAY_IP")
}

/// `IP\tHOST` lines for `--add-host`.
fn extra_host_lines(settings: &DnsSettings) -> Result<String> {
    let mut text = String::new();
    for entry in &settings.extra_hosts {
        let (host, ip) = entry.split_once(':').context("stored extra host")?;
        let ip = if ip == HOST_GATEWAY {
            host_gateway()?.to_string()
        } else {
            ip.to_owned()
        };
        text.push_str(&format!("{ip}\t{host}\n"));
    }
    Ok(text)
}

/// The `search` line: `--dns-search` if given, where `.` means none, or the
/// host's.
fn search_line(host: &str, settings: &DnsSettings) -> String {
    if settings.dns_search.is_empty() {
        return host_lines(host, "search");
    }
    let domains: Vec<&str> = settings
        .dns_search
        .iter()
        .map(String::as_str)
        .filter(|domain| *domain != ".")
        .collect();
    if domains.is_empty() {
        String::new()
    } else {
        format!("search {}\n", domains.join(" "))
    }
}

/// The host's lines that start with `keyword`.
fn host_lines(host: &str, keyword: &str) -> String {
    host.lines()
        .filter(|line| line.split_whitespace().next() == Some(keyword))
        .map(|line| format!("{}\n", line.trim()))
        .collect()
}

/// Points at the embedded resolver, which forwards to `--dns` servers. The
/// options get `ndots:0` unless the user set `ndots`.
fn resolv_conf(host: &str, settings: &DnsSettings) -> String {
    let mut text = format!("# Generated by Bocker.\nnameserver {RESOLVER}\n");
    text.push_str(&search_line(host, settings));
    let mut options = settings.dns_options.clone();
    if !options.iter().any(|option| option.starts_with("ndots:")) {
        options.push("ndots:0".into());
    }
    text.push_str(&format!("options {}\n", options.join(" ")));
    text
}

/// Without the embedded resolver: the `--dns` servers or the host's, then
/// the search domains and options, each the user's or the host's.
fn direct_resolv_conf(host: &str, settings: &DnsSettings) -> String {
    let mut text = String::from("# Generated by Bocker.\n");
    if settings.dns.is_empty() {
        text.push_str(&host_lines(host, "nameserver"));
    } else {
        for server in &settings.dns {
            text.push_str(&format!("nameserver {server}\n"));
        }
    }
    text.push_str(&search_line(host, settings));
    if settings.dns_options.is_empty() {
        text.push_str(&host_lines(host, "options"));
    } else {
        text.push_str(&format!("options {}\n", settings.dns_options.join(" ")));
    }
    text
}

/// Localhost, then the container's names on each of its addresses: the full
/// one, and the part before its first dot.
fn hosts(hostname: &str, domain: Option<&str>, addresses: &[Ipv4Addr]) -> String {
    let mut text = String::from(
        "127.0.0.1\tlocalhost\n::1\tlocalhost ip6-localhost ip6-loopback\n\
         fe00::0\tip6-localnet\nff00::0\tip6-mcastprefix\nff02::1\tip6-allnodes\n\
         ff02::2\tip6-allrouters\n",
    );
    let mut names = hostname.to_owned();
    if let Some(domain) = domain {
        names.push_str(&format!(".{domain}"));
    }
    if let Some((short, _)) = names.split_once('.') {
        names = format!("{names} {short}");
    }
    for address in addresses {
        text.push_str(&format!("{address}\t{names}\n"));
    }
    text
}

/// `/etc/hosts` for the steps of a build with `--add-host`. `extra` is from
/// [`parse_extra_host`].
pub fn build_hosts(extra: Vec<String>) -> Result<String> {
    let settings = DnsSettings {
        extra_hosts: extra,
        ..Default::default()
    };
    Ok(hosts("", None, &[]) + &extra_host_lines(&settings)?)
}

/// What one of the files becomes.
enum Content {
    Generated(String),
    /// A bind mount of the host's own file.
    Host(PathBuf),
}

/// Writes the files `record` needs and mounts them in `spec`, removing
/// Bocker's earlier mounts first. A mount the user chose for either path
/// wins.
pub fn apply(bundle: &Path, record: &Container, spec: &mut Value) -> Result<()> {
    let bundle = bundle.canonicalize()?;
    let sources: Vec<PathBuf> = FILES.iter().map(|(file, _)| bundle.join(file)).collect();
    let host_resolv = Path::new("/etc/resolv.conf").canonicalize().ok();
    let mounts = spec["mounts"].as_array_mut().context("spec mounts")?;
    mounts.retain(|mount| {
        let source = mount["source"].as_str().map(Path::new);
        let ours = source.is_some_and(|source| sources.iter().any(|ours| ours == source));
        // Older releases mounted the host's file at create.
        let old_host_bind = mount["destination"] == "/etc/resolv.conf"
            && source.is_some_and(|source| host_resolv.as_deref() == Some(source));
        !(ours || old_host_bind)
    });

    let settings = &record.dns;
    let host_network = record.network_mode.as_deref() == Some("host");
    let addresses: Vec<Ipv4Addr> = super::ordered_endpoints(record)
        .map(|endpoint| endpoint.ip_address)
        .collect();
    let host_text = fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let resolv = if !addresses.is_empty() {
        Some(Content::Generated(resolv_conf(&host_text, settings)))
    } else if settings.changes_resolv() {
        Some(Content::Generated(direct_resolv_conf(&host_text, settings)))
    } else {
        host_network
            .then_some(host_resolv)
            .flatten()
            .map(Content::Host)
    };
    let hostname = match &record.requested {
        Some(requested) => requested.hostname(spec),
        None => spec["hostname"].as_str().unwrap_or_default().to_owned(),
    };
    let domain = spec["domainname"].as_str().map(str::to_owned);
    let hosts = if !addresses.is_empty() {
        Some(hosts(&hostname, domain.as_deref(), &addresses) + &extra_host_lines(settings)?)
    } else if settings.extra_hosts.is_empty() {
        None
    } else if host_network {
        let mut text = fs::read_to_string("/etc/hosts").unwrap_or_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        Some(text + &extra_host_lines(settings)?)
    } else {
        Some(hosts(&hostname, domain.as_deref(), &[]) + &extra_host_lines(settings)?)
    };

    let read_only = spec["root"]["readonly"] == true;
    let mounts = spec["mounts"].as_array_mut().context("spec mounts")?;
    // Don't add a folder to an image without one, or a file to the user's.
    let named = bundle
        .join("rootfs/etc")
        .symlink_metadata()
        .is_ok_and(|etc| etc.is_dir())
        && !mounts.iter().any(|mount| mount["destination"] == "/etc");
    let contents = [
        resolv,
        hosts.map(Content::Generated),
        named.then(|| Content::Generated(format!("{hostname}\n"))),
    ];
    for (((_, destination), ours), content) in FILES.iter().zip(&sources).zip(contents) {
        let Some(content) = content else {
            continue;
        };
        if mounts
            .iter()
            .any(|mount| mount["destination"] == *destination)
        {
            continue;
        }
        let source = match content {
            Content::Generated(text) => {
                fs::write(ours, text).with_context(|| format!("write {}", ours.display()))?;
                ours.clone()
            }
            Content::Host(path) => path,
        };
        let access = if *destination == "/etc/hostname" && !read_only {
            "rw"
        } else {
            "ro"
        };
        mounts.push(json!({
            "destination": destination, "type": "bind", "source": source,
            "options": ["bind", access, "nosuid", "noexec", "nodev"],
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolv_conf_points_at_the_resolver_and_keeps_search_domains() {
        let text = resolv_conf(
            "nameserver 10.0.0.1\nsearch corp.example\n# search no\n",
            &DnsSettings::default(),
        );
        assert_eq!(
            text,
            "# Generated by Bocker.\nnameserver 127.0.0.11\nsearch corp.example\noptions ndots:0\n"
        );
    }

    #[test]
    fn hosts_lists_the_hostname_on_each_address() {
        let text = hosts(
            "web",
            None,
            &[Ipv4Addr::new(10, 40, 0, 2), Ipv4Addr::new(10, 41, 0, 2)],
        );
        assert!(text.starts_with("127.0.0.1\tlocalhost\n"));
        assert!(text.ends_with("10.40.0.2\tweb\n10.41.0.2\tweb\n"));
        let line = |hostname, domain| {
            let text = hosts(hostname, domain, &[Ipv4Addr::new(10, 40, 0, 2)]);
            text.lines().last().unwrap().to_owned()
        };
        assert_eq!(line("web", Some("ex.com")), "10.40.0.2\tweb.ex.com web");
        assert_eq!(line("a.b", Some("c.d")), "10.40.0.2\ta.b.c.d a");
        assert_eq!(line("web.ex.com", None), "10.40.0.2\tweb.ex.com web");
    }

    #[test]
    fn extra_hosts_take_either_separator_and_bracketed_ipv6() {
        assert_eq!(parse_extra_host("db:10.0.0.9").unwrap(), "db:10.0.0.9");
        assert_eq!(parse_extra_host("db=10.0.0.9").unwrap(), "db:10.0.0.9");
        assert_eq!(parse_extra_host("v6=[::1]").unwrap(), "v6:::1");
        assert_eq!(parse_extra_host("v6:::1").unwrap(), "v6:::1");
        assert_eq!(
            parse_extra_host("gw:host-gateway").unwrap(),
            "gw:host-gateway"
        );
        assert!(parse_extra_host("bad host:10.0.0.9").is_err());
    }

    #[test]
    fn direct_resolv_conf_uses_the_users_values_or_the_hosts() {
        let host = "nameserver 10.0.0.1\nsearch corp.example\noptions edns0\n";
        let mine = DnsSettings {
            dns: vec!["192.0.2.53".parse().unwrap()],
            dns_search: vec![".".into()],
            ..Default::default()
        };
        assert_eq!(
            direct_resolv_conf(host, &mine),
            "# Generated by Bocker.\nnameserver 192.0.2.53\noptions edns0\n"
        );
        let options = DnsSettings {
            dns_options: vec!["rotate".into()],
            ..Default::default()
        };
        assert_eq!(
            direct_resolv_conf(host, &options),
            "# Generated by Bocker.\nnameserver 10.0.0.1\nsearch corp.example\noptions rotate\n"
        );
    }
}

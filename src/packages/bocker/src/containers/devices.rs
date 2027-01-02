//! `--device`: devices of the host in a container.
//!
//! Without root nobody can make a device node, so the container gets a bind
//! of the host's. What it may do with the device is what you may do.

use std::{
    fs,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::image::layers;

/// One `--device`, in Docker's words for `HostConfig.Devices`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Device {
    #[serde(rename = "PathOnHost")]
    host: String,
    #[serde(rename = "PathInContainer")]
    container: String,
    #[serde(rename = "CgroupPermissions")]
    permissions: String,
}

fn permissions(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|letter| "rwm".contains(letter))
        && "rwm".chars().all(|l| text.matches(l).count() < 2)
}

/// Parses `HOST[:CONTAINER][:PERMISSIONS]`.
pub(crate) fn parse(text: &str) -> Result<Device> {
    let parts: Vec<&str> = text.split(':').collect();
    let (host, container, allowed) = match parts.as_slice() {
        [host] => (*host, *host, "rwm"),
        [host, allowed] if permissions(allowed) => (*host, *host, *allowed),
        [host, container] => (*host, *container, "rwm"),
        [host, container, allowed] => (*host, *container, *allowed),
        _ => bail!("invalid device {text:?}: use HOST[:CONTAINER][:PERMISSIONS]"),
    };
    ensure!(!host.is_empty(), "invalid device {text:?}: it has no path");
    ensure!(
        host.starts_with('/'),
        "invalid device {host:?}: use the path of a device, such as /dev/fuse"
    );
    ensure!(
        container.starts_with('/'),
        "invalid device {text:?}: {container:?} is not an absolute path"
    );
    ensure!(
        permissions(allowed),
        "invalid device permissions {allowed:?}: use letters of rwm"
    );
    ensure!(
        allowed.contains('r') && allowed.contains('w'),
        "cannot limit {host} to {allowed:?}: without root, a container can do with a device \
         what you can do. Use rw or rwm"
    );
    Ok(Device {
        host: host.to_owned(),
        container: container.to_owned(),
        permissions: allowed.to_owned(),
    })
}

fn bind(source: &Path, target: &Path) -> Result<Value> {
    let inside = target
        .strip_prefix("/")
        .ok()
        .and_then(|path| layers::safe_relative(path).ok())
        .filter(|path| !path.as_os_str().is_empty())
        .with_context(|| format!("invalid device path {} in the container", target.display()))?;
    ensure!(
        !["proc", "sys"]
            .iter()
            .any(|kernel| inside.starts_with(kernel)),
        "device path {} must be outside /proc and /sys",
        target.display()
    );
    Ok(
        json!({"destination": Path::new("/").join(inside), "type": "bind",
        "source": source, "options": ["bind", "nosuid", "noexec", "rw"]}),
    )
}

fn is_device(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|entry| {
        let kind = entry.file_type();
        kind.is_char_device() || kind.is_block_device()
    })
}

/// Every device in a folder, as Docker adds them for `--device /dev/snd`.
fn inside(folder: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(folder)
        .with_context(|| format!("read the devices in {}", folder.display()))?
        .collect::<std::io::Result<_>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            inside(&path, found)?;
        } else if is_device(&path) {
            found.push(path);
        }
    }
    Ok(())
}

/// The mounts of the spec that bring these devices into a container.
pub(super) fn mounts(devices: &[Device]) -> Result<Vec<Value>> {
    let mut mounts = Vec::new();
    for device in devices {
        let (host, container) = (Path::new(&device.host), Path::new(&device.container));
        let source = host
            .canonicalize()
            .with_context(|| format!("cannot add the device {}", device.host))?;
        if source.is_dir() {
            let mut found = Vec::new();
            inside(&source, &mut found)?;
            ensure!(!found.is_empty(), "{} has no devices", device.host);
            for path in found {
                mounts.push(bind(&path, &container.join(path.strip_prefix(&source)?))?);
            }
        } else {
            ensure!(is_device(&source), "{} is not a device", device.host);
            mounts.push(bind(&source, container)?);
        }
    }
    Ok(mounts)
}

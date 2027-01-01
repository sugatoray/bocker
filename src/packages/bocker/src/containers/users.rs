//! Container users and groups, and the subordinate ID mappings they need.

use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

pub struct User {
    pub uid: u32,
    pub gid: u32,
    pub additional_gids: Vec<u32>,
    /// The home directory from the passwd file, or Docker's fallback.
    pub home: String,
}

impl User {
    pub fn process(&self) -> Value {
        let mut user = json!({"uid": self.uid, "gid": self.gid});
        if !self.additional_gids.is_empty() {
            user["additionalGids"] = json!(self.additional_gids);
        }
        user
    }

    /// Lists the user's own group as an additional one too, as Docker does.
    /// Without a list, the workload keeps the groups of the caller, whose own
    /// group is the container's root group. `setgroups` works only where
    /// `newgidmap` mapped more than that group.
    pub fn without_callers_groups(mut self, gid_mappings: &Value) -> Self {
        let mapped = gid_mappings.as_array().map_or(0, Vec::len);
        if self.uid != 0 && mapped > 1 && !self.additional_gids.contains(&self.gid) {
            self.additional_gids.push(self.gid);
            self.additional_gids.sort_unstable();
        }
        self
    }
}

/// Checks `USER[:GROUP]` syntax without reading an image.
pub fn validate(spec: &str) -> Result<()> {
    split(spec).map(|_| ())
}

fn split(spec: &str) -> Result<(&str, Option<&str>)> {
    let (user, group) = match spec.split_once(':') {
        Some((user, group)) => (user, Some(group)),
        None => (spec, None),
    };
    ensure!(
        !user.is_empty() && group.is_none_or(|group| !group.is_empty() && !group.contains(':')),
        "invalid user {spec:?}: use USER[:GROUP]"
    );
    Ok((user, group))
}

/// Reads a small text file from the container root filesystem without
/// following symbolic links, so an image cannot point Bocker at host files.
fn read_image_file(root: &Path, relative: &str) -> Result<Option<String>> {
    let mut path = root.to_owned();
    let parts: Vec<&str> = relative.split('/').collect();
    for directory in &parts[..parts.len() - 1] {
        path.push(directory);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    path.push(parts[parts.len() - 1]);
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path);
    let file = match file {
        Ok(file) if file.metadata()?.is_file() => file,
        Ok(_) => return Ok(None),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound) => return Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("read /{relative}")),
    };
    let mut text = String::new();
    file.take(16 * 1024 * 1024)
        .read_to_string(&mut text)
        .with_context(|| format!("read /{relative}"))?;
    Ok(Some(text))
}

fn entries(text: &Option<String>) -> impl Iterator<Item = Vec<&str>> {
    text.as_deref()
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| line.split(':').collect::<Vec<_>>())
}

fn group_id(groups: &Option<String>, name: &str) -> Result<u32> {
    if let Ok(gid) = name.parse() {
        return Ok(gid);
    }
    entries(groups)
        .find(|fields| fields.len() >= 3 && fields[0] == name)
        .and_then(|fields| fields[2].parse().ok())
        .with_context(|| format!("unable to find group {name}: no matching entries in group file"))
}

/// Resolves `USER[:GROUP]` and `--group-add` values against the image's
/// passwd and group files, following Docker's rules.
pub fn resolve(root: &Path, spec: &str, group_add: &[String]) -> Result<User> {
    // Implicit root needs only the caller's UID and GID. Resolving "0"
    // alone would also request root's image groups on Alpine.
    let spec = if spec.is_empty() { "0:0" } else { spec };
    let (name, group) = split(spec)?;
    let passwd = read_image_file(root, "etc/passwd")?;
    let groups = read_image_file(root, "etc/group")?;
    let numeric = name.parse::<u32>().ok();
    let entry = entries(&passwd).find(|fields| {
        fields.len() >= 6
            && match numeric {
                Some(uid) => fields[2].parse() == Ok(uid),
                None => fields[0] == name,
            }
    });
    let (uid, mut gid, home, login) = match (entry, numeric) {
        (Some(fields), _) => (
            fields[2].parse().context("invalid passwd entry")?,
            fields[3].parse().context("invalid passwd entry")?,
            fields[5].to_owned(),
            Some(fields[0].to_owned()),
        ),
        (None, Some(uid)) => (
            uid,
            0,
            if uid == 0 { "/root" } else { "/" }.to_owned(),
            None,
        ),
        (None, None) => {
            bail!("unable to find user {name}: no matching entries in passwd file")
        }
    };
    let mut additional = Vec::new();
    if let Some(group) = group {
        gid = group_id(&groups, group)?;
    } else if let Some(login) = &login {
        // Like runc, an explicit group replaces the user's supplementary groups.
        for fields in entries(&groups).filter(|fields| fields.len() >= 4) {
            if fields[3].split(',').any(|member| member == login)
                && let Ok(member_gid) = fields[2].parse()
            {
                additional.push(member_gid);
            }
        }
    }
    for group in group_add {
        additional.push(group_id(&groups, group)?);
    }
    additional.sort_unstable();
    additional.dedup();
    additional.retain(|extra| *extra != gid);
    Ok(User {
        uid,
        gid,
        additional_gids: additional,
        home,
    })
}

fn subordinate_file(variable: &str, default: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(|| default.into(), PathBuf::from)
}

fn invoking_user() -> (u32, Option<String>) {
    let uid = unsafe { libc::geteuid() };
    // SAFETY: this short-lived CLI reads the entry before any other passwd call.
    let entry = unsafe { libc::getpwuid(uid) };
    let name = (!entry.is_null()).then(|| {
        unsafe { std::ffi::CStr::from_ptr((*entry).pw_name) }
            .to_string_lossy()
            .into_owned()
    });
    (uid, name)
}

/// Builds an ID mapping: container ID 0 is the invoking user, and IDs from 1
/// come from the user's subordinate ranges when `highest` needs them.
fn mapping(host: u32, highest: u32, kind: &str, variable: &str, default: &str) -> Result<Value> {
    let mut mappings = vec![json!({"containerID": 0, "hostID": host, "size": 1})];
    if highest == 0 {
        return Ok(json!(mappings));
    }
    let (uid, name) = invoking_user();
    let path = subordinate_file(variable, default);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let owner = uid.to_string();
    let mut next = 1_u64;
    for line in text.lines() {
        let fields: Vec<&str> = line.trim().split(':').collect();
        if fields.len() != 3 || !(fields[0] == owner || Some(fields[0]) == name.as_deref()) {
            continue;
        }
        let (Ok(start), Ok(size)) = (fields[1].parse::<u64>(), fields[2].parse::<u64>()) else {
            continue;
        };
        if size == 0 {
            continue;
        }
        mappings.push(json!({"containerID": next, "hostID": start, "size": size}));
        next += size;
    }
    let (label, flag) = match kind {
        "UID" => ("user", "--add-subuids"),
        _ => ("group", "--add-subgids"),
    };
    let account = name.unwrap_or(owner);
    ensure!(
        u64::from(highest) < next,
        "{label} {highest} needs a subordinate {kind} range; add one for {account} to {} (for example: sudo usermod {flag} 100000-165535 {account})",
        path.display(),
    );
    Ok(json!(mappings))
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|directory| {
            let path = directory.join(tool);
            fs::metadata(&path).is_ok_and(|metadata| {
                std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o111 != 0
            })
        })
    })
}

/// Every ID the invoking user has, if both subordinate ranges exist, cover
/// `user` and can be installed.
fn subordinate_mappings(user: &User) -> Option<(Value, Value)> {
    if !on_path("newuidmap") || !on_path("newgidmap") {
        return None;
    }
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    let highest_gid = user.additional_gids.iter().copied().max().unwrap_or(0);
    let uids = mapping(
        uid,
        user.uid.max(1),
        "UID",
        "BOCKER_SUBUID_PATH",
        "/etc/subuid",
    );
    let gids = mapping(
        gid,
        highest_gid.max(user.gid).max(1),
        "GID",
        "BOCKER_SUBGID_PATH",
        "/etc/subgid",
    );
    Some((uids.ok()?, gids.ok()?))
}

/// The OCI `uidMappings` and `gidMappings` for this user. With `spare_ids`,
/// container root can also switch to other users where the host allows it.
pub fn mappings(user: &User, spare_ids: bool) -> Result<(Value, Value)> {
    let (host_uid, host_gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    if spare_ids && let Some(mappings) = subordinate_mappings(user) {
        return Ok(mappings);
    }
    let highest_gid = user
        .additional_gids
        .iter()
        .copied()
        .chain([user.gid])
        .max()
        .unwrap_or(0);
    let uids = mapping(
        host_uid,
        user.uid,
        "UID",
        "BOCKER_SUBUID_PATH",
        "/etc/subuid",
    )?;
    let gids = mapping(
        host_gid,
        highest_gid,
        "GID",
        "BOCKER_SUBGID_PATH",
        "/etc/subgid",
    )?;
    if user.uid != 0 || highest_gid != 0 {
        ensure!(
            on_path("newuidmap") && on_path("newgidmap"),
            "running as user {}:{} needs newuidmap and newgidmap (the uidmap package) on PATH",
            user.uid,
            user.gid
        );
    }
    Ok((uids, gids))
}

/// The network holder's user namespace mappings, as `[container, host, size]`
/// for UIDs and GIDs. Subordinate ranges are included only when the user has
/// both and `newuidmap`/`newgidmap` can install them; the flag says so.
pub fn holder_mappings() -> (Vec<[u64; 3]>, Vec<[u64; 3]>, bool) {
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    let single = |id: u32| vec![[0, u64::from(id), 1]];
    let ranges = |value: Value| -> Vec<[u64; 3]> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                ["containerID", "hostID", "size"].map(|key| entry[key].as_u64().unwrap_or(0))
            })
            .collect()
    };
    if on_path("newuidmap")
        && on_path("newgidmap")
        && let (Ok(uids), Ok(gids)) = (
            mapping(uid, 1, "UID", "BOCKER_SUBUID_PATH", "/etc/subuid"),
            mapping(gid, 1, "GID", "BOCKER_SUBGID_PATH", "/etc/subgid"),
        )
    {
        return (ranges(uids), ranges(gids), true);
    }
    (single(uid), single(gid), false)
}

/// Checks that every ID of `user` has a mapping in an existing container spec.
pub fn ensure_mapped(spec: &Value, user: &User, text: &str) -> Result<()> {
    let covered = |key: &str, id: u32| {
        spec["linux"][key].as_array().is_some_and(|mappings| {
            mappings.iter().any(|mapping| {
                let start = mapping["containerID"].as_u64().unwrap_or(0);
                let size = mapping["size"].as_u64().unwrap_or(0);
                (start..start + size).contains(&u64::from(id))
            })
        })
    };
    ensure!(
        covered("uidMappings", user.uid)
            && std::iter::once(user.gid)
                .chain(user.additional_gids.iter().copied())
                .all(|gid| covered("gidMappings", gid)),
        "user {text} is outside the container's ID mapping; create the container with that user to map it"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_other_users_with_mapped_groups_leave_the_callers() {
        let groups = |uid, mapped: &Value| {
            let user = User {
                uid,
                gid: 20,
                additional_gids: vec![7, 30],
                home: String::new(),
            };
            user.without_callers_groups(mapped).additional_gids
        };
        let own = json!([{"containerID": 0, "hostID": 1000, "size": 1}]);
        let more = json!([own[0], {"containerID": 1, "hostID": 100000, "size": 65536}]);
        assert_eq!(groups(5, &more), [7, 20, 30]);
        assert_eq!(groups(5, &own), [7, 30]);
        // Root keeps its access to the files of the caller's groups.
        assert_eq!(groups(0, &more), [7, 30]);
    }

    #[test]
    fn symlinked_account_files_are_not_followed() {
        let host = tempfile::tempdir().unwrap();
        fs::write(
            host.path().join("passwd"),
            "app:x:1000:1000::/home/app:/bin/sh\n",
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("etc")).unwrap();
        std::os::unix::fs::symlink(host.path().join("passwd"), root.path().join("etc/passwd"))
            .unwrap();
        let error = resolve(root.path(), "app", &[]).err().unwrap().to_string();
        assert!(error.contains("unable to find user app"), "{error}");

        let linked = tempfile::tempdir().unwrap();
        fs::create_dir(host.path().join("etc")).unwrap();
        fs::write(
            host.path().join("etc/passwd"),
            "app:x:1000:1000::/home/app:/bin/sh\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(host.path().join("etc"), linked.path().join("etc")).unwrap();
        assert!(resolve(linked.path(), "app", &[]).is_err());
        assert_eq!(resolve(linked.path(), "0", &[]).unwrap().home, "/root");
    }
}

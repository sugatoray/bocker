//! The folders a container run from the page can use: none, unless the user
//! names them, and the whole home folder only after a separate yes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use url::form_urlencoded;

use super::server::Reply;

/// The user's home folder, with links resolved.
pub fn user_home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = PathBuf::from(std::env::var_os(name).filter(|home| !home.is_empty())?);
    resolve(&home).ok()
}

/// The real path: links and `..` can't hide where a folder is.
fn resolve(path: &Path) -> std::io::Result<PathBuf> {
    let path = path.canonicalize()?;
    // Windows answers `\\?\C:\…`, which WSL doesn't take.
    Ok(
        match path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) {
            Some(plain) if cfg!(windows) && !plain.starts_with("UNC") => PathBuf::from(plain),
            _ => path,
        },
    )
}

fn bad(message: impl Into<String>) -> Reply {
    Reply::error(400, message)
}

/// The Engine API's mounts for the form's `folders`:
/// `[{"host", "container", "readOnly"}]`. `agreed` is the user's yes to
/// sharing the whole home folder.
pub fn mounts(folders: &Value, agreed: bool) -> Result<Vec<Value>, Reply> {
    let list = match folders {
        Value::Null => return Ok(Vec::new()),
        Value::Array(list) => list,
        _ => return Err(bad("folders must be a list")),
    };
    list.iter().map(|folder| mount(folder, agreed)).collect()
}

fn mount(folder: &Value, agreed: bool) -> Result<Value, Reply> {
    let (Some(host), Some(target)) = (folder["host"].as_str(), folder["container"].as_str()) else {
        return Err(bad("each folder needs its path here and in the container"));
    };
    let read_only = match &folder["readOnly"] {
        Value::Null => false,
        Value::Bool(value) => *value,
        _ => return Err(bad("a folder's readOnly must be true or false")),
    };
    if !Path::new(host).is_absolute() {
        return Err(bad(format!(
            "Give the full path of the folder, not {host:?}"
        )));
    }
    if !target.starts_with('/') {
        return Err(bad(format!(
            "Give the full path in the container, such as /data, not {target:?}"
        )));
    }
    if target.trim_matches('/').is_empty() {
        return Err(bad("A folder can't replace the container's / folder"));
    }
    let real = resolve(Path::new(host))
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| bad(format!("There is no folder {host}")))?;
    let source = real
        .to_str()
        .ok_or_else(|| bad(format!("{host} has a name that isn't UTF-8")))?;
    // The engine splits a mount's fields at commas, so one here could name
    // another folder.
    if source.contains([',', '\n']) || target.contains([',', '\n']) {
        return Err(bad("A shared folder's path can't have a comma"));
    }
    if user_home().is_none_or(|home| home.starts_with(&real)) {
        if !agreed {
            return Err(Reply::json(
                409,
                &json!({
                    "message": format!(
                        "{source} holds your whole home folder. The container could read {}all your files.",
                        if read_only { "" } else { "and change " }
                    ),
                    "confirm": "home",
                }),
            ));
        }
    } else if let Some(data) = super::home().ok().and_then(|data| resolve(&data).ok())
        && (data.starts_with(&real) || real.starts_with(&data))
    {
        return Err(bad(format!("Bocker keeps its own data in {source}")));
    }
    Ok(json!({
        "Type": "bind",
        "Source": source,
        "Target": target,
        "ReadOnly": read_only,
    }))
}

/// The folders in one folder (the home folder if the query names none), for
/// the page's picker.
pub fn list(query: &str) -> Reply {
    let given = form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == "path")
        .map(|(_, path)| PathBuf::from(path.into_owned()))
        .filter(|path| !path.as_os_str().is_empty());
    let path = match given {
        Some(path) if !path.is_absolute() => {
            return bad(format!("{} isn't a full path", path.display()));
        }
        Some(path) => path,
        None => match user_home() {
            Some(home) => home,
            None => return Reply::error(404, "there is no home folder"),
        },
    };
    let entries = resolve(&path).and_then(|path| Ok((std::fs::read_dir(&path)?, path)));
    let (entries, path) = match entries {
        Ok(found) => found,
        Err(error) => return Reply::error(404, format!("Can't open {}: {error}", path.display())),
    };
    let mut folders: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    folders.sort_unstable_by_key(|name| name.to_lowercase());
    Reply::json(
        200,
        &json!({ "path": path, "parent": path.parent(), "folders": folders }),
    )
}

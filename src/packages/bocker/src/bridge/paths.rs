//! Host paths in a client's command line, rewritten to where the guest sees
//! them. The client sends its working directory translated the same way, so
//! relative paths need no change; only absolute host paths in arguments that
//! name files are rewritten. The client's own command definition says which
//! options take values, so option values and container commands are never
//! mistaken for paths.

use clap::Command;

/// How the client's system writes absolute paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Posix,
    Windows,
}

impl Style {
    pub fn native() -> Self {
        if cfg!(windows) {
            Style::Windows
        } else {
            Style::Posix
        }
    }
}

/// Folders the guest can see, as (host prefix, guest prefix) pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shares {
    style: Style,
    entries: Vec<(String, String)>,
}

impl Shares {
    /// Parses `HOST=GUEST` entries separated by `;`, the format of
    /// BOCKER_SHARES.
    pub fn parse(spec: &str, style: Style) -> Result<Self, String> {
        let mut entries = Vec::new();
        for entry in spec.split(';').filter(|entry| !entry.is_empty()) {
            let Some((host, guest)) = entry.split_once('=') else {
                return Err(format!("BOCKER_SHARES entry {entry:?} must be HOST=GUEST"));
            };
            if !is_absolute(host, style) || !guest.starts_with('/') {
                return Err(format!(
                    "BOCKER_SHARES entry {entry:?} must join two absolute paths"
                ));
            }
            entries.push((
                trim(host, style).to_owned(),
                guest.trim_end_matches('/').to_owned(),
            ));
        }
        // Longest host prefix first, so a nested share wins.
        entries.sort_by_key(|(host, _)| std::cmp::Reverse(host.len()));
        Ok(Self { style, entries })
    }

    pub fn style(&self) -> Style {
        self.style
    }

    /// The guest path for an absolute host path, if a share contains it.
    pub fn to_guest(&self, path: &str) -> Option<String> {
        for (host, guest) in &self.entries {
            let Some(rest) = strip_prefix(path, host, self.style) else {
                continue;
            };
            let rest = match self.style {
                Style::Posix => rest.to_owned(),
                Style::Windows => rest.replace('\\', "/"),
            };
            let rest = rest.trim_start_matches('/');
            return Some(if rest.is_empty() {
                if guest.is_empty() {
                    "/".into()
                } else {
                    guest.clone()
                }
            } else {
                format!("{guest}/{rest}")
            });
        }
        None
    }

    /// The host path for a guest path, if a share contains it.
    #[cfg_attr(not(engine), allow(dead_code))]
    pub fn to_host(&self, path: &str) -> Option<String> {
        let mut entries: Vec<&(String, String)> = self.entries.iter().collect();
        // Longest guest prefix first, so a nested share wins.
        entries.sort_by_key(|(_, guest)| std::cmp::Reverse(guest.len()));
        for (host, guest) in entries {
            let Some(rest) = path.strip_prefix(guest.as_str()) else {
                continue;
            };
            if !(rest.is_empty() || rest.starts_with('/')) {
                continue;
            }
            let rest = rest.trim_start_matches('/');
            if rest.is_empty() {
                return Some(host.clone());
            }
            return Some(match self.style {
                Style::Posix => format!("{}/{rest}", host.trim_end_matches('/')),
                Style::Windows => {
                    let rest = rest.replace('/', "\\");
                    if host.ends_with(['\\', '/']) {
                        format!("{host}{rest}")
                    } else {
                        format!("{host}\\{rest}")
                    }
                }
            });
        }
        None
    }

    fn require(&self, path: &str) -> Result<String, String> {
        self.to_guest(path).ok_or_else(|| {
            let hosts: Vec<_> = self.entries.iter().map(|(host, _)| host.as_str()).collect();
            format!(
                "{path} is not in a folder shared with the Bocker VM ({})",
                hosts.join(", ")
            )
        })
    }

    pub(crate) fn rewrite_absolute(&self, value: &str) -> Result<String, String> {
        if is_absolute(value, self.style) {
            self.require(value)
        } else {
            Ok(value.to_owned())
        }
    }
}

pub fn is_absolute(path: &str, style: Style) -> bool {
    match style {
        Style::Posix => path.starts_with('/'),
        Style::Windows => {
            let bytes = path.as_bytes();
            path.starts_with("\\\\")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/'))
        }
    }
}

fn trim(path: &str, style: Style) -> &str {
    let separators: &[char] = match style {
        Style::Posix => &['/'],
        Style::Windows => &['/', '\\'],
    };
    let trimmed = path.trim_end_matches(separators);
    if trimmed.is_empty() || (style == Style::Windows && trimmed.len() == 2) {
        &path[..trimmed.len() + 1]
    } else {
        trimmed
    }
}

/// `path` with the share `host` removed, when `path` is `host` or inside it.
fn strip_prefix<'a>(path: &'a str, host: &str, style: Style) -> Option<&'a str> {
    let matches = match style {
        Style::Posix => path.starts_with(host),
        Style::Windows => {
            path.len() >= host.len()
                && path.is_char_boundary(host.len())
                && path[..host.len()]
                    .replace('/', "\\")
                    .eq_ignore_ascii_case(&host.replace('/', "\\"))
        }
    };
    if !matches {
        return None;
    }
    let rest = &path[host.len()..];
    let boundary = rest.is_empty()
        || host.ends_with(['/', '\\'])
        || rest.starts_with('/')
        || (style == Style::Windows && rest.starts_with('\\'));
    boundary.then_some(rest)
}

/// Options whose values are host files, by long name.
const FILE_OPTIONS: [&str; 9] = [
    "file",
    "env-file",
    "env-from-file",
    "label-file",
    "cidfile",
    "iidfile",
    "output",
    "input",
    "project-directory",
];

/// What path rewriting needs to know about the command line: each
/// command's options and positionals and its subcommands. The client-only
/// build (macOS and Windows) has no engine, and so not the types the full
/// command line is made of; it rebuilds this from `src/cli.json`.
#[cfg_attr(engine, allow(dead_code))]
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Schema {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<OptionSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positionals: Vec<PositionalSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcommands: Vec<Schema>,
}

#[cfg_attr(engine, allow(dead_code))]
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OptionSchema {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<char>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Whether it takes the next argument as its value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub value: bool,
}

#[cfg_attr(engine, allow(dead_code))]
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PositionalSchema {
    pub id: String,
    /// Everything after it belongs to it (a container's own command).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trailing: bool,
}

/// Whether an option takes the next argument as its value. One whose value
/// needs `=`, such as `--init[=BOOL]`, never does.
fn takes_next(option: &clap::Arg) -> bool {
    option.get_action().takes_values() && !option.is_require_equals_set()
}

#[allow(dead_code)]
/// The schema of `command`.
pub fn schema(command: &Command) -> Schema {
    let mut command = command.clone();
    command.build();
    describe(&command)
}

#[allow(dead_code)]
fn describe(command: &Command) -> Schema {
    Schema {
        name: command.get_name().to_owned(),
        aliases: command.get_all_aliases().map(str::to_owned).collect(),
        options: command
            .get_arguments()
            .filter(|a| !a.is_positional())
            .map(|a| OptionSchema {
                id: a.get_id().as_str().to_owned(),
                long: a.get_long().map(str::to_owned),
                short: a.get_short(),
                aliases: a
                    .get_all_aliases()
                    .unwrap_or_default()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                value: takes_next(a),
            })
            .collect(),
        positionals: command
            .get_positionals()
            .map(|a| PositionalSchema {
                id: a.get_id().as_str().to_owned(),
                trailing: a.is_trailing_var_arg_set(),
            })
            .collect(),
        subcommands: command.get_subcommands().map(describe).collect(),
    }
}

#[cfg_attr(engine, allow(dead_code))]
/// A command line that path rewriting reads as it reads the one `schema`
/// describes.
pub fn command(schema: &Schema) -> Command {
    let mut command = Command::new(schema.name.clone())
        .aliases(schema.aliases.clone())
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true);
    for option in &schema.options {
        let mut arg = clap::Arg::new(option.id.clone())
            .aliases(option.aliases.clone())
            .action(if option.value {
                clap::ArgAction::Set
            } else {
                clap::ArgAction::SetTrue
            });
        if let Some(long) = &option.long {
            arg = arg.long(long.clone());
        }
        if let Some(short) = option.short {
            arg = arg.short(short);
        }
        command = command.arg(arg);
    }
    for positional in &schema.positionals {
        let mut arg = clap::Arg::new(positional.id.clone());
        if positional.trailing {
            arg = arg.num_args(1..).trailing_var_arg(true);
        }
        command = command.arg(arg);
    }
    for sub in &schema.subcommands {
        command = command.subcommand(self::command(sub));
    }
    command
}

/// Rewrites the absolute host paths in `args` (without the program name).
pub fn rewrite(command: &Command, args: &[String], shares: &Shares) -> Result<Vec<String>, String> {
    let mut command = command.clone();
    command.build();
    let mut current = &command;
    let mut out = Vec::with_capacity(args.len());
    let mut positional = 0;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        index += 1;
        if arg == "--" {
            out.extend(args[index - 1..].iter().cloned());
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            let takes_value = current
                .get_arguments()
                .find(|a| {
                    a.get_long() == Some(name)
                        || a.get_all_aliases().is_some_and(|all| all.contains(&name))
                })
                .is_some_and(takes_next);
            match (inline, takes_value) {
                (Some(value), _) => {
                    out.push(format!("--{name}={}", rewrite_option(name, value, shares)?))
                }
                (None, true) if index < args.len() => {
                    out.push(arg.clone());
                    out.push(rewrite_option(name, &args[index], shares)?);
                    index += 1;
                }
                _ => out.push(arg.clone()),
            }
            continue;
        }
        if arg.len() > 1 && arg.starts_with('-') && positional_number(arg).is_none() {
            // A cluster of short options; the first that takes a value takes
            // the rest of the cluster or the next argument.
            out.push(arg.clone());
            for (offset, short) in arg.char_indices().skip(1) {
                let Some(option) = current
                    .get_arguments()
                    .find(|a| a.get_short() == Some(short))
                else {
                    continue;
                };
                if !takes_next(option) {
                    continue;
                }
                let name = option.get_long().unwrap_or_default();
                let rest = &arg[offset + short.len_utf8()..];
                if !rest.is_empty() {
                    let value = rewrite_option(name, rest, shares)?;
                    *out.last_mut().unwrap() =
                        format!("{}{value}", &arg[..offset + short.len_utf8()]);
                } else if index < args.len() {
                    out.push(rewrite_option(name, &args[index], shares)?);
                    index += 1;
                }
                break;
            }
            continue;
        }
        // A positional: a subcommand, or an argument of the current command.
        if positional == 0
            && let Some(sub) = current.find_subcommand(arg)
        {
            current = sub;
            out.push(arg.clone());
            continue;
        }
        let positionals: Vec<_> = current.get_positionals().collect();
        let id = positionals
            .get(positional)
            .map(|a| a.get_id().as_str().to_owned());
        out.push(rewrite_positional(
            current.get_name(),
            id.as_deref(),
            arg,
            shares,
        )?);
        positional += 1;
        if positionals.iter().any(|a| a.is_trailing_var_arg_set()) {
            // Everything after the image is the container's own command.
            out.extend(args[index..].iter().cloned());
            break;
        }
    }
    Ok(out)
}

fn positional_number(arg: &str) -> Option<f64> {
    arg.parse().ok()
}

fn rewrite_option(name: &str, value: &str, shares: &Shares) -> Result<String, String> {
    if FILE_OPTIONS.contains(&name) || name == "project-directory" {
        if value == "-" {
            return Ok(value.to_owned());
        }
        return shares.rewrite_absolute(value);
    }
    match name {
        "volume" => rewrite_volume(value, shares),
        // A host-folder volume's folder (`volume create -o device=PATH`).
        "opt" => match value.split_once('=') {
            Some(("device", path)) => Ok(format!("device={}", shares.rewrite_absolute(path)?)),
            _ => Ok(value.to_owned()),
        },
        "mount" => value
            .split(',')
            .map(|field| match field.split_once('=') {
                Some((key @ ("source" | "src"), path)) => {
                    Ok(format!("{key}={}", shares.rewrite_absolute(path)?))
                }
                Some(("volume-opt", option)) if option.starts_with("device=") => Ok(format!(
                    "volume-opt=device={}",
                    shares.rewrite_absolute(&option["device=".len()..])?
                )),
                _ => Ok(field.to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|fields| fields.join(",")),
        _ => Ok(value.to_owned()),
    }
}

/// `SOURCE:TARGET[:OPTIONS]`, where only an absolute SOURCE is a host path.
pub(crate) fn rewrite_volume(value: &str, shares: &Shares) -> Result<String, String> {
    let split = match shares.style() {
        Style::Windows if is_absolute(value, Style::Windows) && !value.starts_with("\\\\") => {
            value[2..].find(':').map(|i| i + 2)
        }
        _ => value.find(':'),
    };
    let Some(split) = split else {
        return Ok(value.to_owned());
    };
    let (source, rest) = value.split_at(split);
    Ok(format!("{}{rest}", shares.rewrite_absolute(source)?))
}

fn rewrite_positional(
    command: &str,
    id: Option<&str>,
    value: &str,
    shares: &Shares,
) -> Result<String, String> {
    match (command, id) {
        ("build", Some("context")) => shares.rewrite_absolute(value),
        ("import", Some("archive")) if value != "-" && !value.contains("://") => {
            shares.rewrite_absolute(value)
        }
        ("cp", Some("source" | "destination")) => {
            // CONTAINER:PATH names a path inside a container.
            let container = match value.split_once(':') {
                Some((name, _)) => {
                    !name.contains(['/', '\\']) && !is_absolute(value, shares.style())
                }
                None => false,
            };
            if container {
                Ok(value.to_owned())
            } else {
                shares.rewrite_absolute(value)
            }
        }
        _ => Ok(value.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posix() -> Shares {
        Shares::parse(
            "/Users/me=/Users/me;/Volumes/data=/mnt/data;/Users/me/inner=/inner",
            Style::Posix,
        )
        .unwrap()
    }

    fn windows() -> Shares {
        Shares::parse("C:\\=/mnt/c;D:\\Work=/mnt/d/Work", Style::Windows).unwrap()
    }

    fn args(line: &str) -> Vec<String> {
        shell_words::split(line).unwrap()
    }

    fn rewritten(line: &str, shares: &Shares) -> Result<String, String> {
        rewrite(&crate::cli_command(), &args(line), shares).map(|out| out.join(" "))
    }

    #[cfg(engine)]
    #[test]
    fn the_committed_cli_schema_is_current() {
        let live = serde_json::to_string_pretty(&schema(&crate::cli_command())).unwrap() + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cli.json");
        if std::env::var_os("BOCKER_WRITE_CLI_SCHEMA").is_some() {
            std::fs::write(path, &live).unwrap();
        }
        assert!(
            std::fs::read_to_string(path).unwrap_or_default() == live,
            "src/cli.json is out of date: run BOCKER_WRITE_CLI_SCHEMA=1 cargo test --bin bocker the_committed_cli_schema_is_current"
        );
    }

    #[test]
    fn a_command_rebuilt_from_its_schema_rewrites_paths_the_same_way() {
        let committed: Schema = serde_json::from_str(include_str!("../cli.json")).unwrap();
        let rebuilt = command(&committed);
        assert_eq!(schema(&rebuilt), committed);
        let shares = posix();
        for line in [
            "run -v /Users/me/src:/src -it --rm alpine sh -c 'ls /Users/me'",
            "run --env-file=/Users/me/.env -w /app alpine",
            "build -f /Users/me/app/Dockerfile -t app /Users/me/app",
            "compose -f /Users/me/app/compose.yaml up -d",
            "compose --env-file /Users/me/app/.env up -d",
            "cp /Users/me/file demo:/tmp",
            "volume create -o type=none -o o=bind -o device=/Users/me/data data",
            "run --mount type=bind,source=/Users/me/src,target=/src alpine",
        ] {
            assert_eq!(
                rewrite(&rebuilt, &args(line), &shares),
                rewrite(&crate::cli_command(), &args(line), &shares),
                "{line}"
            );
        }
    }

    #[test]
    fn maps_paths_inside_shares() {
        let shares = posix();
        assert_eq!(shares.to_guest("/Users/me").as_deref(), Some("/Users/me"));
        assert_eq!(
            shares.to_guest("/Users/me/project/a.txt").as_deref(),
            Some("/Users/me/project/a.txt")
        );
        assert_eq!(
            shares.to_guest("/Users/me/inner/x").as_deref(),
            Some("/inner/x")
        );
        assert_eq!(
            shares.to_guest("/Volumes/data/").as_deref(),
            Some("/mnt/data")
        );
        assert_eq!(shares.to_guest("/Users/meadow"), None);
        assert_eq!(shares.to_guest("/opt"), None);
    }

    #[test]
    fn maps_guest_paths_back_to_host_paths() {
        let shares =
            Shares::parse("/Users/me=/Users/me;/Users/me/work=/mnt/work", Style::Posix).unwrap();
        assert_eq!(
            shares.to_host("/mnt/work/app").as_deref(),
            Some("/Users/me/work/app")
        );
        assert_eq!(
            shares.to_host("/Users/me/src").as_deref(),
            Some("/Users/me/src")
        );
        assert_eq!(
            shares.to_host("/mnt/work").as_deref(),
            Some("/Users/me/work")
        );
        assert_eq!(shares.to_host("/mnt/workshop"), None);
        assert_eq!(shares.to_host("/run/bocker/docker.sock"), None);
        let windows =
            Shares::parse("C:\\Users\\me=/mnt/c/Users/me;D:\\=/mnt/d", Style::Windows).unwrap();
        assert_eq!(
            windows.to_host("/mnt/c/Users/me/src/app").as_deref(),
            Some("C:\\Users\\me\\src\\app")
        );
        assert_eq!(windows.to_host("/mnt/d/data").as_deref(), Some("D:\\data"));
        assert_eq!(windows.to_host("/mnt/d").as_deref(), Some("D:\\"));
    }

    #[test]
    fn maps_windows_drives_case_insensitively() {
        let shares = windows();
        assert_eq!(
            shares.to_guest("C:\\Users\\Me\\app").as_deref(),
            Some("/mnt/c/Users/Me/app")
        );
        assert_eq!(
            shares.to_guest("c:/Users/Me").as_deref(),
            Some("/mnt/c/Users/Me")
        );
        assert_eq!(
            shares.to_guest("D:\\work\\site").as_deref(),
            Some("/mnt/d/Work/site")
        );
        assert_eq!(shares.to_guest("D:\\Workshop"), None);
        assert_eq!(shares.to_guest("E:\\x"), None);
        assert!(is_absolute("\\\\server\\share", Style::Windows));
        assert!(!is_absolute("/data", Style::Windows));
    }

    #[test]
    fn refuses_malformed_shares() {
        assert!(
            Shares::parse("/a", Style::Posix)
                .unwrap_err()
                .contains("HOST=GUEST")
        );
        assert!(
            Shares::parse("relative=/x", Style::Posix)
                .unwrap_err()
                .contains("absolute")
        );
        assert!(
            Shares::parse("C:\\x=relative", Style::Windows)
                .unwrap_err()
                .contains("absolute")
        );
    }

    #[test]
    fn rewrites_host_folder_volume_devices() {
        let shares = posix();
        assert_eq!(
            rewritten("volume create -o type=none --opt o=bind -o device=/Users/me/inner/db --opt=device=/Volumes/data/x db", &shares).unwrap(),
            "volume create -o type=none --opt o=bind -o device=/inner/db --opt=device=/mnt/data/x db"
        );
        assert!(
            rewritten("volume create -o device=/etc/x db", &shares)
                .unwrap_err()
                .contains("/etc/x is not in a folder shared")
        );
    }

    #[test]
    fn rewrites_paths_in_the_forms_below_container_and_image() {
        let shares = posix();
        for (line, expected) in [
            (
                "container run -v /Users/me/inner/src:/src img cat /Users/me/inner",
                "container run -v /inner/src:/src img cat /Users/me/inner",
            ),
            (
                "image build -t a /Users/me/inner",
                "image build -t a /inner",
            ),
            (
                "image load -i /Volumes/data/a.tar",
                "image load -i /mnt/data/a.tar",
            ),
        ] {
            assert_eq!(rewritten(line, &shares).unwrap(), expected);
        }
    }

    #[test]
    fn rewrites_volume_devices_in_mounts() {
        let shares = posix();
        assert_eq!(
            rewritten("run --mount type=volume,target=/db,volume-opt=type=none,volume-opt=o=bind,volume-opt=device=/Users/me/inner/db img", &shares).unwrap(),
            "run --mount type=volume,target=/db,volume-opt=type=none,volume-opt=o=bind,volume-opt=device=/inner/db img"
        );
    }

    #[test]
    fn rewrites_bind_mounts_and_files_but_not_container_paths() {
        let shares = posix();
        assert_eq!(
            rewritten("run --rm -v /Users/me/inner/src:/src:ro -v named:/data -v /anon --env-file /Users/me/inner/.env alpine ls /Users/me/inner", &shares).unwrap(),
            "run --rm -v /inner/src:/src:ro -v named:/data -v /anon --env-file /inner/.env alpine ls /Users/me/inner"
        );
        assert_eq!(
            rewritten(
                "create --volume=/Volumes/data/db:/db --name x -w /work img",
                &shares
            )
            .unwrap(),
            "create --volume=/mnt/data/db:/db --name x -w /work img"
        );
        assert_eq!(
            rewritten("run -itv/Volumes/data:/d img", &shares).unwrap(),
            "run -itv/mnt/data:/d img"
        );
        assert_eq!(
            rewritten("run img -v /Volumes/data:/d", &shares).unwrap(),
            "run img -v /Volumes/data:/d"
        );
        assert_eq!(
            rewritten("container run -e A=/opt img", &shares).unwrap(),
            "container run -e A=/opt img"
        );
    }

    #[test]
    fn an_optional_value_never_takes_the_next_argument() {
        for line in [
            "run -d --init -v /Volumes/data/site:/www nginx",
            "run --init=true --env-file /Volumes/data/env nginx",
        ] {
            assert_eq!(
                rewritten(line, &posix()).unwrap(),
                line.replace("/Volumes/data", "/mnt/data"),
            );
        }
    }

    #[test]
    fn rewrites_build_compose_archive_and_copy_paths() {
        let shares = posix();
        assert_eq!(
            rewritten(
                "build -t app -f /Users/me/inner/Dockerfile /Users/me/inner",
                &shares
            )
            .unwrap(),
            "build -t app -f /inner/Dockerfile /inner"
        );
        assert_eq!(
            rewritten("build -t app .", &shares).unwrap(),
            "build -t app ."
        );
        assert_eq!(
            rewritten("compose -f /Volumes/data/compose.yaml up -d", &shares).unwrap(),
            "compose -f /mnt/data/compose.yaml up -d"
        );
        assert_eq!(
            rewritten("compose up -d -f /Volumes/data/compose.yaml", &shares).unwrap(),
            "compose up -d -f /mnt/data/compose.yaml"
        );
        // `-f` follows the output there.
        assert_eq!(
            rewritten("compose -f /Volumes/data/a.yaml logs -f /Users/me", &shares).unwrap(),
            "compose -f /mnt/data/a.yaml logs -f /Users/me"
        );
        assert_eq!(
            rewritten(
                "compose -f /Volumes/data/a.yaml --file=/Users/me/inner/b.yaml -f c.yaml config",
                &shares
            )
            .unwrap(),
            "compose -f /mnt/data/a.yaml --file=/inner/b.yaml -f c.yaml config"
        );
        assert_eq!(
            rewritten(
                "compose --env-file /Volumes/data/a.env --env-file=/Users/me/inner/b.env up -d",
                &shares
            )
            .unwrap(),
            "compose --env-file /mnt/data/a.env --env-file=/inner/b.env up -d"
        );
        assert_eq!(
            rewritten(
                "compose --project-directory /Volumes/data/app config -o /Volumes/data/out.yaml",
                &shares
            )
            .unwrap(),
            "compose --project-directory /mnt/data/app config -o /mnt/data/out.yaml"
        );
        // `-p` publishes a port here, and what follows the service is its own.
        assert_eq!(
            rewritten(
                "compose run -p 80 --env-from-file /Volumes/data/a.env -v /Users/me/x:/x web cat /Users/me",
                &shares
            )
            .unwrap(),
            "compose run -p 80 --env-from-file /mnt/data/a.env -v /Users/me/x:/x web cat /Users/me"
        );
        // `-f` doesn't ask here, and takes no file.
        assert_eq!(
            rewritten("compose -f /Volumes/data/a.yaml rm -f web", &shares).unwrap(),
            "compose -f /mnt/data/a.yaml rm -f web"
        );
        assert_eq!(
            rewritten("save -o /Volumes/data/a.tar img", &shares).unwrap(),
            "save -o /mnt/data/a.tar img"
        );
        assert_eq!(
            rewritten("load --input=/Volumes/data/a.tar", &shares).unwrap(),
            "load --input=/mnt/data/a.tar"
        );
        assert_eq!(
            rewritten("export -o /Volumes/data/c.tar web", &shares).unwrap(),
            "export -o /mnt/data/c.tar web"
        );
        for (given, expected) in [
            (
                "compose export -o /Volumes/data/c.tar web",
                "compose export -o /mnt/data/c.tar web",
            ),
            (
                "compose cp --all /Volumes/data/f web:/Volumes/data/f",
                "compose cp --all /mnt/data/f web:/Volumes/data/f",
            ),
            (
                "compose -p shop cp web:/Users/me/inner/f /Users/me/inner/f",
                "compose -p shop cp web:/Users/me/inner/f /inner/f",
            ),
        ] {
            assert_eq!(rewritten(given, &shares).unwrap(), expected);
        }
        assert_eq!(
            rewritten("import -m note /Volumes/data/root.tar img:1", &shares).unwrap(),
            "import -m note /mnt/data/root.tar img:1"
        );
        assert_eq!(
            rewritten("import https://example.org/r.tar img", &shares).unwrap(),
            "import https://example.org/r.tar img"
        );
        assert_eq!(
            rewritten("image import - img", &shares).unwrap(),
            "image import - img"
        );
        assert_eq!(
            rewritten("cp web:/etc/hosts /Volumes/data/hosts", &shares).unwrap(),
            "cp web:/etc/hosts /mnt/data/hosts"
        );
        assert_eq!(
            rewritten("container cp /Volumes/data/x web:/x", &shares).unwrap(),
            "container cp /mnt/data/x web:/x"
        );
        assert_eq!(rewritten("tag /a /b", &shares).unwrap(), "tag /a /b");
    }

    #[test]
    fn refuses_unshared_paths() {
        let shares = posix();
        assert_eq!(
            rewritten("run -v /opt/data:/data img", &shares).unwrap_err(),
            "/opt/data is not in a folder shared with the Bocker VM (/Users/me/inner, /Volumes/data, /Users/me)"
        );
        assert!(
            rewritten("build -t x /tmp/ctx", &shares)
                .unwrap_err()
                .starts_with("/tmp/ctx is not")
        );
    }

    #[test]
    fn rewrites_windows_command_lines() {
        let shares = windows();
        assert_eq!(
            rewritten(
                r#"run -v "C:\Users\Me\src:/src:ro" -v data:/data img"#,
                &shares
            )
            .unwrap(),
            "run -v /mnt/c/Users/Me/src:/src:ro -v data:/data img"
        );
        assert_eq!(
            rewritten(r#"cp "C:\notes.txt" web:/tmp"#, &shares).unwrap(),
            "cp /mnt/c/notes.txt web:/tmp"
        );
        assert_eq!(
            rewritten(
                r#"build -f "D:\Work\app\Dockerfile" -t a "D:\Work\app""#,
                &shares
            )
            .unwrap(),
            "build -f /mnt/d/Work/app/Dockerfile -t a /mnt/d/Work/app"
        );
        assert!(
            rewritten(r#"run -v "E:\x:/x" img"#, &shares)
                .unwrap_err()
                .starts_with(r"E:\x is not")
        );
    }
}

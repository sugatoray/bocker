use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::time::SystemTime;

pub fn timestamp() -> String {
    DateTime::<Utc>::from(SystemTime::now()).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub fn instructions(source: &str) -> Result<Vec<(usize, String, String)>> {
    let mut result = Vec::new();
    let mut pending = String::new();
    let mut start = 0;
    // Windows editors can start a UTF-8 file with a byte order mark.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    for (number, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if pending.is_empty() {
            start = number + 1;
        }
        if let Some(part) = line.strip_suffix('\\') {
            pending.push_str(part);
            pending.push(' ');
        } else {
            pending.push_str(line);
            let (instruction, arguments) = pending
                .split_once(char::is_whitespace)
                .filter(|(_, arguments)| !arguments.trim().is_empty())
                .with_context(|| {
                    let name = pending.split_whitespace().next().unwrap_or_default();
                    format!(
                        "line {start}: {} requires at least one argument",
                        name.to_ascii_uppercase()
                    )
                })?;
            result.push((
                start,
                instruction.to_ascii_uppercase(),
                arguments.trim().to_owned(),
            ));
            pending.clear();
        }
    }
    ensure!(pending.is_empty(), "unfinished Dockerfile continuation");
    Ok(result)
}

pub fn command(text: &str, shell: &[String]) -> Result<Vec<String>> {
    if text.starts_with('[') {
        return Ok(serde_json::from_str(text)?);
    }
    let mut argv = shell.to_vec();
    argv.push(text.to_owned());
    Ok(argv)
}

pub fn add_env(config: &mut Value, assignments: &str) -> Result<()> {
    let mut values: Vec<String> = serde_json::from_value(config["Env"].clone()).unwrap_or_default();
    for (name, value) in key_values(assignments, "ENV")? {
        values.retain(|old| old.split_once('=').is_none_or(|(key, _)| key != name));
        values.push(format!("{name}={value}"));
    }
    config["Env"] = json!(values);
    Ok(())
}

fn key_values(text: &str, instruction: &str) -> Result<Vec<(String, String)>> {
    let words = shell_words::split(text)?;
    let first = words
        .first()
        .with_context(|| format!("{instruction} needs an assignment"))?;
    if !first.contains('=') {
        ensure!(
            words.len() >= 2 && !first.is_empty(),
            "{instruction} needs a key and value"
        );
        return Ok(vec![(first.clone(), words[1..].join(" "))]);
    }
    words
        .into_iter()
        .map(|word| {
            let (name, value) = word
                .split_once('=')
                .with_context(|| format!("{instruction} requires KEY=VALUE"))?;
            ensure!(!name.is_empty(), "{instruction} key must be nonempty");
            Ok((name.to_owned(), value.to_owned()))
        })
        .collect()
}

pub fn import_changes(changes: &[String]) -> Result<Value> {
    apply_changes(json!({}), changes)
}

pub fn apply_changes(mut config: Value, changes: &[String]) -> Result<Value> {
    let shell = ["/bin/sh".to_owned(), "-c".to_owned()];
    for change in changes {
        let parsed = instructions(change).context("invalid image change")?;
        ensure!(!parsed.is_empty(), "empty image change");
        for (_, name, args) in parsed {
            apply_change(&mut config, &name, &args, &shell)
                .with_context(|| format!("invalid image change ({name})"))?;
        }
    }
    Ok(config)
}

fn apply_change(config: &mut Value, name: &str, args: &str, shell: &[String]) -> Result<()> {
    match name {
        "CMD" => config["Cmd"] = json!(command(args, shell)?),
        "ENTRYPOINT" => config["Entrypoint"] = json!(command(args, shell)?),
        "ENV" => add_env(config, args)?,
        "LABEL" => {
            for (key, value) in key_values(args, "LABEL")? {
                config["Labels"][key] = json!(value);
            }
        }
        "EXPOSE" => expose(config, args)?,
        "WORKDIR" => {
            let args = shell_words::split(args)?.join(" ");
            ensure!(!args.is_empty(), "WORKDIR needs a path");
            let cwd = config["WorkingDir"].as_str().unwrap_or("/");
            let path = if args.starts_with('/') {
                args
            } else {
                format!("{cwd}/{args}")
            };
            let mut parts = Vec::new();
            for part in path.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    part => parts.push(part),
                }
            }
            config["WorkingDir"] = json!(format!("/{}", parts.join("/")));
        }
        "USER" => {
            let words = shell_words::split(args)?;
            ensure!(
                words.len() == 1 && !words[0].is_empty(),
                "USER needs a user or user:group"
            );
            config["User"] = json!(words[0]);
        }
        "VOLUME" => add_volumes(config, args)?,
        "STOPSIGNAL" => {
            ensure!(valid_signal(args), "invalid stop signal");
            config["StopSignal"] = json!(args);
        }
        "HEALTHCHECK" => config["Healthcheck"] = healthcheck(args, shell)?,
        "ONBUILD" => {
            let (trigger, _) = args
                .split_once(char::is_whitespace)
                .context("ONBUILD needs a Dockerfile instruction")?;
            ensure!(
                !matches!(
                    trigger.to_ascii_uppercase().as_str(),
                    "FROM" | "MAINTAINER" | "ONBUILD"
                ),
                "{trigger} is invalid in ONBUILD"
            );
            let mut triggers: Vec<String> =
                serde_json::from_value(config["OnBuild"].clone()).unwrap_or_default();
            triggers.push(args.to_owned());
            config["OnBuild"] = json!(triggers);
        }
        _ => bail!("{name} is not a valid import change command"),
    }
    Ok(())
}

pub(crate) fn expose(config: &mut Value, args: &str) -> Result<()> {
    for spec in shell_words::split(args)? {
        let (ports, protocol) = spec.split_once('/').unwrap_or((&spec, "tcp"));
        let protocol = protocol.to_ascii_lowercase();
        ensure!(
            matches!(protocol.as_str(), "tcp" | "udp" | "sctp"),
            "invalid port protocol"
        );
        let (first, last) = ports.split_once('-').unwrap_or((ports, ports));
        let first: u16 = first.parse().context("invalid exposed port")?;
        let last: u16 = last.parse().context("invalid exposed port")?;
        ensure!(first > 0 && first <= last, "invalid exposed port range");
        for port in first..=last {
            config["ExposedPorts"][format!("{port}/{protocol}")] = json!({});
        }
    }
    Ok(())
}

pub(crate) fn add_volumes(config: &mut Value, args: &str) -> Result<()> {
    let paths: Vec<String> = if args.starts_with('[') {
        serde_json::from_str(args)?
    } else {
        shell_words::split(args)?
    };
    ensure!(
        !paths.is_empty() && paths.iter().all(|path| !path.trim().is_empty()),
        "VOLUME needs a path"
    );
    for path in paths {
        config["Volumes"][path] = json!({});
    }
    Ok(())
}

pub(crate) fn normalize_signal(signal: &str) -> Result<String> {
    ensure!(valid_signal(signal), "invalid signal {signal:?}");
    if let Ok(number) = signal.parse::<u8>() {
        return Ok(number.to_string());
    }
    let upper = signal.to_ascii_uppercase();
    Ok(upper.strip_prefix("SIG").unwrap_or(&upper).to_owned())
}

/// A signal as Docker reports it in events: its number, for a name this
/// host knows; otherwise the normalized name.
pub(crate) fn signal_number(signal: &str) -> String {
    let Ok(name) = normalize_signal(signal) else {
        return signal.to_owned();
    };
    let number = match name.as_str() {
        "ABRT" | "IOT" => libc::SIGABRT,
        "ALRM" => libc::SIGALRM,
        "BUS" => libc::SIGBUS,
        "CHLD" | "CLD" => libc::SIGCHLD,
        "CONT" => libc::SIGCONT,
        "FPE" => libc::SIGFPE,
        "HUP" => libc::SIGHUP,
        "ILL" => libc::SIGILL,
        "INT" => libc::SIGINT,
        "IO" | "POLL" => libc::SIGIO,
        "KILL" => libc::SIGKILL,
        "PIPE" => libc::SIGPIPE,
        "PROF" => libc::SIGPROF,
        "PWR" => libc::SIGPWR,
        "QUIT" => libc::SIGQUIT,
        "SEGV" => libc::SIGSEGV,
        "STKFLT" => libc::SIGSTKFLT,
        "STOP" => libc::SIGSTOP,
        "SYS" => libc::SIGSYS,
        "TERM" => libc::SIGTERM,
        "TRAP" => libc::SIGTRAP,
        "TSTP" => libc::SIGTSTP,
        "TTIN" => libc::SIGTTIN,
        "TTOU" => libc::SIGTTOU,
        "URG" => libc::SIGURG,
        "USR1" => libc::SIGUSR1,
        "USR2" => libc::SIGUSR2,
        "VTALRM" => libc::SIGVTALRM,
        "WINCH" => libc::SIGWINCH,
        "XCPU" => libc::SIGXCPU,
        "XFSZ" => libc::SIGXFSZ,
        _ => return name,
    };
    number.to_string()
}

fn valid_signal(signal: &str) -> bool {
    if let Ok(number) = signal.parse::<u8>() {
        return (1..=64).contains(&number);
    }
    let upper = signal.to_ascii_uppercase();
    let name = upper.strip_prefix("SIG").unwrap_or(&upper);
    matches!(
        name,
        "ABRT"
            | "ALRM"
            | "BUS"
            | "CHLD"
            | "CLD"
            | "CONT"
            | "FPE"
            | "HUP"
            | "ILL"
            | "INT"
            | "IO"
            | "IOT"
            | "KILL"
            | "PIPE"
            | "POLL"
            | "PROF"
            | "PWR"
            | "QUIT"
            | "SEGV"
            | "STKFLT"
            | "STOP"
            | "SYS"
            | "TERM"
            | "TRAP"
            | "TSTP"
            | "TTIN"
            | "TTOU"
            | "URG"
            | "USR1"
            | "USR2"
            | "VTALRM"
            | "WINCH"
            | "XCPU"
            | "XFSZ"
            | "RTMIN"
            | "RTMAX"
    ) || ["RTMIN+", "RTMAX-"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|offset| offset.parse::<u8>().is_ok_and(|number| number <= 30))
    })
}

pub(crate) fn healthcheck(mut args: &str, shell: &[String]) -> Result<Value> {
    let mut config = json!({});
    while args.starts_with("--") {
        let (flag, remaining) = args
            .split_once(char::is_whitespace)
            .context("HEALTHCHECK needs CMD")?;
        let (name, value) = flag
            .split_once('=')
            .context("HEALTHCHECK options require --option=value")?;
        match name {
            "--interval" => config["Interval"] = json!(duration_nanos(value)?),
            "--timeout" => config["Timeout"] = json!(duration_nanos(value)?),
            "--start-period" => config["StartPeriod"] = json!(duration_nanos(value)?),
            "--start-interval" => config["StartInterval"] = json!(duration_nanos(value)?),
            "--retries" => {
                let retries = value
                    .parse::<u32>()
                    .context("invalid HEALTHCHECK retries")?;
                ensure!(retries > 0, "HEALTHCHECK retries must be positive");
                config["Retries"] = json!(retries);
            }
            _ => bail!("unknown HEALTHCHECK option {name}"),
        }
        args = remaining.trim_start();
    }
    if args.eq_ignore_ascii_case("NONE") {
        return Ok(json!({"Test": ["NONE"]}));
    }
    let (name, args) = args
        .split_once(char::is_whitespace)
        .context("HEALTHCHECK needs CMD or NONE")?;
    let args = args.trim_start();
    ensure!(
        name.eq_ignore_ascii_case("CMD") && !args.is_empty(),
        "HEALTHCHECK needs CMD or NONE"
    );
    config["Test"] = if args.starts_with('[') {
        let mut command = command(args, shell)?;
        ensure!(!command.is_empty(), "HEALTHCHECK CMD must be nonempty");
        command.insert(0, "CMD".into());
        json!(command)
    } else {
        json!(["CMD-SHELL", args])
    };
    Ok(config)
}

pub(crate) fn duration_nanos(mut text: &str) -> Result<u64> {
    const UNITS: [(&str, u128); 8] = [
        ("ns", 1),
        ("us", 1_000),
        ("µs", 1_000),
        ("μs", 1_000),
        ("ms", 1_000_000),
        ("s", 1_000_000_000),
        ("m", 60_000_000_000),
        ("h", 3_600_000_000_000),
    ];
    text = text.strip_prefix('+').unwrap_or(text);
    if text == "0" {
        return Ok(0);
    }
    ensure!(!text.is_empty(), "empty HEALTHCHECK duration");
    let mut total = 0_u128;
    while !text.is_empty() {
        let end = text
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .unwrap_or(text.len());
        let (number, suffix) = text.split_at(end);
        let (unit, rest) = UNITS
            .iter()
            .find_map(|(unit, nanos)| suffix.strip_prefix(unit).map(|rest| (*nanos, rest)))
            .context("invalid HEALTHCHECK duration unit")?;
        // Parse each number before scaling to nanoseconds, including fractional units.
        let number = number
            .parse::<f64>()
            .context("invalid HEALTHCHECK duration")?;
        let nanos = number * unit as f64;
        ensure!(
            nanos.is_finite() && nanos <= i64::MAX as f64,
            "HEALTHCHECK duration overflow"
        );
        total += nanos as u128;
        ensure!(total <= i64::MAX as u128, "HEALTHCHECK duration overflow");
        text = rest;
    }
    Ok(total as u64)
}

//! Docker's `ps` presentation: relative times, command truncation, port
//! ranges and space-aligned columns.

use std::{
    io::Write,
    time::{Duration, SystemTime},
};

use anyhow::Result;

use crate::containers::ports::Binding;

/// Formats the time from `since` to `now` the way Docker's
/// `units.HumanDuration` does.
pub fn human_duration(now: SystemTime, since: SystemTime) -> String {
    let elapsed = now.duration_since(since).unwrap_or(Duration::ZERO);
    let seconds = elapsed.as_secs();
    let hours = seconds / 3600;
    match seconds {
        0 => "Less than a second".into(),
        1 => "1 second".into(),
        2..60 => format!("{seconds} seconds"),
        60..120 => "About a minute".into(),
        120..3600 => format!("{} minutes", seconds / 60),
        3600..7200 => "About an hour".into(),
        _ if hours < 48 => format!("{hours} hours"),
        _ if hours < 24 * 7 * 2 => format!("{} days", hours / 24),
        _ if hours < 24 * 30 * 2 => format!("{} weeks", hours / 24 / 7),
        _ if hours < 24 * 365 * 2 => format!("{} months", hours / 24 / 30),
        _ => format!("{} years", hours / 24 / 365),
    }
}

/// The program and its arguments in one line, as Docker joins them: an
/// argument with a space gets quotes.
pub fn command_line(args: &[String]) -> String {
    let words = args.iter().enumerate().map(|(index, arg)| {
        if index > 0 && arg.contains(' ') {
            format!("'{arg}'")
        } else {
            arg.clone()
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

/// Quotes text as Go's `%q` does.
fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for letter in text.chars() {
        match letter {
            '"' | '\\' => quoted.extend(['\\', letter]),
            '\x07' => quoted.push_str("\\a"),
            '\x08' => quoted.push_str("\\b"),
            '\x0c' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\x0b' => quoted.push_str("\\v"),
            _ if letter.is_ascii_control() => {
                quoted.push_str(&format!("\\x{:02x}", letter as u32));
            }
            _ if letter.is_control() || (letter.is_whitespace() && letter != ' ') => {
                quoted.push_str(&format!("\\u{:04x}", letter as u32));
            }
            _ => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

/// Quotes a command, cut to 20 characters with an ellipsis unless `full`
/// output was asked for.
pub fn command(text: &str, truncate: bool) -> String {
    let shown = if truncate && text.chars().count() > 20 {
        text.chars().take(19).chain(['…']).collect()
    } else {
        text.to_owned()
    };
    quoted(&shown)
}

/// Formats published ports like Docker's `DisplayablePorts`: ports sorted
/// by container port, runs published on the same port number joined into
/// `IP:FIRST-LAST->FIRST-LAST/PROTO`, then each other mapping on its own.
pub fn ports(bindings: &[Binding]) -> String {
    let mut sorted: Vec<(u16, String, u16, &str)> = bindings
        .iter()
        .map(|b| {
            (
                b.target,
                b.address.ip().to_string(),
                b.address.port(),
                b.protocol.as_str(),
            )
        })
        .collect();
    sorted.sort();
    let join = |ip: &str, port: &str| {
        if ip.contains(':') {
            format!("[{ip}]:{port}")
        } else {
            format!("{ip}:{port}")
        }
    };
    let form = |(ip, protocol, first, last): &(String, &str, u16, u16)| {
        let range = if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        };
        format!("{}->{range}/{protocol}", join(ip, &range))
    };
    let mut result = Vec::new();
    let mut mappings = Vec::new();
    // Open groups in first-seen order, keyed by address and protocol.
    let mut groups: Vec<(String, &str, u16, u16)> = Vec::new();
    for (target, ip, published, protocol) in sorted {
        if published != target {
            mappings.push(format!(
                "{}->{target}/{protocol}",
                join(&ip, &published.to_string())
            ));
            continue;
        }
        match groups.iter_mut().find(|g| g.0 == ip && g.1 == protocol) {
            None => groups.push((ip, protocol, target, target)),
            Some(group) if target == group.3.wrapping_add(1) => group.3 = target,
            Some(group) => {
                result.push(form(group));
                group.2 = target;
                group.3 = target;
            }
        }
    }
    result.extend(groups.iter().map(form));
    result.extend(mappings);
    result.join(", ")
}

/// Writes rows aligned like Docker's tabwriter: each column is at least 10
/// characters wide with 3 spaces of padding, and the last is not padded.
pub fn write_table(out: &mut impl Write, rows: impl Iterator<Item = Vec<String>>) -> Result<()> {
    write_columns(out, rows, 10, 3)
}

/// Writes rows in columns of at least `least` characters, `padding` of them
/// spaces. Docker Compose has other widths than the rest of Docker.
pub fn write_columns(
    out: &mut impl Write,
    rows: impl Iterator<Item = Vec<String>>,
    least: usize,
    padding: usize,
) -> Result<()> {
    let rows: Vec<Vec<String>> = rows.collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count() + padding)
                .max()
                .unwrap_or(0)
                .max(least)
        })
        .collect();
    for row in rows {
        let mut line = String::new();
        for (column, cell) in row.iter().enumerate() {
            line.push_str(cell);
            if column + 1 < row.len() {
                let pad = widths[column] - cell.chars().count();
                line.extend(std::iter::repeat_n(' ', pad));
            }
        }
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_follow_docker_wording() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let ago = |seconds| human_duration(now, now - Duration::from_secs(seconds));
        assert_eq!(ago(0), "Less than a second");
        assert_eq!(ago(1), "1 second");
        assert_eq!(ago(59), "59 seconds");
        assert_eq!(ago(90), "About a minute");
        assert_eq!(ago(150), "2 minutes");
        assert_eq!(ago(3700), "About an hour");
        assert_eq!(ago(47 * 3600), "47 hours");
        assert_eq!(ago(3 * 86400), "3 days");
        assert_eq!(ago(20 * 86400), "2 weeks");
        assert_eq!(ago(90 * 86400), "3 months");
        assert_eq!(ago(800 * 86400), "2 years");
        // A clock that went backwards reads as now.
        assert_eq!(
            human_duration(now, now + Duration::from_secs(5)),
            "Less than a second"
        );
    }

    #[test]
    fn commands_are_quoted_and_cut_to_twenty_characters() {
        assert_eq!(command("sleep 1", true), "\"sleep 1\"");
        assert_eq!(
            command("0123456789abcdefghijXYZ", true),
            "\"0123456789abcdefghi…\""
        );
        assert_eq!(
            command("0123456789abcdefghijXYZ", false),
            "\"0123456789abcdefghijXYZ\""
        );
    }

    #[test]
    fn ports_group_like_docker() {
        let binding = |address: &str, target| Binding {
            address: address.parse().unwrap(),
            target,
            protocol: crate::containers::ports::Protocol::Tcp,
        };
        let text = ports(&[
            binding("127.0.0.1:8001", 8001),
            binding("127.0.0.1:8000", 8000),
            binding("127.0.0.1:9000", 80),
            binding("[::]:8000", 8000),
            binding("127.0.0.1:8005", 8005),
        ]);
        assert_eq!(
            text,
            "127.0.0.1:8000-8001->8000-8001/tcp, 127.0.0.1:8005->8005/tcp, [::]:8000->8000/tcp, 127.0.0.1:9000->80/tcp"
        );
    }
}

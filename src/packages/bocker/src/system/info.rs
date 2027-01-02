//! The text of `bocker info`, which the browser interface also shows. Both
//! builds have it: on macOS and Windows the document comes from the VM.

use serde_json::{Value, json};

use crate::bridge::client;

/// Bytes in binary units, as Docker's `BytesSize` writes them.
fn binary_size(bytes: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    significant(value, units[unit])
}

/// Go's `%.4g` for values from 0 to 1024.
pub(super) fn significant(value: f64, unit: &str) -> String {
    let precision = match value {
        value if value >= 1000.0 => 0,
        value if value >= 100.0 => 1,
        value if value >= 10.0 => 2,
        _ => 3,
    };
    let text = format!("{value:.precision$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    format!("{text}{unit}")
}

/// The program that the person ran: this one, or the client of the command
/// bridge that sent the command here.
pub(super) fn client_document() -> Value {
    let sent = std::env::var(client::CLIENT_VERSION).unwrap_or_else(|_| client::client_version());
    let mut parts = sent.split(' ');
    let mut next = || parts.next().unwrap_or_default().to_owned();
    let (version, os, arch) = (next(), next(), next());
    json!({
        "Platform": { "Name": format!("Bocker {version}") },
        "Version": version,
        "Os": os,
        "Arch": arch,
    })
}

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Adds to the Engine API's `/info` what `bocker info` knows of its own side.
pub(crate) fn with_client(mut info: Value) -> Value {
    let mut client = client_document();
    client["Debug"] = json!(false);
    info["ClientInfo"] = client;
    info
}

fn line(out: &mut String, indent: usize, name: &str, value: &Value) {
    let value = match value {
        Value::String(value) => value.clone(),
        value => value.to_string(),
    };
    out.push_str(&format!("{:indent$}{name}: {value}\n", ""));
}

/// Docker's text layout, without the lines for parts Bocker doesn't have
/// (containerd, runc, CLI plugins and contexts).
pub(crate) fn info_text(info: &Value) -> String {
    let client = &info["ClientInfo"];
    let mut out = format!(
        "Client: {}\n Version:    {}\n Debug Mode: {}\n\nServer:\n",
        text(&client["Platform"]["Name"]),
        text(&client["Version"]),
        client["Debug"],
    );
    line(&mut out, 1, "Containers", &info["Containers"]);
    line(&mut out, 2, "Running", &info["ContainersRunning"]);
    line(&mut out, 2, "Paused", &info["ContainersPaused"]);
    line(&mut out, 2, "Stopped", &info["ContainersStopped"]);
    for (name, key) in [
        ("Images", "Images"),
        ("Server Version", "ServerVersion"),
        ("Storage Driver", "Driver"),
        ("Logging Driver", "LoggingDriver"),
        ("Cgroup Driver", "CgroupDriver"),
        ("Cgroup Version", "CgroupVersion"),
    ] {
        line(&mut out, 1, name, &info[key]);
    }
    out.push_str(" Plugins:\n");
    for kind in ["Volume", "Network", "Log"] {
        let plugins: Vec<_> = info["Plugins"][kind]
            .as_array()
            .into_iter()
            .flatten()
            .map(text)
            .collect();
        out.push_str(&format!("  {kind}: {}\n", plugins.join(" ")));
    }
    out.push_str(&format!(
        " Swarm: {}\n",
        text(&info["Swarm"]["LocalNodeState"])
    ));
    let runtimes: Vec<_> = info["Runtimes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, _)| name.as_str())
        .collect();
    out.push_str(&format!(
        " Runtimes: {}\n Default Runtime: {}\n",
        runtimes.join(" "),
        text(&info["DefaultRuntime"])
    ));
    let init = text(&info["InitBinary"]);
    if !init.is_empty() {
        out.push_str(&format!(" Init Binary: {init}\n"));
    }
    out.push_str(" Security Options:\n");
    for option in info["SecurityOptions"].as_array().into_iter().flatten() {
        // `name=seccomp,profile=builtin`
        for part in text(option).split(',') {
            match part.split_once('=') {
                Some(("name", name)) => out.push_str(&format!("  {name}\n")),
                Some((key, value)) => {
                    let mut rest = key.chars();
                    let first = rest.next().map(|first| first.to_ascii_uppercase());
                    out.extend("   ".chars().chain(first).chain(rest));
                    out.push_str(&format!(": {value}\n"));
                }
                None => {}
            }
        }
    }
    let memory = binary_size(info["MemTotal"].as_u64().unwrap_or(0));
    for (name, value) in [
        ("Kernel Version", &info["KernelVersion"]),
        ("Operating System", &info["OperatingSystem"]),
        ("OSType", &info["OSType"]),
        ("Architecture", &info["Architecture"]),
        ("CPUs", &info["NCPU"]),
        ("Total Memory", &json!(memory)),
        ("Name", &info["Name"]),
        ("ID", &info["ID"]),
        ("Docker Root Dir", &info["DockerRootDir"]),
        ("Debug Mode", &info["Debug"]),
        ("Experimental", &info["ExperimentalBuild"]),
        ("Live Restore Enabled", &info["LiveRestoreEnabled"]),
    ] {
        line(&mut out, 1, name, value);
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_have_binary_units_as_in_docker() {
        assert_eq!(binary_size(16_868_573_184), "15.71GiB");
        assert_eq!(binary_size(1023 * 1024), "1023KiB");
    }

    /// The browser interface can show another engine, with any answer.
    #[test]
    fn an_odd_document_still_gives_a_text() {
        let odd = json!({ "Name": 3, "SecurityOptions": ["=x", "é=1", "name=seccomp,profile=p"] });
        let text = info_text(&with_client(odd));
        assert!(text.contains(" Name: 3\n"), "{text}");
        assert!(text.contains("  seccomp\n   Profile: p\n"), "{text}");
    }
}

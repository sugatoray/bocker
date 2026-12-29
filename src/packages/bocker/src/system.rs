//! `bocker version`, `info`, `system df` and `system prune`: what is
//! installed, what the store holds and how much of it can go. The figures
//! come from the Engine API's documents, so `docker` shows the same.

use anyhow::Result;
use clap::Args;
use serde_json::{Value, json};

use crate::{
    bridge::client,
    engine_api::{info_document, version_document},
    events::format::{parse_template, render, template_value},
    store::Store,
};

mod prune;
mod usage;
pub use prune::{Options as PruneOptions, prune};
pub use usage::{Options as UsageOptions, disk_usage};

#[derive(Args)]
pub struct FormatOptions {
    /// Output JSON (json) or a Go template's text
    #[arg(short, long)]
    format: Option<String>,
}

/// Bytes as Docker's `HumanSize` writes them: four significant digits.
fn human_size(bytes: u64) -> String {
    let units = ["B", "kB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    significant(value, units[unit])
}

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
fn significant(value: f64, unit: &str) -> String {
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

/// Prints a document as compact JSON or with a template, and returns the
/// exit status Docker has: 64 for a template it can't parse, 1 for one that
/// fails.
fn print_formatted(name: &str, format: &str, document: &Value) -> Result<i32> {
    if format == "json" {
        println!("{}", serde_json::to_string(document)?);
        return Ok(0);
    }
    let template = match parse_template(name, format) {
        Ok(template) => template,
        Err(error) => return Ok(unparsed(&error)),
    };
    match render(&template, template_value(document)) {
        Ok(text) => {
            println!("{text}");
            Ok(0)
        }
        Err(error) => Ok(failed(&error)),
    }
}

fn unparsed(error: &anyhow::Error) -> i32 {
    eprintln!("bocker: template parsing error: {error:#}");
    64
}

fn failed(error: &anyhow::Error) -> i32 {
    eprintln!("bocker: {error:#}");
    1
}

/// The program that the person ran: this one, or the client of the command
/// bridge that sent the command here.
fn client_document() -> Value {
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

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn version(options: &FormatOptions) -> Result<i32> {
    let mut document = json!({ "Client": client_document(), "Server": version_document() });
    let (client, server) = (&document["Client"], &document["Server"]);
    match options
        .format
        .as_deref()
        .filter(|format| !format.is_empty())
    {
        Some(format) => {
            // Docker's templates use the names of its Go fields, which
            // differ from the JSON names here.
            if format.contains(".APIVersion") {
                document["Server"]["APIVersion"] = server["ApiVersion"].clone();
            }
            return print_formatted("version", format, &document);
        }
        None => print!(
            "\
Client: {}
 Version:           {}
 OS/Arch:           {}/{}

Server: {}
 Engine:
  Version:          {}
  API version:      {} (minimum version {})
  OS/Arch:          {}/{}
  Experimental:     {}
",
            text(&client["Platform"]["Name"]),
            text(&client["Version"]),
            text(&client["Os"]),
            text(&client["Arch"]),
            text(&server["Platform"]["Name"]),
            text(&server["Version"]),
            text(&server["ApiVersion"]),
            text(&server["MinAPIVersion"]),
            text(&server["Os"]),
            text(&server["Arch"]),
            server["Experimental"],
        ),
    }
    Ok(0)
}

pub fn info(store: &Store, options: &FormatOptions) -> Result<i32> {
    let mut info = info_document(&store.root)?;
    let mut client = client_document();
    client["Debug"] = json!(false);
    info["ClientInfo"] = client;
    if let Some(format) = options
        .format
        .as_deref()
        .filter(|format| !format.is_empty())
    {
        return print_formatted("info", format, &info);
    }
    print!("{}", info_text(&info));
    for warning in info["Warnings"].as_array().into_iter().flatten() {
        eprintln!("{}", text(warning));
    }
    Ok(0)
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
fn info_text(info: &Value) -> String {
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
                    let (first, rest) = key.split_at(1);
                    out.push_str(&format!("   {}{rest}: {value}\n", first.to_uppercase()));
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
    fn sizes_have_four_significant_digits_as_in_docker() {
        for (bytes, expected) in [
            (0, "0B"),
            (999, "999B"),
            (1000, "1kB"),
            (1_234_567, "1.235MB"),
            (12_345_678, "12.35MB"),
            (123_456_789, "123.5MB"),
            (999_960_000, "1000MB"),
            (u64::MAX, "18.45EB"),
        ] {
            assert_eq!(human_size(bytes), expected);
        }
        assert_eq!(binary_size(16_868_573_184), "15.71GiB");
        assert_eq!(binary_size(1023 * 1024), "1023KiB");
    }
}

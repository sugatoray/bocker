//! `bocker version`, `info`, `system df` and `system prune`: what is
//! installed, what the store holds and how much of it can go. The figures
//! come from the Engine API's documents, so `docker` shows the same.

use anyhow::Result;
use clap::Args;
use serde_json::{Value, json};

use crate::{
    engine_api::{info_document, version_document},
    events::format::{parse_template, render, template_value},
    store::Store,
};

use super::info::{client_document, info_text, significant, text, with_client};

#[derive(Args)]
pub struct FormatOptions {
    /// Output JSON (json) or a Go template's text
    #[arg(short, long)]
    format: Option<String>,
}

/// Bytes as Docker's `HumanSize` writes them: four significant digits.
pub(super) fn human_size(bytes: u64) -> String {
    let units = ["B", "kB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    significant(value, units[unit])
}

/// Prints a document as compact JSON or with a template, and returns the
/// exit status Docker has: 64 for a template it can't parse, 1 for one that
/// fails.
pub(super) fn print_formatted(name: &str, format: &str, document: &Value) -> Result<i32> {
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

pub(super) fn unparsed(error: &anyhow::Error) -> i32 {
    eprintln!("bocker: template parsing error: {error:#}");
    64
}

pub(super) fn failed(error: &anyhow::Error) -> i32 {
    eprintln!("bocker: {error:#}");
    1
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
    let info = with_client(info_document(&store.root)?);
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
    }
}

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::containers::platform as host_architecture;

pub struct ImagePlatform<'a> {
    pub os: &'a str,
    pub architecture: &'a str,
    pub variant: Option<&'a str>,
}

impl<'a> ImagePlatform<'a> {
    pub fn parse(input: &'a str) -> Result<Self> {
        let parts: Vec<_> = input.split('/').collect();
        let (os, architecture, variant) = match parts.as_slice() {
            ["linux" | "windows" | "darwin"] => (parts[0], host_architecture(), None),
            [architecture] => ("linux", *architecture, None),
            [os, architecture] => (*os, *architecture, None),
            [os, architecture, variant] => (*os, *architecture, Some(*variant)),
            _ => bail!("invalid platform {input:?}, expected OS/ARCH[/VARIANT]"),
        };
        ensure!(
            [Some(os), Some(architecture), variant]
                .into_iter()
                .flatten()
                .all(valid_part),
            "invalid platform {input:?}, expected OS/ARCH[/VARIANT]"
        );
        Ok(Self::normalized(os, architecture, variant))
    }

    pub fn from_config(config: &'a Value) -> Result<Self> {
        Ok(Self::normalized(
            config["os"].as_str().context("image has no platform OS")?,
            config["architecture"]
                .as_str()
                .context("image has no platform architecture")?,
            config["variant"].as_str().filter(|value| !value.is_empty()),
        ))
    }

    /// Checks that the image `name` with this config is for one of the
    /// `wanted` platforms.
    pub fn require(config: &Value, name: &str, wanted: &[Self]) -> Result<()> {
        let actual = ImagePlatform::from_config(config)?;
        if wanted.iter().any(|platform| actual.matches(platform)) {
            return Ok(());
        }
        Err(Self::missing(name, wanted))
    }

    /// The error for an image `name` that has none of the `wanted` platforms.
    pub fn missing<'b>(
        name: &str,
        wanted: impl IntoIterator<Item = &'b ImagePlatform<'b>>,
    ) -> anyhow::Error {
        anyhow::anyhow!(
            "image with reference {name} was found but does not provide the specified platform ({})",
            names(wanted)
        )
    }

    pub fn host() -> Self {
        Self::normalized("linux", host_architecture(), None)
    }

    pub fn normalized(os: &'a str, architecture: &'a str, variant: Option<&'a str>) -> Self {
        let (architecture, variant) = match architecture {
            "x86_64" | "x86-64" => ("amd64", variant),
            "i386" | "i686" | "x86" => ("386", variant),
            "aarch64" => ("arm64", variant),
            "armhf" => ("arm", variant.or(Some("v7"))),
            "armel" => ("arm", variant.or(Some("v6"))),
            _ => (architecture, variant),
        };
        let variant = match (architecture, variant) {
            ("amd64", Some("1" | "v1")) => None,
            ("arm" | "arm64", Some("5")) => Some("v5"),
            ("arm" | "arm64", Some("6")) => Some("v6"),
            ("arm" | "arm64", Some("7")) => Some("v7"),
            ("arm" | "arm64", Some("8")) => Some("v8"),
            ("arm" | "arm64", Some("9")) => Some("v9"),
            _ => variant,
        };
        Self {
            os,
            architecture,
            variant,
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.os == other.os
            && self.architecture == other.architecture
            && self.effective_variant() == other.effective_variant()
    }

    fn effective_variant(&self) -> &str {
        self.variant.unwrap_or(match self.architecture {
            "arm64" => "v8",
            "arm" => "v7",
            _ => "",
        })
    }
}

impl std::fmt::Display for ImagePlatform<'_> {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "{}/{}", self.os, self.architecture)?;
        if let Some(variant) = self.variant {
            write!(output, "/{variant}")?;
        }
        Ok(())
    }
}

/// The platforms, separated by commas.
pub fn names<'a>(platforms: impl IntoIterator<Item = &'a ImagePlatform<'a>>) -> String {
    let names: Vec<_> = platforms.into_iter().map(ToString::to_string).collect();
    names.join(", ")
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.as_bytes()[0].is_ascii_alphanumeric()
        && part.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
        })
}

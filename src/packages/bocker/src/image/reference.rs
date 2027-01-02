use std::borrow::Cow;

use anyhow::{Context, Result, ensure};
use url::Url;

const HUB: &str = "docker.io";

pub struct Reference {
    pub name: String,
    pub registry: String,
    pub repository: String,
    pub selector: String,
}

impl Reference {
    /// The repository as Docker names it in `RepoDigests`: `alpine`,
    /// `user/app` or `host:5000/app`, without tag or digest.
    pub fn repository_name(&self) -> &str {
        self.name
            .strip_suffix(&format!("@{}", self.selector))
            .or_else(|| self.name.strip_suffix(&format!(":{}", self.selector)))
            .unwrap_or(&self.name)
    }

    /// The repository with its registry, such as `docker.io/library/alpine`.
    pub fn canonical_repository(&self) -> String {
        format!("{}/{}", self.registry, self.repository)
    }

    /// The full name, such as `docker.io/library/alpine:3.22`.
    pub fn canonical(&self) -> String {
        let separator = if self.selector.contains(':') {
            '@'
        } else {
            ':'
        };
        format!(
            "{}{separator}{}",
            self.canonical_repository(),
            self.selector
        )
    }

    pub fn parse(input: &str) -> Result<Self> {
        ensure!(
            !(input.len() == 64 && is_hex(input)),
            "image ID is not a repository"
        );
        let (name, pin) = input
            .split_once('@')
            .map_or((input, None), |(name, pin)| (name, Some(pin)));
        let (registry, name) = match name.split_once('/') {
            Some((host, path))
                if host == "localhost"
                    || host.contains(['.', ':'])
                    || host.bytes().any(|byte| byte.is_ascii_uppercase()) =>
            {
                (if host == "index.docker.io" { HUB } else { host }, path)
            }
            _ => (HUB, name),
        };
        registry_url(registry, false)?;
        let (repo, tag) = name
            .rsplit_once(':')
            .filter(|(_, tag)| !tag.contains('/'))
            .unwrap_or((name, "latest"));
        let repository = if registry == HUB && !repo.contains('/') {
            format!("library/{repo}")
        } else {
            repo.to_owned()
        };
        ensure!(
            valid_repository(&repository),
            "invalid image repository {repo:?}"
        );
        ensure!(valid_tag(tag), "invalid image tag");
        let base = if registry == HUB {
            repository
                .strip_prefix("library/")
                .filter(|path| !path.contains('/'))
                .unwrap_or(&repository)
                .to_owned()
        } else {
            format!("{registry}/{repository}")
        };
        let name = if let Some(pin) = pin {
            validate_digest(pin)?;
            format!("{base}@{pin}")
        } else {
            format!("{base}:{tag}")
        };
        Ok(Self {
            name,
            registry: registry.to_owned(),
            repository,
            selector: pin.unwrap_or(tag).to_owned(),
        })
    }
}

pub fn valid_repository(path: &str) -> bool {
    path.len() <= 255 && path.split('/').all(valid_component)
}

pub fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 128
        && !tag.starts_with(['.', '-'])
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn valid_component(component: &str) -> bool {
    let mut bytes = component.as_bytes();
    loop {
        let end = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            .count();
        if end == 0 {
            return false;
        }
        bytes = match &bytes[end..] {
            [] => return true,
            [b'_', b'_', rest @ ..] | [b'_' | b'.', rest @ ..] => rest,
            [b'-', rest @ ..] => {
                let extra_dashes = rest.iter().take_while(|&&byte| byte == b'-').count();
                &rest[extra_dashes..]
            }
            _ => return false,
        };
    }
}

pub fn parse_tag(name: &str) -> Result<String> {
    ensure!(!name.contains('@'), "an image tag cannot contain a digest");
    Ok(Reference::parse(name)?.name)
}

// Archive and store formats from earlier releases may include names the CLI
// would not let users create today. Keep them accessible by their stored key.
pub fn normalized_name(name: &str) -> Cow<'_, str> {
    Reference::parse(name).map_or(Cow::Borrowed(name), |reference| Cow::Owned(reference.name))
}

/// The repository a stored tag or `repository@digest` belongs to, as
/// `RepoDigests` names it.
pub fn repository_name(name: &str) -> String {
    Reference::parse(name).map_or_else(
        |_| name.to_owned(),
        |reference| reference.repository_name().to_owned(),
    )
}

fn is_hex(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn id_prefix(input: &str) -> Option<&str> {
    let hex = input.strip_prefix("sha256:").unwrap_or(input);
    (hex.len() <= 64 && is_hex(hex)).then_some(hex)
}

pub fn is_explicit_id(input: &str) -> bool {
    id_prefix(input).is_some_and(|hex| input.starts_with("sha256:") || hex.len() == 64)
}

pub fn validate_digest(value: &str) -> Result<()> {
    ensure!(
        value
            .strip_prefix("sha256:")
            .is_some_and(|hex| hex.len() == 64 && is_hex(hex)),
        "expected a sha256 digest"
    );
    Ok(())
}

pub fn registry_url(registry: &str, insecure: bool) -> Result<Url> {
    let scheme = if insecure { "http" } else { "https" };
    let base = Url::parse(&format!("{scheme}://{registry}/")).context("invalid registry host")?;
    ensure!(
        base.host().is_some()
            && base.username().is_empty()
            && base.password().is_none()
            && base.path() == "/"
            && base.query().is_none()
            && base.fragment().is_none(),
        "invalid registry host"
    );
    Ok(base)
}

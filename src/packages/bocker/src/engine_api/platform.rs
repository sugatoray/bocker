//! The platforms that a request names, as Docker's clients send them: JSON
//! objects such as `{"os":"linux","architecture":"arm64"}`.

use anyhow::Result;
use serde::Deserialize;

use super::write::bad;
use super::{ApiError, Query};
use crate::image::platform::ImagePlatform;

#[derive(Deserialize)]
struct Platform {
    os: String,
    architecture: String,
    #[serde(default)]
    variant: String,
}

pub(super) struct Platforms(Vec<Platform>);

impl Platforms {
    /// Every value of the parameter `name`.
    pub fn parse(query: &Query, name: &str) -> Result<Self> {
        let values = query.get_all(name).into_iter();
        let parsed = values.filter(|value| !value.is_empty()).map(|value| {
            serde_json::from_str(&value).map_err(|e| bad(format!("failed to parse platform: {e}")))
        });
        Ok(Self(parsed.collect::<Result<_>>()?))
    }

    pub fn list(&self) -> Vec<ImagePlatform<'_>> {
        let platforms = self.0.iter().map(|platform| {
            let variant = Some(platform.variant.as_str()).filter(|variant| !variant.is_empty());
            ImagePlatform::normalized(&platform.os, &platform.architecture, variant)
        });
        platforms.collect()
    }
}

/// The reply for an image that has none of the platforms.
pub(super) fn missing(name: &str, platforms: &[ImagePlatform<'_>]) -> anyhow::Error {
    ApiError::new(404, ImagePlatform::missing(name, platforms).to_string()).into()
}

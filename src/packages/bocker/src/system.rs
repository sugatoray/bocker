//! `bocker version`, `info`, `system df` and `system prune`. The commands need
//! the engine; the text of `info` is in both builds, for the browser interface.

#[cfg(engine)]
mod commands;
mod info;
#[cfg(engine)]
mod prune;
#[cfg(engine)]
mod usage;

#[cfg(engine)]
pub use commands::{FormatOptions, info, version};
pub(crate) use info::{info_text, with_client};
#[cfg(engine)]
pub use prune::{Options as PruneOptions, prune};
#[cfg(engine)]
pub use usage::{Options as UsageOptions, disk_usage};

//! `GET /events`, read from the store's event log (`crate::events`). As in
//! Docker, `since` or `until` replays the history in that window, then new
//! events follow until `until`.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;

use super::read::filters;
use super::{ApiError, Outcome, Query};
use crate::events::{FILTERS, Window, read};

/// Routes `/events`, or None for other paths.
pub(super) fn route(
    method: &str,
    path: &str,
    query: &Query,
    root: &Path,
) -> Option<Result<Outcome>> {
    (method == "GET" && path == "/events").then(|| events(root, query))
}

/// A Docker timestamp: seconds since the epoch, with optional nanoseconds.
pub(crate) fn parse_timestamp(text: &str) -> Option<SystemTime> {
    let (seconds, fraction) = text.split_once('.').unwrap_or((text, ""));
    let seconds: u64 = seconds.parse().ok()?;
    let nanos: u32 = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<9}").get(..9)?.parse().ok()?
    };
    Some(UNIX_EPOCH + Duration::new(seconds, nanos))
}

pub(super) fn timestamp(query: &Query, key: &str) -> Result<Option<SystemTime>> {
    let Some(text) = query.get(key).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    parse_timestamp(text)
        .map(Some)
        .ok_or_else(|| ApiError::new(400, format!("invalid value for \"{key}\": {text:?}")).into())
}

/// `GET /events`
fn events(root: &Path, query: &Query) -> Result<Outcome> {
    let window = Window {
        filters: filters(query, FILTERS)?,
        since: timestamp(query, "since")?,
        until: timestamp(query, "until")?,
    };
    let root = root.to_path_buf();
    Ok(Outcome::Stream {
        content_type: "application/json",
        write: Box::new(move |out| {
            out.flush()?;
            read(&root, &window, |event| {
                let Some(event) = event else {
                    // Fails once the client has gone.
                    out.flush()?;
                    return Ok(());
                };
                serde_json::to_writer(&mut *out, event)?;
                out.write_all(b"\n")?;
                out.flush()?;
                Ok(())
            })
            .map_err(std::io::Error::other)
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dockers_timestamps() {
        let at =
            |text| parse_timestamp(text).map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_nanos());
        assert_eq!(at("12"), Some(12_000_000_000));
        assert_eq!(at("12.5"), Some(12_500_000_000));
        assert_eq!(at("12.000000001"), Some(12_000_000_001));
        assert_eq!(at("soon"), None);
    }
}

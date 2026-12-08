//! Validation and aggregation for the anonymous log endpoint.
//!
//! The browser sends `POST /api/events` with a JSON array of at most [`MAX_EVENTS`]
//! `{src, dst, ok}` items (at most [`MAX_BODY_BYTES`]). [`parse_events`] accepts that
//! shape and nothing else, [`aggregate`] folds it into one [`Counter`] per format pair, and
//! the Worker writes each counter with [`UPSERT_SQL`] (bound parameters only) in a single
//! D1 batch. Nothing but the two format names and the outcome is ever kept: no IP, user
//! agent, file name or size reaches this crate.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};

/// Largest accepted request body, in bytes.
pub const MAX_BODY_BYTES: usize = 8192;

/// Largest accepted number of events in one request.
pub const MAX_EVENTS: usize = 50;

/// The format allow-list: `image_forge_core::Format::ALL` mapped through `name()`, in the
/// same order. Kept here (and checked against core by a test) so the Worker does not link
/// the image codecs.
pub const FORMATS: [&str; 12] = [
    "jpeg", "png", "webp", "avif", "gif", "bmp", "ico", "tiff", "tga", "qoi", "pnm", "svg",
];

/// Adds one counter to today's row for a pair. `?1` src, `?2` dst, `?3` ok, `?4` failed.
pub const UPSERT_SQL: &str = "INSERT INTO daily_stats (day, src, dst, ok, failed) VALUES (date('now'), ?1, ?2, ?3, ?4) ON CONFLICT (day, src, dst) DO UPDATE SET ok = ok + excluded.ok, failed = failed + excluded.failed";

/// Deletes rows older than seven days (run by the daily cron trigger).
pub const CLEANUP_SQL: &str = "DELETE FROM daily_stats WHERE day < date('now', '-7 days')";

/// One conversion outcome as sent by the browser. After [`parse_events`], `src` and `dst`
/// are canonical names from [`FORMATS`].
///
/// Strict shape: a JSON object with exactly the keys `src` (string), `dst` (string) and
/// `ok` (boolean). Unknown, missing or duplicate keys, wrong value types and the array
/// form `["png","webp",true]` (which serde's derived impl would accept) are all refused,
/// hence the hand-written `Deserialize` below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub src: String,
    pub dst: String,
    pub ok: bool,
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum Field {
    Src,
    Dst,
    Ok,
}

struct EventVisitor;

impl<'de> Visitor<'de> for EventVisitor {
    type Value = Event;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an object with exactly the keys src, dst and ok")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Event, A::Error> {
        let (mut src, mut dst, mut ok) = (None, None, None);
        while let Some(key) = map.next_key::<Field>()? {
            match key {
                Field::Src if src.is_none() => src = Some(map.next_value::<String>()?),
                Field::Dst if dst.is_none() => dst = Some(map.next_value::<String>()?),
                Field::Ok if ok.is_none() => ok = Some(map.next_value::<bool>()?),
                Field::Src => return Err(de::Error::duplicate_field("src")),
                Field::Dst => return Err(de::Error::duplicate_field("dst")),
                Field::Ok => return Err(de::Error::duplicate_field("ok")),
            }
        }
        Ok(Event {
            src: src.ok_or_else(|| de::Error::missing_field("src"))?,
            dst: dst.ok_or_else(|| de::Error::missing_field("dst"))?,
            ok: ok.ok_or_else(|| de::Error::missing_field("ok"))?,
        })
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(EventVisitor)
    }
}

/// Per-day increments for one `(src, dst)` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    pub src: &'static str,
    pub dst: &'static str,
    pub ok: u32,
    pub failed: u32,
}

/// Why a request body was refused. The messages are fixed and carry no input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StatsError {
    #[error("body too large")]
    TooLarge,
    #[error("malformed event batch")]
    BadJson,
    #[error("too many events")]
    TooMany,
    #[error("unknown format")]
    UnknownFormat,
}

/// Canonical allow-list name for `name` (ASCII case-insensitive; `jpg` -> `jpeg`,
/// `tif` -> `tiff`), or `None`. Same rules as `image_forge_core::Format::from_name`.
pub fn normalise_format(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("jpg") {
        Some("jpeg")
    } else if name.eq_ignore_ascii_case("tif") {
        Some("tiff")
    } else {
        FORMATS
            .iter()
            .copied()
            .find(|f| f.eq_ignore_ascii_case(name))
    }
}

/// Validates a request body. It is parsed as JSON whatever the request's Content-Type
/// (the browser sends `text/plain` via `sendBeacon`).
///
/// Order of checks: size ([`StatsError::TooLarge`]), UTF-8 and shape
/// ([`StatsError::BadJson`]), count ([`StatsError::TooMany`]), then names
/// ([`StatsError::UnknownFormat`]; one bad item refuses the whole batch). An empty array
/// is valid and yields no events. Duplicate keys are refused by serde's derived
/// deserializer (`duplicate field`), which surfaces as `BadJson`.
pub fn parse_events(body: &[u8]) -> Result<Vec<Event>, StatsError> {
    if body.len() > MAX_BODY_BYTES {
        return Err(StatsError::TooLarge);
    }
    let text = std::str::from_utf8(body).map_err(|_| StatsError::BadJson)?;
    let mut events: Vec<Event> = serde_json::from_str(text).map_err(|_| StatsError::BadJson)?;
    if events.len() > MAX_EVENTS {
        return Err(StatsError::TooMany);
    }
    for event in &mut events {
        let src = normalise_format(&event.src).ok_or(StatsError::UnknownFormat)?;
        let dst = normalise_format(&event.dst).ok_or(StatsError::UnknownFormat)?;
        event.src = src.to_owned();
        event.dst = dst.to_owned();
    }
    Ok(events)
}

/// Folds events into one counter per `(src, dst)`, sorted by `src` then `dst`. Counts
/// saturate at `u32::MAX`. Events whose names are not on the allow-list (possible only for
/// hand-built events; [`parse_events`] never returns them) are skipped.
pub fn aggregate(events: &[Event]) -> Vec<Counter> {
    let mut pairs: BTreeMap<(&'static str, &'static str), (u32, u32)> = BTreeMap::new();
    for event in events {
        let (Some(src), Some(dst)) = (normalise_format(&event.src), normalise_format(&event.dst))
        else {
            continue;
        };
        let (ok, failed) = pairs.entry((src, dst)).or_insert((0, 0));
        if event.ok {
            *ok = ok.saturating_add(1);
        } else {
            *failed = failed.saturating_add(1);
        }
    }
    pairs
        .into_iter()
        .map(|((src, dst), (ok, failed))| Counter {
            src,
            dst,
            ok,
            failed,
        })
        .collect()
}

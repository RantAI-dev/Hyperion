//! One wire format for instants: RFC 3339 in UTC with exactly three fractional digits, as
//! `docs/conventions.md` requires (`2026-11-11T08:30:00.000Z`). Every serialised `…At` field uses
//! these functions, so a row type and a view cannot disagree.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serializer;

/// Serialises an instant with milliseconds and `Z`.
///
/// # Errors
/// Whatever the serializer reports.
pub fn serialize<S: Serializer>(at: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// The same for a nullable column: `null` stays `null`.
///
/// # Errors
/// Whatever the serializer reports.
pub fn serialize_option<S: Serializer>(
    at: &Option<DateTime<Utc>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match at {
        Some(at) => serialize(at, serializer),
        None => serializer.serialize_none(),
    }
}

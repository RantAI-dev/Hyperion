//! Keyset pagination shared by every list: newest first, `id` as the tie-break, an opaque cursor.
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::DbError;

/// Default page size when the caller passes no limit.
pub const DEFAULT_LIMIT: u32 = 50;
/// The largest page a list will return.
pub const MAX_LIMIT: u32 = 200;

/// A page of rows and the cursor for the next one, `null` on the last page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub data: Vec<T>,
    pub next_cursor: Option<String>,
}

/// Where the last page ended: the `(created_at, id)` of its last row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub created_at: DateTime<Utc>,
    pub id: Uuid,
}

impl Cursor {
    /// Opaque to clients: hex of the JSON `[createdAt, id]`.
    #[must_use]
    pub fn encode(self) -> String {
        let parts = [
            // Microseconds: the stored precision of `timestamptz`. A millisecond cursor rounds
            // down and then skips every row that shares that millisecond.
            self.created_at.to_rfc3339_opts(SecondsFormat::Micros, true),
            self.id.to_string(),
        ];
        // Serializing two strings cannot fail.
        let json = serde_json::to_vec(&parts).unwrap_or_default();
        hex::encode(json)
    }

    /// Decodes a cursor, or `InvalidCursor` for anything this crate did not produce.
    ///
    /// # Errors
    /// `DbError::InvalidCursor` when the value is not hex, not the expected JSON, or names an
    /// instant or id that does not parse.
    pub fn decode(raw: &str) -> Result<Self, DbError> {
        let bytes = hex::decode(raw).map_err(|_| DbError::InvalidCursor)?;
        let parts: Vec<String> =
            serde_json::from_slice(&bytes).map_err(|_| DbError::InvalidCursor)?;
        let mut parts = parts.into_iter();
        let created_at = parts.next().ok_or(DbError::InvalidCursor)?;
        let id = parts.next().ok_or(DbError::InvalidCursor)?;
        if parts.next().is_some() {
            return Err(DbError::InvalidCursor);
        }
        Ok(Self {
            created_at: DateTime::parse_from_rfc3339(&created_at)
                .map_err(|_| DbError::InvalidCursor)?
                .with_timezone(&Utc),
            id: Uuid::parse_str(&id).map_err(|_| DbError::InvalidCursor)?,
        })
    }
}

/// A validated list request: a limit within bounds and a decoded cursor.
#[derive(Debug, Clone)]
pub struct PageRequest {
    pub limit: u32,
    pub cursor: Option<Cursor>,
}

impl PageRequest {
    /// Keeps `limit` within `1..=MAX_LIMIT` (default [`DEFAULT_LIMIT`]) and decodes the cursor. A
    /// limit of zero or less is `InvalidLimit`: clamping it would answer a different question
    /// silently.
    ///
    /// # Errors
    /// `DbError::InvalidLimit` when `limit` is zero or negative; `DbError::InvalidCursor` when
    /// `cursor` is malformed.
    pub fn clamped(limit: Option<i64>, cursor: Option<String>) -> Result<Self, DbError> {
        let limit = match limit {
            None => DEFAULT_LIMIT,
            Some(value) if value < 1 => return Err(DbError::InvalidLimit),
            Some(value) => u32::try_from(value).map_or(MAX_LIMIT, |limit| limit.min(MAX_LIMIT)),
        };
        Ok(Self {
            limit,
            cursor: cursor.map(|raw| Cursor::decode(&raw)).transpose()?,
        })
    }

    /// How many rows to ask the database for: one more than the page, to know whether one follows.
    #[must_use]
    pub fn fetch_limit(&self) -> i64 {
        i64::from(self.limit) + 1
    }

    /// The `(created_at, id)` the next query continues after.
    #[must_use]
    pub fn after(&self) -> (Option<DateTime<Utc>>, Option<Uuid>) {
        self.cursor.map_or((None, None), |cursor| {
            (Some(cursor.created_at), Some(cursor.id))
        })
    }
}

/// Builds a page from up to `limit + 1` rows fetched newest first.
#[must_use]
pub fn build<T>(
    mut rows: Vec<T>,
    request: &PageRequest,
    cursor_of: impl Fn(&T) -> Cursor,
) -> Page<T> {
    let has_more = rows.len() > request.limit as usize;
    if has_more {
        rows.truncate(request.limit as usize);
    }
    let next_cursor = if has_more {
        rows.last().map(|row| cursor_of(row).encode())
    } else {
        None
    };
    Page {
        data: rows,
        next_cursor,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;

    #[test]
    fn limit_defaults_and_clamps() {
        assert_eq!(
            PageRequest::clamped(None, None).unwrap().limit,
            DEFAULT_LIMIT
        );
        assert_eq!(PageRequest::clamped(Some(10), None).unwrap().limit, 10);
        assert_eq!(
            PageRequest::clamped(Some(999), None).unwrap().limit,
            MAX_LIMIT
        );
        assert!(matches!(
            PageRequest::clamped(Some(-1), None),
            Err(DbError::InvalidLimit)
        ));
        assert!(matches!(
            PageRequest::clamped(Some(0), None),
            Err(DbError::InvalidLimit)
        ));
    }

    #[test]
    fn cursor_round_trips() {
        let cursor = Cursor {
            created_at: "2026-11-11T08:30:00.123Z".parse().unwrap(),
            id: Uuid::now_v7(),
        };
        assert_eq!(Cursor::decode(&cursor.encode()).unwrap(), cursor);
    }

    #[test]
    fn malformed_cursor_is_rejected() {
        for raw in [
            "",
            "zz",
            "6e6f742d6a736f6e",
            "5b5d",
            "5b2231222c2232222c2233225d",
        ] {
            assert!(matches!(Cursor::decode(raw), Err(DbError::InvalidCursor)));
        }
    }

    #[test]
    fn pages_stop_at_the_limit_and_offer_a_cursor() {
        let request = PageRequest::clamped(Some(2), None).unwrap();
        let rows: Vec<u32> = (0..3).collect();
        let page = build(rows, &request, |_| Cursor {
            created_at: Utc::now(),
            id: Uuid::now_v7(),
        });
        assert_eq!(page.data.len(), 2);
        assert!(page.next_cursor.is_some());

        let last = build(vec![1u32, 2], &request, |_| Cursor {
            created_at: Utc::now(),
            id: Uuid::now_v7(),
        });
        assert!(last.next_cursor.is_none());
    }
}

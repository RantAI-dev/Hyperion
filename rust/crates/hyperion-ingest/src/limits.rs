//! The caps a request is held to, so one producer cannot exhaust memory or the database.

/// Defaults are the ones the API uses unless `HYPERION_` configuration lowers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Spans accepted per request; the rest are rejected with
    /// [`RejectReason::TooManySpans`](crate::RejectReason::TooManySpans).
    pub max_spans: usize,
    /// Bytes kept from prompt, completion, span name and status message text.
    pub max_text_bytes: usize,
    /// Bytes kept from one attribute value (and, recursively, one string inside it).
    pub max_attribute_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_spans: 10_000,
            max_text_bytes: 65_536,
            max_attribute_bytes: 8_192,
        }
    }
}

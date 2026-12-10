//! What a caller may send, and the reasons a span is dropped.

use thiserror::Error;

/// A body that is not an OTLP trace export at all. One variant per encoding, so the API can
/// answer `400` without looking at a parser's text.
#[derive(Debug, Error)]
pub enum IngestError {
    #[error("the body is not a valid protobuf trace export")]
    Protobuf(#[source] prost::DecodeError),
    #[error("the body is not a valid OTLP JSON trace export")]
    Json(#[source] serde_json::Error),
    /// The body is bigger than [`Limits::max_body_bytes`](crate::Limits::max_body_bytes), measured
    /// after decompression.
    #[error("the body is larger than the ingest limit")]
    BodyTooLarge,
    /// The body parsed but contained no resource spans, so there is nothing to store.
    #[error("the body contains no resource spans")]
    Empty,
}

/// Why one span was dropped while the rest of the request was kept. Wire value is lower
/// `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    /// The trace id is not 16 bytes, or is all zeroes.
    InvalidTraceId,
    /// The span id is not 8 bytes, or is all zeroes.
    InvalidSpanId,
    /// The parent span id is present but is not 8 bytes, or is all zeroes. Only an empty parent
    /// marks a root, so a malformed one is rejected rather than promoted to root.
    InvalidParentSpanId,
    /// The span ended before it started.
    EndBeforeStart,
    /// The start or end unix-nanosecond timestamp was zero, which OTLP uses for "unset".
    MissingTimestamp,
    /// A unix-nanosecond timestamp outside the range a date can represent.
    InvalidTime,
    /// The request carried more spans than [`Limits::max_spans`](crate::Limits::max_spans).
    TooManySpans,
    /// Another valid span in the same request already used this `(traceId, spanId)`; the first
    /// valid one is kept.
    Duplicate,
}

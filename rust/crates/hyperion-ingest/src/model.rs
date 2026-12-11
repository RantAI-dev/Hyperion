//! The rows `spans` and `traces` hold, as far as this crate fills them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::RejectReason;
use crate::time::{option_rfc3339_millis, rfc3339_millis};

/// How the body was encoded. `POST /otlp/v1/traces` accepts both, selected by content type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// `application/x-protobuf`: `opentelemetry-proto` messages.
    Protobuf,
    /// `application/json`: the OTLP/JSON mapping, with hex strings for ids.
    Json,
}

/// The span kind column's vocabulary; an unknown OTLP kind becomes [`SpanKind::Internal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Internal,
    Server,
    Client,
    Producer,
    Consumer,
}

impl SpanKind {
    /// The `snake_case` name, which is also the database value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Server => "server",
            Self::Client => "client",
            Self::Producer => "producer",
            Self::Consumer => "consumer",
        }
    }
}

/// The status column's vocabulary; a missing OTLP status is [`SpanStatus::Unset`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanStatus {
    #[default]
    Unset,
    Ok,
    Error,
}

impl SpanStatus {
    /// The `snake_case` name, which is also the database value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unset => "unset",
            Self::Ok => "ok",
            Self::Error => "error",
        }
    }
}

/// One row of `spans`. Every field maps a column; `attributes` and `events` are JSON columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanRow {
    /// W3C trace id, 32 lowercase hex characters.
    pub trace_id: String,
    /// W3C span id, 16 lowercase hex characters.
    pub span_id: String,
    /// The parent's span id, when the producer sent a valid one.
    #[serde(default)]
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: SpanKind,
    /// `chat`, `text_completion`, `embeddings`, `execute_tool`, `invoke_agent`, `retrieval` or
    /// `other`, from `gen_ai.operation.name` or a vendor's equivalent.
    #[serde(default)]
    pub operation: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    /// The prompt this call used, from `hyperion.prompt.key`; `None` when the producer sent none.
    #[serde(default)]
    pub prompt_key: Option<String>,
    /// The prompt version this call used; `None` when absent or not a positive integer.
    #[serde(default)]
    pub prompt_version: Option<i32>,
    pub status: SpanStatus,
    #[serde(default)]
    pub status_message: Option<String>,
    /// Prompt text, when the producer sent it.
    #[serde(default)]
    pub input: Option<String>,
    /// Completion text, when the producer sent it.
    #[serde(default)]
    pub output: Option<String>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// `None` when the model has no price: the call is counted, its cost is unknown.
    pub cost_micro_usd: Option<i64>,
    /// The attributes no column holds, with the resource's attributes under `"resource"`.
    pub attributes: serde_json::Value,
    /// `[{ name, time, attributes }]`, one entry per OTLP event.
    pub events: serde_json::Value,
    #[serde(with = "rfc3339_millis")]
    pub started_at: DateTime<Utc>,
    #[serde(default, with = "option_rfc3339_millis")]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
}

/// The change one request makes to a `traces` row.
///
/// The spans of one trace arrive across several requests, so a delta is never the whole trace.
/// Deltas are **not idempotent**: a retried request would store its spans twice. The API must
/// upsert every span by `(traceId, spanId)`, then recompute the trace's totals from the stored
/// spans with [`trace_totals`](crate::trace_totals), never by adding deltas together.
///
/// A delta merges into the stored row by:
///
/// - keeping the **earliest** `startedAt` and the **latest** `endedAt`;
/// - **OR-ing** `hasError`;
/// - setting `name` and `model` **only from a delta with `hasRootSpan`**;
/// - treating `input`/`output` as explicit when the delta has no `*DerivedAt` time (a root's text)
///   and letting them replace anything; a derived input replaces the stored one only when its
///   candidate started earlier, and a derived output only when its candidate ended later. An
///   explicit value is final.
///
/// A delta without a root still carries `input`/`output` when a model call or agent span can
/// describe the turn: the latest user message of the earliest such span for input, and the final
/// assistant text of the latest-ending one for output.
///
/// `hasRootSpan` is true only when the request contains a span whose `parentSpanId` is empty. A
/// span whose parent is merely absent from this request is not a root: the parent may arrive in a
/// later request, and treating the child as the root would overwrite the real root's text.
///
/// `sessionId`, `externalUserId`, `targetKey`, `targetVersion`, `environment`, `tags` and `runId`
/// are trace context, not root text. They are taken from the delta's topmost span and then from
/// any span that has them, so a child-only request can still contribute them. They are also never
/// cleared by a delta that could not see them.
///
/// `tokensInput`, `tokensOutput` and `costMicroUsd` use the **leaf-most usage** rule: a span that
/// carries usage is counted only when no descendant in the same request also carries usage. That
/// stops a parent span that mirrors its children from being counted twice. Across requests the
/// same rule must be applied to all stored spans, which is what
/// [`trace_totals`](crate::trace_totals) does; the delta's totals are only a view of this request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceDelta {
    pub trace_id: String,
    /// True only when this request contained a span with an empty `parentSpanId`.
    pub has_root_span: bool,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub input: Option<String>,
    /// When `input` was derived, the candidate span's start. `None` with an `input` means the text
    /// is explicit (a root's `hyperion.input` or readable root text).
    #[serde(default, with = "option_rfc3339_millis")]
    pub input_derived_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub output: Option<String>,
    /// When `output` was derived, the candidate span's end. `None` with an `output` means the text
    /// is explicit.
    #[serde(default, with = "option_rfc3339_millis")]
    pub output_derived_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub external_user_id: Option<String>,
    #[serde(default)]
    pub target_key: Option<String>,
    #[serde(default)]
    pub target_version: Option<i32>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub run_id: Option<uuid::Uuid>,
    pub has_error: bool,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// Sum of the priced spans; `None` when none could be priced.
    pub cost_micro_usd: Option<i64>,
    pub span_count: u32,
    #[serde(with = "rfc3339_millis")]
    pub started_at: DateTime<Utc>,
    #[serde(default, with = "option_rfc3339_millis")]
    pub ended_at: Option<DateTime<Utc>>,
}

/// Everything one request produced: the rows to write, one delta per trace, and what was dropped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub spans: Vec<SpanRow>,
    pub traces: Vec<TraceDelta>,
    pub rejected: Vec<Rejection>,
}

/// A span that was dropped, and why. `traceId` and `spanId` are the hex strings the producer sent
/// when they are non-empty, so an operator can find the producer that sends them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rejection {
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub span_id: Option<String>,
    pub reason: RejectReason,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used, reason = "tests")]

    use chrono::DateTime;
    use serde_json::json;

    use super::*;

    #[test]
    fn kind_names_match_the_column_check() {
        for (kind, name) in [
            (SpanKind::Internal, "internal"),
            (SpanKind::Server, "server"),
            (SpanKind::Client, "client"),
            (SpanKind::Producer, "producer"),
            (SpanKind::Consumer, "consumer"),
        ] {
            assert_eq!(kind.as_str(), name);
        }
    }

    #[test]
    fn status_names_match_the_column_check() {
        for (status, name) in [
            (SpanStatus::Unset, "unset"),
            (SpanStatus::Ok, "ok"),
            (SpanStatus::Error, "error"),
        ] {
            assert_eq!(status.as_str(), name);
        }
        assert_eq!(SpanStatus::default(), SpanStatus::Unset);
    }

    #[test]
    fn an_empty_batch_serialises_with_camel_case_fields() {
        let json = serde_json::to_value(Batch::default()).unwrap();
        assert_eq!(json, json!({"spans": [], "traces": [], "rejected": []}));
    }

    #[test]
    fn a_delta_serialises_camel_case_and_millisecond_instants() {
        let delta = TraceDelta {
            trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".to_owned(),
            has_root_span: true,
            name: Some("chat".to_owned()),
            input: None,
            input_derived_at: None,
            output: None,
            output_derived_at: None,
            model: None,
            session_id: Some("sess".to_owned()),
            external_user_id: None,
            target_key: None,
            target_version: Some(2),
            environment: None,
            tags: vec!["a".to_owned()],
            run_id: None,
            has_error: false,
            tokens_input: 1,
            tokens_output: 2,
            cost_micro_usd: Some(3),
            span_count: 4,
            started_at: DateTime::<Utc>::UNIX_EPOCH,
            ended_at: None,
        };
        let json = serde_json::to_value(&delta).unwrap();
        assert_eq!(json["traceId"], json!("4bf92f3577b34da6a3ce929d0e0e4736"));
        assert_eq!(json["hasRootSpan"], json!(true));
        assert_eq!(json["tokensInput"], json!(1));
        assert_eq!(json["spanCount"], json!(4));
        assert_eq!(json["startedAt"], json!("1970-01-01T00:00:00.000Z"));
        assert_eq!(json["endedAt"], serde_json::Value::Null);
        assert!(json.get("trace_id").is_none());
    }

    #[test]
    fn a_rejection_serialises_the_reason_as_snake_case() {
        let rejection = Rejection {
            trace_id: Some("aa".to_owned()),
            span_id: None,
            reason: crate::RejectReason::EndBeforeStart,
        };
        let json = serde_json::to_value(&rejection).unwrap();
        assert_eq!(json["reason"], json!("end_before_start"));
        assert_eq!(json["traceId"], json!("aa"));
    }
}

//! Production traces ingested over OTLP, and the spans below them.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// W3C trace id, 32 lowercase hex characters. Scores point at this, not at the row id.
    pub trace_id: String,
    pub session_id: Option<String>,
    pub external_user_id: Option<String>,
    pub name: String,
    pub target_key: Option<String>,
    pub target_version: Option<i32>,
    pub environment: Option<String>,
    pub status: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub model: Option<String>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// Sum of the priced spans; `None` when none could be priced.
    pub cost_micro_usd: Option<i64>,
    /// True when a span carried tokens but no price, so the sum is a lower bound.
    pub is_cost_partial: bool,
    pub span_count: i32,
    pub tags: Vec<String>,
    pub metadata: Value,
    /// Set when the traffic came from an eval run; SLOs look at production traffic only.
    pub run_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub operation: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    /// The prompt a call used, when the producer named it with `hyperion.prompt.key`.
    pub prompt_key: Option<String>,
    /// The prompt version a call used, when the producer named it.
    pub prompt_version: Option<i32>,
    pub status: String,
    pub status_message: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// `None` when the span's model has no price row.
    pub cost_micro_usd: Option<i64>,
    pub attributes: Value,
    pub events: Value,
    #[serde(serialize_with = "crate::time::serialize")]
    pub started_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Feedback {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub trace_id: String,
    pub value: i16,
    pub comment: Option<String>,
    pub external_user_id: Option<String>,
    pub case_id: Option<Uuid>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// One session of production traffic: the traces that share a `sessionId`.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSession {
    pub session_id: String,
    pub trace_count: i64,
    #[serde(serialize_with = "crate::time::serialize")]
    pub first_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub last_at: DateTime<Utc>,
    pub external_user_id: Option<String>,
    /// Session-level online scores; both are `None` when the session has none.
    pub score_count: Option<i64>,
    pub score_passed: Option<i64>,
}

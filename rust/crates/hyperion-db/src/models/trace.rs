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
    pub cost_micro_usd: i64,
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

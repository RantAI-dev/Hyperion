//! Monitors (SLOs, alerts), webhooks and the judge configuration the worker reads.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Judge {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub provider: String,
    pub model: String,
    /// `{ baseUrl?, apiKeySecret?, temperature?, languages? }`; the secret is a name, never a value.
    pub config: Value,
    pub is_default: bool,
    /// `{ n, accuracy, cohenKappa, pearson, computedAt }` when calibration has run.
    pub agreement: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalibrationItem {
    pub id: Uuid,
    pub org_id: Uuid,
    pub judge_id: Uuid,
    pub assertion: Value,
    pub input: String,
    pub output: String,
    pub context: Value,
    pub expected: Option<String>,
    pub human_value: f64,
    pub judge_value: Option<f64>,
    pub judge_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineEvaluator {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub assertion: Value,
    /// Share of matching traces to score, `0.0..=1.0`.
    pub sample_rate: f64,
    /// `{ targetKey?, environment?, tags? }`.
    pub filter: Value,
    pub judge_id: Option<Uuid>,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slo {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Option<Uuid>,
    pub name: String,
    /// `pass_rate`, `online_metric:<metric>`, `error_rate`, `latency_p95_ms`,
    /// `cost_per_trace_micro_usd`, `negative_feedback_rate`, `online_pass_rate`.
    pub indicator: String,
    pub comparator: String,
    pub objective: f64,
    pub window_minutes: i32,
    pub is_enabled: bool,
    pub state: String,
    pub last_value: Option<f64>,
    pub last_evaluated_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub slo_id: Uuid,
    pub state: String,
    pub value: Option<f64>,
    pub fired_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub url: String,
    /// AES-256-GCM `nonce || ciphertext`; never leaves the server.
    #[serde(skip_serializing)]
    pub secret_ciphertext: Vec<u8>,
    pub event_types: Vec<String>,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    pub id: Uuid,
    pub org_id: Uuid,
    pub webhook_id: Uuid,
    pub event_id: Uuid,
    pub event_type: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub response_status: Option<i32>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// How long the last attempt took, in milliseconds.
    pub latency_ms: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

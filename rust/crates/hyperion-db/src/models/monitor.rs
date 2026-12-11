//! Rows of the monitoring tables: service-level objectives, their alerts, webhooks, alert channels,
//! and the online evaluator configuration the worker reads. Judges and calibration items are
//! library rows.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slo {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Option<Uuid>,
    pub name: String,
    /// `error_rate`, `negative_feedback_rate`, `latency_p95_ms`, `cost_per_trace_micro_usd`,
    /// `online_pass_rate`, or `online_metric:<metric>`.
    pub indicator: String,
    pub comparator: String,
    pub objective: f64,
    pub window_minutes: i32,
    pub is_enabled: bool,
    pub state: String,
    pub last_value: Option<f64>,
    /// True when `last_value` is a lower bound: the cost mean counts priced traces only.
    pub is_value_partial: bool,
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
    /// True when `value` is a lower bound: the cost mean counts priced traces only.
    pub is_value_partial: bool,
    pub fired_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// An alert with the SLO name it belongs to, for the list clients show.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertWithSlo {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub slo_id: Uuid,
    pub state: String,
    pub value: Option<f64>,
    /// True when `value` is a lower bound: the cost mean counts priced traces only.
    pub is_value_partial: bool,
    pub fired_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub slo_name: String,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub url: String,
    /// AES-256-GCM `nonce || ciphertext`; never leaves the server, so it is never serialized.
    #[serde(skip_serializing)]
    pub secret_ciphertext: Vec<u8>,
    pub event_types: Vec<String>,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A project's Slack incoming webhook or PagerDuty routing key. The destination never leaves the
/// server; `hint` is what the API shows instead.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertChannel {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// `slack` or `pagerduty`.
    pub kind: String,
    pub name: String,
    /// AES-256-GCM `nonce || ciphertext`; never serialized.
    #[serde(skip_serializing)]
    pub target_ciphertext: Vec<u8>,
    /// Host and last four characters (Slack), or the last four (PagerDuty).
    pub hint: String,
    /// `us` or `eu` for a PagerDuty channel; `None` for Slack.
    pub region: Option<String>,
    pub event_types: Vec<String>,
    pub is_enabled: bool,
    pub last_delivery_at: Option<DateTime<Utc>>,
    /// `succeeded` or `failed`; `None` before the first attempt.
    pub last_delivery_status: Option<String>,
    /// Fixed text describing the last failure, never the provider's body.
    pub last_error: Option<String>,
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
    /// `trace` scores each sampled trace; `session` scores the conversation once it is idle.
    pub scope: String,
    /// Minutes without a new trace before a session evaluator runs; ignored for `trace`.
    pub session_idle_minutes: i32,
    pub judge_id: Option<Uuid>,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

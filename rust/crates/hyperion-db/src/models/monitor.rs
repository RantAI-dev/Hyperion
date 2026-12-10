//! Online evaluators and webhooks: what scores production traffic and where events are delivered.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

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
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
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
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

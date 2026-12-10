//! Rows of the `guard_policies` table: the checks a host product runs inline on a user message or an
//! agent answer.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardPolicy {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// Lower kebab-case, unique per project.
    pub key: String,
    pub name: String,
    /// `input` before the agent runs, `output` before its answer reaches the user.
    pub stage: String,
    /// An array of rule assertion objects.
    pub checks: Value,
    /// PII kinds redacted from the returned text; empty means none.
    pub redact_kinds: Vec<String>,
    /// `block` or `flag`.
    pub on_fail: String,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

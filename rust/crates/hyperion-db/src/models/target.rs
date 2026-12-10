//! Targets under test and their published versions.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub config: Value,
    pub is_redteam_allowed: bool,
    pub is_archived: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetVersion {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Uuid,
    pub version: i32,
    pub label: String,
    pub model: Option<String>,
    pub prompt_revisions: Value,
    pub tool_set: Value,
    pub kb_snapshot_hash: Option<String>,
    pub change_kinds: Vec<String>,
    pub config_override: Value,
    pub metadata: Value,
    #[serde(serialize_with = "crate::time::serialize")]
    pub published_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

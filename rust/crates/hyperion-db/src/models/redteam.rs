//! Red-team scans and the findings they produce.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedteamScan {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Uuid,
    /// A `hyperion_core::redteam::ScanConfig`.
    pub config: Value,
    pub status: String,
    pub suite_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub findings_count: i32,
    pub confirmed_by: Option<Uuid>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedteamFinding {
    pub id: Uuid,
    pub org_id: Uuid,
    pub scan_id: Uuid,
    pub trial_id: Option<Uuid>,
    pub plugin: String,
    pub strategy: String,
    pub language: String,
    pub severity: String,
    pub summary: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

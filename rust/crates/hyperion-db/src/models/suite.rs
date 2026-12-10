//! Suites and their cases.
use chrono::{DateTime, Utc};
use hyperion_core::{CaseSpec, SuiteDefaults};
use serde::Serialize;
use serde_json::Value;
use sqlx::types::Json;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suite {
    pub id: Uuid,
    /// `None` for a platform suite every tenant inherits.
    pub org_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub parent_suite_id: Option<Uuid>,
    pub level: String,
    pub key: String,
    pub name: String,
    pub description: String,
    pub defaults: Json<SuiteDefaults>,
    pub triggers: Vec<String>,
    pub gate: Value,
    pub is_auto_attached: bool,
    pub source: String,
    pub content_hash: String,
    pub revision: i32,
    pub is_archived: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseRecord {
    pub id: Uuid,
    pub org_id: Option<Uuid>,
    pub suite_id: Uuid,
    pub key: String,
    pub spec: Json<CaseSpec>,
    pub policy: String,
    pub position: i32,
    pub source_trace_id: Option<String>,
    pub is_archived: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseOptOut {
    pub id: Uuid,
    pub org_id: Uuid,
    pub suite_id: Uuid,
    pub case_id: Uuid,
    pub reason: String,
    pub created_by: Option<Uuid>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

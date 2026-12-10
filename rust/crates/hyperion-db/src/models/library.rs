//! Rows of the library tables: datasets and their items, prompts and their versions, judges and
//! their calibration items, and the annotation queues reviewers work through.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetItem {
    pub id: Uuid,
    pub org_id: Uuid,
    pub dataset_id: Uuid,
    pub input: Value,
    pub expected: Option<String>,
    pub context: Value,
    pub metadata: Value,
    pub source_trace_id: Option<String>,
    pub version_added: i32,
    pub version_removed: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptVersion {
    pub id: Uuid,
    pub org_id: Uuid,
    pub prompt_id: Uuid,
    pub version: i32,
    pub template: Value,
    pub variables: Vec<String>,
    pub config: Value,
    pub commit_message: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLabel {
    pub id: Uuid,
    pub org_id: Uuid,
    pub prompt_id: Uuid,
    pub label: String,
    pub prompt_version_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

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
    pub config: Value,
    pub is_default: bool,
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
pub struct AnnotationQueue {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub description: String,
    pub rubric: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationItem {
    pub id: Uuid,
    pub org_id: Uuid,
    pub queue_id: Uuid,
    pub trace_id: Option<String>,
    pub trial_id: Option<Uuid>,
    pub status: String,
    pub assigned_to: Option<Uuid>,
    pub origin: Value,
    pub claim_expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A claimed item with the trace or trial it points at, as the reviewer sees it.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationItemDetail {
    pub id: Uuid,
    pub org_id: Uuid,
    pub queue_id: Uuid,
    pub trace_id: Option<String>,
    pub trial_id: Option<Uuid>,
    pub status: String,
    pub assigned_to: Option<Uuid>,
    pub origin: Value,
    pub claim_expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub expected: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationLabel {
    pub id: Uuid,
    pub org_id: Uuid,
    pub item_id: Uuid,
    pub user_id: Uuid,
    pub values: Value,
    pub comment: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

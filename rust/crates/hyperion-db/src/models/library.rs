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

/// One move of a prompt label, in the order the moves happened.
///
/// `version` is `None` for a deletion; `previous_version` is `None` when the label was new.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLabelEvent {
    pub id: Uuid,
    pub org_id: Uuid,
    pub prompt_id: Uuid,
    pub label: String,
    pub version: Option<i32>,
    pub previous_version: Option<i32>,
    /// `user` or `api_key`.
    pub actor_kind: String,
    pub actor_id: Uuid,
    /// The name at the time of the move; the actor may be renamed or deleted later.
    pub actor_name: String,
    #[serde(serialize_with = "crate::time::serialize")]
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
    /// Where the item came from when it was copied from a judge template; all four template
    /// fields are set together or, for hand-made items, all null.
    pub template_key: Option<String>,
    pub template_version: Option<i32>,
    pub language: Option<String>,
    pub ordinal: Option<i32>,
    /// The tool calls the item carries, in `TargetOutput.tool_calls` shape.
    pub tool_calls: Value,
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

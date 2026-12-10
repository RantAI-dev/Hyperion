//! Suite and case wire views, including the resolved-suite origins the case editor needs.

use chrono::{DateTime, Utc};
use hyperion_db::models::suite::{CaseRecord, Suite};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteView {
    pub id: Uuid,
    pub org_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub parent_suite_id: Option<Uuid>,
    pub level: String,
    pub key: String,
    pub name: String,
    pub description: String,
    pub defaults: Value,
    pub triggers: Vec<String>,
    pub gate: Value,
    pub is_auto_attached: bool,
    pub source: String,
    pub revision: i32,
    pub is_archived: bool,
    pub case_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl SuiteView {
    #[must_use]
    pub fn new(suite: Suite, case_count: i64) -> Self {
        Self {
            id: suite.id,
            org_id: suite.org_id,
            project_id: suite.project_id,
            target_id: suite.target_id,
            parent_suite_id: suite.parent_suite_id,
            level: suite.level,
            key: suite.key,
            name: suite.name,
            description: suite.description,
            defaults: serde_json::to_value(&suite.defaults.0).unwrap_or(Value::Null),
            triggers: suite.triggers,
            gate: suite.gate,
            is_auto_attached: suite.is_auto_attached,
            source: suite.source,
            revision: suite.revision,
            is_archived: suite.is_archived,
            case_count,
            created_at: suite.created_at,
            updated_at: suite.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseView {
    pub id: Uuid,
    pub suite_id: Uuid,
    pub key: String,
    pub spec: Value,
    pub policy: String,
    pub position: i32,
    pub source_trace_id: Option<String>,
    pub is_archived: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<CaseRecord> for CaseView {
    fn from(case: CaseRecord) -> Self {
        Self {
            id: case.id,
            suite_id: case.suite_id,
            key: case.key,
            spec: serde_json::to_value(&case.spec.0).unwrap_or(Value::Null),
            policy: case.policy,
            position: case.position,
            source_trace_id: case.source_trace_id,
            is_archived: case.is_archived,
            created_at: case.created_at,
            updated_at: case.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentSuiteView {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub level: String,
}

impl From<Suite> for ParentSuiteView {
    fn from(suite: Suite) -> Self {
        Self {
            id: suite.id,
            key: suite.key,
            name: suite.name,
            level: suite.level,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteDetailView {
    #[serde(flatten)]
    pub suite: SuiteView,
    pub cases: Vec<CaseView>,
    pub parent_chain: Vec<ParentSuiteView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseOriginView {
    pub case_id: Uuid,
    pub case_key: String,
    pub suite_id: Uuid,
    pub suite_key: String,
    pub suite_name: String,
    pub level: String,
    pub policy: String,
    pub is_opted_out: bool,
    pub opt_out_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSuiteView {
    pub spec: Value,
    pub origins: Vec<CaseOriginView>,
}

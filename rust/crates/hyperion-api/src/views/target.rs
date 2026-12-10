//! Target (agent) wire views: the agent, its versions, and the quality chart.

use chrono::{DateTime, Utc};
use hyperion_db::models::target::{Target, TargetVersion};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetVersionView {
    pub id: Uuid,
    pub target_id: Uuid,
    pub version: i32,
    pub label: String,
    pub model: Option<String>,
    pub prompt_revisions: Value,
    pub tool_set: Value,
    pub kb_snapshot_hash: Option<String>,
    pub change_kinds: Vec<String>,
    pub metadata: Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub published_at: DateTime<Utc>,
}

impl From<TargetVersion> for TargetVersionView {
    fn from(version: TargetVersion) -> Self {
        Self {
            id: version.id,
            target_id: version.target_id,
            version: version.version,
            label: version.label,
            model: version.model,
            prompt_revisions: version.prompt_revisions,
            tool_set: version.tool_set,
            kb_snapshot_hash: version.kb_snapshot_hash,
            change_kinds: version.change_kinds,
            metadata: version.metadata,
            published_at: version.published_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub config: Value,
    pub is_redteam_allowed: bool,
    pub is_archived: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
    pub latest_version: Option<TargetVersionView>,
}

impl TargetView {
    #[must_use]
    pub fn new(target: Target, latest_version: Option<TargetVersion>) -> Self {
        Self {
            id: target.id,
            project_id: target.project_id,
            key: target.key,
            name: target.name,
            description: target.description,
            kind: target.kind,
            config: target.config,
            is_redteam_allowed: target.is_redteam_allowed,
            is_archived: target.is_archived,
            created_at: target.created_at,
            updated_at: target.updated_at,
            latest_version: latest_version.map(TargetVersionView::from),
        }
    }
}

/// One suite's result on one target version, the point on the version chart.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRunQualityView {
    pub run_id: Uuid,
    pub suite_id: Uuid,
    pub suite_key: String,
    pub status: String,
    pub pass_rate: Option<f64>,
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    /// `null` when the run has no cost yet; `isCostPartial` says it is a lower bound.
    pub cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
    pub latency_p95_ms: Option<u64>,
    pub regressed: u32,
    pub improved: u32,
    pub gate_is_passed: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionQualityView {
    pub version: TargetVersionView,
    pub runs: Vec<VersionRunQualityView>,
}

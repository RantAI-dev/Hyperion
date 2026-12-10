//! Run wire views. The runs themselves arrive in the next slice; this slice returns the runs a
//! version publish queued, so the shape is defined here once.

use chrono::{DateTime, Utc};
use hyperion_db::models::run::Run;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

/// The names a run embeds so a screen does not need three more calls.
#[derive(Debug, Clone)]
pub struct RunNames {
    pub suite_key: String,
    pub suite_name: String,
    pub target_key: String,
    pub target_name: String,
    pub target_version: Option<(i32, String)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunVersionView {
    pub version: i32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSuiteView {
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTargetView {
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub suite_id: Uuid,
    pub target_id: Uuid,
    pub target_version_id: Option<Uuid>,
    pub status: String,
    pub trigger: String,
    pub summary: Option<Value>,
    pub gate_result: Option<Value>,
    pub baseline_run_id: Option<Uuid>,
    pub comparison: Option<Value>,
    pub error: Option<Value>,
    pub progress_done: i32,
    pub progress_total: i32,
    pub cost_micro_usd: i64,
    pub estimated_cost_micro_usd: Option<i64>,
    pub budget_micro_usd: Option<i64>,
    pub is_redteam: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    pub suite: RunSuiteView,
    pub target: RunTargetView,
    pub target_version: Option<RunVersionView>,
}

impl RunView {
    #[must_use]
    pub fn new(run: Run, names: RunNames) -> Self {
        Self {
            id: run.id,
            project_id: run.project_id,
            suite_id: run.suite_id,
            target_id: run.target_id,
            target_version_id: run.target_version_id,
            status: run.status,
            trigger: run.trigger,
            summary: run
                .summary
                .as_ref()
                .and_then(|summary| serde_json::to_value(&summary.0).ok()),
            gate_result: run.gate_result,
            baseline_run_id: run.baseline_run_id,
            comparison: run.comparison,
            error: run.error,
            progress_done: run.progress_done,
            progress_total: run.progress_total,
            cost_micro_usd: run.cost_micro_usd,
            estimated_cost_micro_usd: run.estimated_cost_micro_usd,
            budget_micro_usd: run.budget_micro_usd,
            is_redteam: run.is_redteam,
            started_at: run.started_at,
            finished_at: run.finished_at,
            created_at: run.created_at,
            suite: RunSuiteView {
                key: names.suite_key,
                name: names.suite_name,
            },
            target: RunTargetView {
                key: names.target_key,
                name: names.target_name,
            },
            target_version: names
                .target_version
                .map(|(version, label)| RunVersionView { version, label }),
        }
    }
}

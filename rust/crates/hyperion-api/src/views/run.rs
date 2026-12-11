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
    /// `null` when no trial is priced yet; `isCostPartial` says the total is a lower bound.
    pub cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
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
            is_cost_partial: run.is_cost_partial,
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

/// One score on a trial or a trace. `value` is the metric's number, `isPassed` its verdict.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreView {
    pub id: Uuid,
    pub metric: String,
    pub value: f64,
    pub is_passed: bool,
    pub source: String,
    pub reason: Option<String>,
    /// Set on a session score; a session score has no trace.
    pub session_id: Option<String>,
    pub judge_id: Option<Uuid>,
    /// `null` when the judge's model has no price row; 0 for a rule or a human verdict.
    pub cost_micro_usd: Option<i64>,
    /// The assertion the score came from, with the resolved template version when it came from
    /// one. Scores written before migration 0018 have no snapshot, so this is `null` there.
    pub assertion: serde_json::Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<hyperion_db::models::run::ScoreRecord> for ScoreView {
    fn from(score: hyperion_db::models::run::ScoreRecord) -> Self {
        Self {
            id: score.id,
            metric: score.metric,
            value: score.value,
            is_passed: score.is_passed,
            source: score.source,
            reason: score.reason,
            session_id: score.session_id,
            judge_id: score.judge_id,
            cost_micro_usd: score.cost_micro_usd,
            assertion: score.assertion.unwrap_or(serde_json::Value::Null),
            created_at: score.created_at,
        }
    }
}

/// One target call with the scores it earned.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialView {
    pub id: Uuid,
    pub run_id: Uuid,
    pub case_key: String,
    pub index: i32,
    pub output: Option<Value>,
    pub is_passed: bool,
    pub error: Option<String>,
    pub latency_ms: Option<i64>,
    /// `null` when the target's or the judge's model has no price row.
    pub cost_micro_usd: Option<i64>,
    pub judge_cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
    pub trace_id: Option<String>,
    pub scores: Vec<ScoreView>,
}

impl TrialView {
    #[must_use]
    pub fn new(trial: hyperion_db::models::run::Trial, scores: Vec<ScoreView>) -> Self {
        Self {
            id: trial.id,
            run_id: trial.run_id,
            case_key: trial.case_key,
            index: trial.index,
            output: trial
                .output
                .as_ref()
                .and_then(|output| serde_json::to_value(&output.0).ok()),
            is_passed: trial.is_passed,
            error: trial.error,
            latency_ms: trial.latency_ms,
            is_cost_partial: trial.cost_micro_usd.is_none() || trial.judge_cost_micro_usd.is_none(),
            cost_micro_usd: trial.cost_micro_usd,
            judge_cost_micro_usd: trial.judge_cost_micro_usd,
            trace_id: trial.trace_id,
            scores,
        }
    }
}

/// A `ComparisonReport` with the two runs it compares, which the run-diff element needs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonView {
    /// `null` when one side has no summary to compare (it failed or was cancelled); `reason` says
    /// which side and why.
    pub comparison: Option<hyperion_core::ComparisonReport>,
    pub reason: Option<String>,
    pub base_run_id: Uuid,
    pub head_run_id: Uuid,
}

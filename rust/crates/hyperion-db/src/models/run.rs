//! Runs, their trials, and the scores both carry.
use chrono::{DateTime, Utc};
use hyperion_core::{RunSummary, TargetOutput};
use serde::Serialize;
use serde_json::Value;
use sqlx::types::Json;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub suite_id: Uuid,
    pub target_id: Uuid,
    pub target_version_id: Option<Uuid>,
    pub status: String,
    pub trigger: String,
    pub resolved_suite: Value,
    pub summary: Option<Json<RunSummary>>,
    pub gate_result: Option<Value>,
    pub baseline_run_id: Option<Uuid>,
    pub comparison: Option<Value>,
    pub error: Option<Value>,
    pub progress_done: i32,
    pub progress_total: i32,
    /// Running total of the priced trials; `None` when none is priced yet.
    pub cost_micro_usd: Option<i64>,
    /// True when at least one trial's cost is unknown, so the total is a lower bound.
    pub is_cost_partial: bool,
    pub estimated_cost_micro_usd: Option<i64>,
    pub budget_micro_usd: Option<i64>,
    /// Trials per case this run pinned; `None` uses the suite's default.
    pub trials_per_case: Option<i32>,
    pub is_redteam: bool,
    pub created_by: Option<Uuid>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trial {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub case_key: String,
    /// 0-based index of the trial within its case.
    pub index: i32,
    pub output: Option<Json<TargetOutput>>,
    pub is_passed: bool,
    pub error: Option<String>,
    pub latency_ms: Option<i64>,
    /// `None` when the target's model has no price row.
    pub cost_micro_usd: Option<i64>,
    /// `None` when the judge's model has no price row.
    pub judge_cost_micro_usd: Option<i64>,
    pub trace_id: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreRecord {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub run_id: Option<Uuid>,
    pub trial_id: Option<Uuid>,
    pub trace_id: Option<String>,
    /// Set on a session score, which has no `trace_id`.
    pub session_id: Option<String>,
    pub span_id: Option<String>,
    pub metric: String,
    pub value: f64,
    pub is_passed: bool,
    pub source: String,
    pub reason: Option<String>,
    pub judge_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub online_evaluator_id: Option<Uuid>,
    /// What the judge call cost, in micro-USD; `None` when the model has no price row, 0 for a
    /// rule or a human.
    pub cost_micro_usd: Option<i64>,
    /// The assertion this score came from; `None` for rows written before this column existed.
    pub assertion: Option<Value>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// Filters a run list accepts; each is optional and combines with AND.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunFilters<'a> {
    pub suite_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub status: Option<&'a str>,
}

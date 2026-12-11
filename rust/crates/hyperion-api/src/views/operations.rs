//! Online evaluator, guard policy and overview wire views.

use chrono::{DateTime, Utc};
use hyperion_db::models::guard::GuardPolicy;
use hyperion_db::models::monitor::OnlineEvaluator;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::views::run::RunView;
use crate::views::target::TargetVersionView;
use crate::views::target::TargetView;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineEvaluatorView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub assertion: Value,
    pub sample_rate: f64,
    pub filter: Value,
    /// `trace` or `session`.
    pub scope: String,
    /// Minutes without a new trace before a session evaluator runs; ignored for `trace`.
    pub session_idle_minutes: i32,
    pub judge_id: Option<Uuid>,
    pub is_enabled: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<OnlineEvaluator> for OnlineEvaluatorView {
    fn from(evaluator: OnlineEvaluator) -> Self {
        Self {
            id: evaluator.id,
            project_id: evaluator.project_id,
            name: evaluator.name,
            assertion: evaluator.assertion,
            sample_rate: evaluator.sample_rate,
            filter: evaluator.filter,
            scope: evaluator.scope,
            session_idle_minutes: evaluator.session_idle_minutes,
            judge_id: evaluator.judge_id,
            is_enabled: evaluator.is_enabled,
            created_at: evaluator.created_at,
            updated_at: evaluator.updated_at,
        }
    }
}

/// A guard policy as configured: the checks, the redaction kinds and what a failure does.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardPolicyView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub key: String,
    pub name: String,
    pub stage: String,
    pub checks: Value,
    pub redact_kinds: Vec<String>,
    pub on_fail: String,
    pub is_enabled: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<GuardPolicy> for GuardPolicyView {
    fn from(policy: GuardPolicy) -> Self {
        Self {
            id: policy.id,
            project_id: policy.project_id,
            key: policy.key,
            name: policy.name,
            stage: policy.stage,
            checks: policy.checks,
            redact_kinds: policy.redact_kinds,
            on_fail: policy.on_fail,
            is_enabled: policy.is_enabled,
            created_at: policy.created_at,
            updated_at: policy.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewTargetView {
    pub target: TargetView,
    pub latest_version: Option<TargetVersionView>,
    pub latest_run: Option<RunView>,
    pub previous_run: Option<RunView>,
    pub pass_rate_delta: Option<f64>,
    pub open_alerts: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewView {
    pub targets: Vec<OverviewTargetView>,
    pub recent_runs: Vec<RunView>,
    pub traces_last_24h: i64,
    pub feedback_negative_last_24h: i64,
    pub cost_micro_usd_last_24h: Option<i64>,
    pub is_cost_partial_last_24h: bool,
}

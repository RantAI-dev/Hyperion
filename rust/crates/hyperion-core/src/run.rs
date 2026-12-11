//! Results of a run: per trial, per case, and the summary.
use serde::{Deserialize, Serialize};

use crate::money::MicroUsd;
use crate::output::TargetOutput;
use crate::score::Score;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl RunStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

/// One call of the target for one case, and its scores. A trial passes when every assertion with
/// `isPassed == false` is absent, i.e. all of its scores passed. `error` is set when the target or
/// a judge failed; such a trial counts as failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialResult {
    pub case_key: String,
    /// 0-based index of the trial within its case.
    pub index: u32,
    pub output: Option<TargetOutput>,
    pub scores: Vec<Score>,
    pub is_passed: bool,
    pub error: Option<String>,
    /// Judge cost for this trial; the target's cost is in `output.costMicroUsd`.
    /// `None` when the judge's model has no price row.
    #[serde(default)]
    pub judge_cost_micro_usd: Option<MicroUsd>,
}

/// The aggregate for one case across its trials.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseOutcome {
    pub case_key: String,
    pub trials: u32,
    pub passed: u32,
    /// `passed / trials`, 0.0 when there are no trials.
    pub pass_rate: f64,
    /// Wilson 95% interval for `pass_rate`.
    pub ci_low: f64,
    pub ci_high: f64,
    /// Mean of each metric's value across trials, by metric name, sorted by name.
    pub metric_means: Vec<(String, f64)>,
    /// A case is passed when its pass rate is at least the suite's `casePassRate` (default 1.0).
    pub is_passed: bool,
    pub is_required: bool,
}

/// The resolved version of the judge template behind one metric, when the metric came from a
/// template reference. Compared across runs so a version change is never silent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricTemplate {
    pub metric: String,
    pub template: String,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub cases: u32,
    pub cases_passed: u32,
    pub trials: u32,
    pub trials_passed: u32,
    /// Trial-level pass rate and its Wilson 95% interval.
    pub pass_rate: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub errors: u32,
    /// Sum of the known trial costs, or `None` when every trial's cost is unknown.
    pub cost_micro_usd: Option<MicroUsd>,
    /// True when at least one trial's cost could not be priced, so the stamp is a lower bound.
    #[serde(default)]
    pub is_cost_partial: bool,
    pub latency_p50_ms: u64,
    pub latency_p95_ms: u64,
    /// Mean of each metric across all trials, sorted by name.
    pub metric_means: Vec<(String, f64)>,
    /// The template version behind each metric that came from a template, sorted by metric.
    /// Empty for runs without template assertions; old stored summaries default to empty.
    #[serde(default)]
    pub template_versions: Vec<MetricTemplate>,
}

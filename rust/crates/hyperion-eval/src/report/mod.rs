//! The finished run: trials, per-case outcomes, the summary, an optional comparison and gate,
//! and the JSON, JUnit and HTML forms of it the CLI and the API both serve.
pub mod html;
pub mod json;
pub mod junit;

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use hyperion_core::{
    CaseOutcome, CasePolicy, ComparisonReport, GateResult, GateSpec, RunStatus, RunSummary,
    TrialResult, case_outcome, compare, evaluate_gate, summarize,
};
use serde::{Deserialize, Serialize};

use crate::plan::RunPlan;

/// Everything a finished run produced, shaped as `docs/api.md` describes a Run.
///
/// `status` describes the run, not the agent: `succeeded` means every planned trial ran. A case
/// whose assertions failed still leaves the run `succeeded`; the gate is what turns pass rates into
/// an exit code. A trial whose target or judge errored makes the run `failed`, because the run
/// could not measure what it was asked to measure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub suite_key: String,
    pub status: RunStatus,
    /// Ordered by case key, then trial index, whatever order the trials finished in.
    pub trials: Vec<TrialResult>,
    pub outcomes: Vec<CaseOutcome>,
    /// The summary of what ran. `None` when the run stopped before it could summarize anything:
    /// the worker records no summary for a failed or cancelled run.
    #[serde(default)]
    pub summary: Option<RunSummary>,
    #[serde(default)]
    pub comparison: Option<ComparisonReport>,
    #[serde(default)]
    pub gate: Option<GateResult>,
    #[serde(with = "crate::time")]
    pub started_at: DateTime<Utc>,
    #[serde(with = "crate::time")]
    pub finished_at: DateTime<Utc>,
    #[serde(default)]
    pub error: Option<String>,
    /// Required cases an explicit `--filter` left out. The run is not gated on them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_required: Vec<String>,
}

/// Recompute outcomes, summary, comparison and gate from `report.trials`.
///
/// The runner calls it once with no baseline and no gate; the CLI calls it again to add either.
/// It only reads `trials`, so calling it twice gives the same answer.
pub fn finish(
    report: &mut RunReport,
    plan: &RunPlan,
    baseline: Option<&RunReport>,
    gate: Option<&GateSpec>,
) {
    let case_pass_rate = plan.suite.defaults.case_pass_rate;
    let outcomes: Vec<CaseOutcome> = plan
        .suite
        .cases
        .iter()
        .map(|case| {
            let trials: Vec<TrialResult> = report
                .trials
                .iter()
                .filter(|trial| trial.case_key == case.key)
                .cloned()
                .collect();
            let is_required =
                case.policy == CasePolicy::Required || plan.required_case_keys.contains(&case.key);
            case_outcome(&case.key, &trials, case_pass_rate, is_required)
        })
        .collect();
    let summary = summarize(&report.trials, &outcomes);
    let comparison = baseline.and_then(|base| {
        base.summary
            .as_ref()
            .map(|base_summary| compare(base_summary, &base.outcomes, &summary, &outcomes))
    });
    let gate_result = gate.map(|spec| {
        evaluate_gate(
            spec,
            &summary,
            &outcomes,
            &plan.required_case_keys,
            comparison.as_ref(),
        )
    });
    report.outcomes = outcomes;
    report.summary = Some(summary);
    report.comparison = comparison;
    report.gate = gate_result;
}

/// The keys an offline gate must hold onto, read back from a saved report.
#[must_use]
pub fn required_keys(report: &RunReport) -> BTreeSet<String> {
    report
        .outcomes
        .iter()
        .filter(|outcome| outcome.is_required)
        .map(|outcome| outcome.case_key.clone())
        .collect()
}

#[cfg(test)]
pub(crate) mod fixture;

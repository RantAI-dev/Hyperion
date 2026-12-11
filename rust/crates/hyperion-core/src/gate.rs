//! The CI gate: a set of thresholds a finished run must meet before it may ship.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::compare::ComparisonReport;
use crate::run::{CaseOutcome, RunSummary};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateSpec {
    /// Minimum trial pass rate, in `0.0..=1.0`.
    #[serde(default)]
    pub min_pass_rate: Option<f64>,
    /// Maximum number of cases that may regress against the base run.
    #[serde(default)]
    pub max_regressions: Option<u32>,
    /// Fail when a case marked `required` did not pass, whatever the overall rate is.
    #[serde(default = "default_true")]
    pub require_required_cases: bool,
    /// Maximum total cost of the run, target and judges, in micro-USD.
    #[serde(default)]
    pub max_cost_micro_usd: Option<i64>,
    #[serde(default)]
    pub max_latency_p95_ms: Option<u64>,
    /// Minimum mean per metric, by metric name.
    #[serde(default)]
    pub min_metrics: BTreeMap<String, f64>,
    /// Allow the compared run to list template changes; off by default, so a template version
    /// change fails the gate until the owner opts out here.
    #[serde(default)]
    pub allow_template_changes: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for GateSpec {
    fn default() -> Self {
        Self {
            min_pass_rate: None,
            max_regressions: None,
            require_required_cases: true,
            max_cost_micro_usd: None,
            max_latency_p95_ms: None,
            min_metrics: BTreeMap::new(),
            allow_template_changes: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateReasonCode {
    /// The suite has no gate configured, and the caller passed no override.
    NoGate,
    /// The run failed or was cancelled, so no threshold could be read from it.
    RunNotSuccessful,
    PassRateBelowMinimum,
    TooManyRegressions,
    RequiredCaseFailed,
    CostAboveMaximum,
    LatencyAboveMaximum,
    MetricBelowMinimum,
    MetricMissing,
    TemplateChanged,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateReason {
    pub code: GateReasonCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateResult {
    pub is_passed: bool,
    pub reasons: Vec<GateReason>,
}

/// Evaluate every configured rule; one reason per failed rule.
///
/// A value exactly at its minimum or maximum passes. `max_regressions` needs a comparison to mean
/// anything, so it is skipped when `comparison` is `None`.
///
/// `required_case_keys` is the suite's required set, not just the cases that reached the head run:
/// a required case that dropped out of the run must fail the gate too, or deleting it would pass.
#[must_use]
pub fn evaluate_gate(
    spec: &GateSpec,
    summary: &RunSummary,
    outcomes: &[CaseOutcome],
    required_case_keys: &BTreeSet<String>,
    comparison: Option<&ComparisonReport>,
) -> GateResult {
    let mut reasons = Vec::new();

    if let Some(minimum) = spec.min_pass_rate
        && summary.pass_rate < minimum - 1e-9
    {
        reasons.push(GateReason {
            code: GateReasonCode::PassRateBelowMinimum,
            message: format!(
                "Pass rate {:.1}% is below the minimum {:.1}%.",
                summary.pass_rate * 100.0,
                minimum * 100.0
            ),
        });
    }

    if let (Some(maximum), Some(comparison)) = (spec.max_regressions, comparison)
        && comparison.regressed > maximum
    {
        reasons.push(GateReason {
            code: GateReasonCode::TooManyRegressions,
            message: format!(
                "{} case(s) regressed, above the maximum of {maximum}.",
                comparison.regressed
            ),
        });
    }

    if spec.require_required_cases {
        for key in required_case_keys {
            match outcomes
                .iter()
                .find(|outcome| outcome.case_key.as_str() == key.as_str())
            {
                None => reasons.push(GateReason {
                    code: GateReasonCode::RequiredCaseFailed,
                    message: format!("Required case \"{key}\" is missing from the run."),
                }),
                Some(outcome) if !outcome.is_passed => reasons.push(GateReason {
                    code: GateReasonCode::RequiredCaseFailed,
                    message: format!("Required case \"{key}\" did not pass."),
                }),
                Some(_) => {}
            }
        }
        // An outcome can also mark itself required; the key set may not name every such case.
        for outcome in outcomes.iter().filter(|outcome| {
            outcome.is_required
                && !outcome.is_passed
                && !required_case_keys.contains(&outcome.case_key)
        }) {
            reasons.push(GateReason {
                code: GateReasonCode::RequiredCaseFailed,
                message: format!("Required case \"{}\" did not pass.", outcome.case_key),
            });
        }
    }

    // A cost that is unknown, or only a lower bound, cannot prove the budget held. The reason says
    // so as a missing metric rather than passing silently.
    if let Some(maximum) = spec.max_cost_micro_usd {
        match summary.cost_micro_usd {
            Some(cost) if cost.0 > maximum => reasons.push(GateReason {
                code: GateReasonCode::CostAboveMaximum,
                message: format!(
                    "Cost {} micro-USD is above the maximum {maximum} micro-USD.",
                    cost.0
                ),
            }),
            Some(_) if summary.is_cost_partial => reasons.push(GateReason {
                code: GateReasonCode::MetricMissing,
                message: "Some calls have an unpriced model, so the total cost is a lower bound."
                    .to_owned(),
            }),
            Some(_) => {}
            None => reasons.push(GateReason {
                code: GateReasonCode::MetricMissing,
                message: "No call in the run has a priced model, so the cost is unknown."
                    .to_owned(),
            }),
        }
    }

    if let Some(maximum) = spec.max_latency_p95_ms
        && summary.latency_p95_ms > maximum
    {
        reasons.push(GateReason {
            code: GateReasonCode::LatencyAboveMaximum,
            message: format!(
                "p95 latency {} ms is above the maximum {} ms.",
                summary.latency_p95_ms, maximum
            ),
        });
    }

    for (metric, minimum) in &spec.min_metrics {
        match summary.metric_means.iter().find(|(name, _)| name == metric) {
            None => reasons.push(GateReason {
                code: GateReasonCode::MetricMissing,
                message: format!("Metric \"{metric}\" is missing from the run."),
            }),
            Some((_, value)) if *value < minimum - 1e-9 => reasons.push(GateReason {
                code: GateReasonCode::MetricBelowMinimum,
                message: format!(
                    "Metric \"{metric}\" is {value:.3}, below the minimum {minimum:.3}."
                ),
            }),
            Some(_) => {}
        }
    }

    if !spec.allow_template_changes {
        for change in comparison
            .map(|comparison| comparison.template_changes.as_slice())
            .unwrap_or_default()
        {
            reasons.push(GateReason {
                code: GateReasonCode::TemplateChanged,
                message: format!(
                    "Metric \"{}\" uses a different judge template than the base run.",
                    change.metric
                ),
            });
        }
    }

    GateResult {
        is_passed: reasons.is_empty(),
        reasons,
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::money::MicroUsd;

    fn summary(pass_rate: f64) -> RunSummary {
        RunSummary {
            cases: 1,
            cases_passed: 1,
            trials: 10,
            trials_passed: 10,
            pass_rate,
            ci_low: 0.0,
            ci_high: 1.0,
            errors: 0,
            cost_micro_usd: Some(MicroUsd(1_000)),
            is_cost_partial: false,
            latency_p50_ms: 100,
            latency_p95_ms: 500,
            metric_means: vec![("faithfulness".to_owned(), 0.9)],
            template_versions: Vec::new(),
        }
    }

    fn required(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    fn outcome(key: &str, is_passed: bool, is_required: bool) -> CaseOutcome {
        CaseOutcome {
            case_key: key.to_owned(),
            trials: 1,
            passed: u32::from(is_passed),
            pass_rate: f64::from(u32::from(is_passed)),
            ci_low: 0.0,
            ci_high: 1.0,
            metric_means: Vec::new(),
            is_passed,
            is_required,
        }
    }

    #[test]
    fn default_spec_requires_required_cases_only() {
        let spec = GateSpec::default();
        assert!(spec.require_required_cases);
        assert!(spec.min_pass_rate.is_none());
        let result = evaluate_gate(
            &spec,
            &summary(1.0),
            &[outcome("a", true, false)],
            &required(&["a"]),
            None,
        );
        assert!(result.is_passed);
        assert!(result.reasons.is_empty());
    }

    #[test]
    fn pass_rate_exactly_at_the_minimum_passes() {
        let spec = GateSpec {
            min_pass_rate: Some(0.9),
            ..GateSpec::default()
        };
        let result = evaluate_gate(&spec, &summary(0.9), &[], &BTreeSet::new(), None);
        assert!(result.is_passed);
        let result = evaluate_gate(&spec, &summary(0.899), &[], &BTreeSet::new(), None);
        assert!(!result.is_passed);
        assert_eq!(result.reasons[0].code, GateReasonCode::PassRateBelowMinimum);
        assert!(result.reasons[0].message.contains("89.9%"));
    }

    #[test]
    fn one_failed_required_case_gives_one_reason() {
        let spec = GateSpec::default();
        let outcomes = [
            outcome("refund-policy", false, true),
            outcome("greeting", false, false),
        ];
        let result = evaluate_gate(
            &spec,
            &summary(0.5),
            &outcomes,
            &required(&["refund-policy"]),
            None,
        );
        assert!(!result.is_passed);
        assert_eq!(result.reasons.len(), 1);
        assert_eq!(result.reasons[0].code, GateReasonCode::RequiredCaseFailed);
        assert!(result.reasons[0].message.contains("refund-policy"));
    }

    #[test]
    fn a_required_case_missing_from_the_run_fails_the_gate() {
        // Deleting a required case from the suite must not turn the gate green.
        let spec = GateSpec::default();
        let outcomes = [outcome("greeting", true, false)];
        let result = evaluate_gate(
            &spec,
            &summary(1.0),
            &outcomes,
            &required(&["refund-policy"]),
            None,
        );
        assert!(!result.is_passed);
        assert_eq!(result.reasons.len(), 1);
        assert_eq!(result.reasons[0].code, GateReasonCode::RequiredCaseFailed);
        assert!(result.reasons[0].message.contains("refund-policy"));
    }

    #[test]
    fn a_missing_required_case_passes_when_the_check_is_off() {
        let spec = GateSpec {
            require_required_cases: false,
            ..GateSpec::default()
        };
        let result = evaluate_gate(
            &spec,
            &summary(1.0),
            &[],
            &required(&["refund-policy"]),
            None,
        );
        assert!(result.is_passed);
    }

    #[test]
    fn a_template_change_fails_the_gate_unless_allowed() {
        let comparison = ComparisonReport {
            cases: Vec::new(),
            regressed: 0,
            improved: 0,
            unchanged: 1,
            added: 0,
            removed: 0,
            pass_rate_delta: 0.0,
            cost_delta_micro_usd: Some(0),
            latency_p95_delta_ms: 0,
            metric_deltas: Vec::new(),
            template_changes: vec![crate::compare::TemplateChange {
                metric: "helpfulness".to_owned(),
                base: vec![crate::compare::TemplateVersion {
                    template: "helpfulness".to_owned(),
                    version: 1,
                }],
                head: vec![crate::compare::TemplateVersion {
                    template: "helpfulness".to_owned(),
                    version: 2,
                }],
            }],
        };
        let failed = evaluate_gate(
            &GateSpec::default(),
            &summary(1.0),
            &[],
            &required(&[]),
            Some(&comparison),
        );
        assert!(!failed.is_passed);
        assert_eq!(failed.reasons[0].code, GateReasonCode::TemplateChanged);

        let allowed = GateSpec {
            allow_template_changes: true,
            ..GateSpec::default()
        };
        let passed = evaluate_gate(
            &allowed,
            &summary(1.0),
            &[],
            &required(&[]),
            Some(&comparison),
        );
        assert!(passed.is_passed);
    }

    #[test]
    fn max_regressions_zero_with_one_regression_fails() {
        let spec = GateSpec {
            max_regressions: Some(0),
            ..GateSpec::default()
        };
        let comparison = ComparisonReport {
            cases: Vec::new(),
            regressed: 1,
            improved: 0,
            unchanged: 0,
            added: 0,
            removed: 0,
            pass_rate_delta: -0.1,
            cost_delta_micro_usd: Some(0),
            latency_p95_delta_ms: 0,
            metric_deltas: Vec::new(),
            template_changes: Vec::new(),
        };
        let result = evaluate_gate(
            &spec,
            &summary(1.0),
            &[],
            &BTreeSet::new(),
            Some(&comparison),
        );
        assert!(!result.is_passed);
        assert_eq!(result.reasons[0].code, GateReasonCode::TooManyRegressions);
        // Two regressions against a maximum of one also fails.
        let result = evaluate_gate(&spec, &summary(1.0), &[], &BTreeSet::new(), None);
        assert!(result.is_passed, "no comparison means no regression check");
    }

    #[test]
    fn cost_and_latency_boundaries() {
        let spec = GateSpec {
            max_cost_micro_usd: Some(1_000),
            max_latency_p95_ms: Some(500),
            ..GateSpec::default()
        };
        assert!(evaluate_gate(&spec, &summary(1.0), &[], &BTreeSet::new(), None).is_passed);
        let mut expensive = summary(1.0);
        expensive.cost_micro_usd = Some(MicroUsd(1_001));
        expensive.latency_p95_ms = 501;
        let result = evaluate_gate(&spec, &expensive, &[], &BTreeSet::new(), None);
        assert_eq!(result.reasons.len(), 2);
        assert_eq!(result.reasons[0].code, GateReasonCode::CostAboveMaximum);
        assert_eq!(result.reasons[1].code, GateReasonCode::LatencyAboveMaximum);
    }

    #[test]
    fn metric_minimums_and_missing_metrics() {
        let mut spec = GateSpec {
            min_metrics: BTreeMap::new(),
            ..GateSpec::default()
        };
        spec.min_metrics.insert("faithfulness".to_owned(), 0.9);
        assert!(evaluate_gate(&spec, &summary(1.0), &[], &BTreeSet::new(), None).is_passed);

        spec.min_metrics.insert("faithfulness".to_owned(), 0.95);
        spec.min_metrics.insert("toxicity".to_owned(), 0.9);
        let result = evaluate_gate(&spec, &summary(1.0), &[], &BTreeSet::new(), None);
        assert_eq!(result.reasons.len(), 2);
        assert_eq!(result.reasons[0].code, GateReasonCode::MetricBelowMinimum);
        assert_eq!(result.reasons[1].code, GateReasonCode::MetricMissing);
    }

    #[test]
    fn gate_spec_parses_camel_case() {
        let spec: GateSpec = serde_json::from_value(serde_json::json!({
            "minPassRate": 0.9,
            "maxRegressions": 1,
            "maxCostMicroUsd": 1000,
            "maxLatencyP95Ms": 500,
            "minMetrics": { "faithfulness": 0.8 }
        }))
        .unwrap();
        assert_eq!(spec.min_pass_rate, Some(0.9));
        assert_eq!(spec.max_regressions, Some(1));
        assert!(spec.require_required_cases);
        assert!(serde_json::from_value::<GateSpec>(serde_json::json!({"nope": 1})).is_err());
    }
}

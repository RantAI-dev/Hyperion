//! Turning trials into case outcomes and one run summary.
use std::collections::BTreeMap;

use crate::money::MicroUsd;
use crate::run::{CaseOutcome, MetricTemplate, RunSummary, TrialResult};
use crate::score::Score;
use crate::stats::{percentile, wilson_interval};

/// A trial passes when nothing errored and every score passed.
///
/// A trial with no scores (the target answered but nothing was asserted) passes: there is no
/// evidence against it.
#[must_use]
pub fn trial_passed(scores: &[Score], error: Option<&str>) -> bool {
    error.is_none() && scores.iter().all(|score| score.is_passed)
}

/// The aggregate for one case across its trials.
///
/// `case_pass_rate` is the suite's `casePassRate`; the case passes when its own pass rate reaches
/// it. The `1e-9` slack absorbs floating-point division so an exact boundary does not flip.
#[must_use]
pub fn case_outcome(
    case_key: &str,
    trials: &[TrialResult],
    case_pass_rate: f64,
    is_required: bool,
) -> CaseOutcome {
    let total = count(trials.len());
    let passed = count(
        trials
            .iter()
            .filter(|trial| trial_passed(&trial.scores, trial.error.as_deref()))
            .count(),
    );
    let pass_rate = if total == 0 {
        0.0
    } else {
        f64::from(passed) / f64::from(total)
    };
    let (ci_low, ci_high) = wilson_interval(passed, total);
    CaseOutcome {
        case_key: case_key.to_owned(),
        trials: total,
        passed,
        pass_rate,
        ci_low,
        ci_high,
        metric_means: metric_means(trials),
        is_passed: total > 0 && pass_rate >= case_pass_rate - 1e-9,
        is_required,
    }
}

/// The trial-level totals for a run. `outcomes` must already be computed by `case_outcome`.
#[must_use]
pub fn summarize(trials: &[TrialResult], outcomes: &[CaseOutcome]) -> RunSummary {
    let total = count(trials.len());
    let passed = count(
        trials
            .iter()
            .filter(|trial| trial_passed(&trial.scores, trial.error.as_deref()))
            .count(),
    );
    let pass_rate = if total == 0 {
        0.0
    } else {
        f64::from(passed) / f64::from(total)
    };
    let (ci_low, ci_high) = wilson_interval(passed, total);
    let errors = count(trials.iter().filter(|trial| trial.error.is_some()).count());
    // A trial whose target or judge has no price contributes nothing to the sum, and makes the
    // sum a lower bound rather than a total: `is_cost_partial`, never a silent zero.
    let mut known = MicroUsd(0);
    let mut any_known = false;
    let mut is_cost_partial = false;
    for trial in trials {
        let target_cost = trial
            .output
            .as_ref()
            .and_then(|output| output.cost_micro_usd);
        // A trial is priced only when both halves are: one unpriced call makes its total unknown.
        let total = match (target_cost, trial.judge_cost_micro_usd) {
            (Some(target), Some(judge)) => Some(target.saturating_add(judge)),
            _ => None,
        };
        match total {
            Some(cost) => {
                known = known.saturating_add(cost);
                any_known = true;
            }
            None => is_cost_partial = true,
        }
    }
    // No trials is a known zero; any trials with no price at all is unknown, not zero.
    let cost_micro_usd = if trials.is_empty() {
        Some(MicroUsd(0))
    } else {
        any_known.then_some(known)
    };
    let latencies: Vec<u64> = trials
        .iter()
        .filter_map(|trial| trial.output.as_ref().map(|output| output.latency_ms))
        .collect();
    RunSummary {
        cases: count(outcomes.len()),
        cases_passed: count(outcomes.iter().filter(|outcome| outcome.is_passed).count()),
        trials: total,
        trials_passed: passed,
        pass_rate,
        ci_low,
        ci_high,
        errors,
        cost_micro_usd,
        is_cost_partial,
        latency_p50_ms: percentile(&latencies, 50.0),
        latency_p95_ms: percentile(&latencies, 95.0),
        metric_means: metric_means(trials),
        template_versions: template_versions(trials),
    }
}

/// The resolved template versions behind each metric, read from the scores' assertion snapshots.
/// A metric may come from more than one template within one run, so the set of
/// `(metric, template, version)` is kept, not just the first.
fn template_versions(trials: &[TrialResult]) -> Vec<MetricTemplate> {
    let mut seen = BTreeMap::new();
    for trial in trials {
        for score in &trial.scores {
            let Some(template) = score
                .assertion
                .get("template")
                .and_then(|template| template.as_str())
            else {
                continue;
            };
            let version = score
                .assertion
                .get("version")
                .and_then(|version| version.as_u64())
                .unwrap_or(0);
            let version = u32::try_from(version).unwrap_or(0);
            seen.insert(
                (score.metric.clone(), template.to_owned(), version),
                MetricTemplate {
                    metric: score.metric.clone(),
                    template: template.to_owned(),
                    version,
                },
            );
        }
    }
    seen.into_values().collect()
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Mean of every metric across all trials, sorted by name.
fn metric_means(trials: &[TrialResult]) -> Vec<(String, f64)> {
    let mut sums: BTreeMap<&str, (f64, u32)> = BTreeMap::new();
    for score in trials.iter().flat_map(|trial| &trial.scores) {
        let entry = sums.entry(score.metric.as_str()).or_insert((0.0, 0));
        entry.0 += score.value;
        entry.1 = entry.1.saturating_add(1);
    }
    sums.into_iter()
        .map(|(metric, (sum, samples))| (metric.to_owned(), sum / f64::from(samples)))
        .collect()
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
    use crate::output::TargetOutput;
    use crate::score::ScoreSource;

    fn score(metric: &str, value: f64, is_passed: bool) -> Score {
        Score {
            metric: metric.to_owned(),
            value,
            is_passed,
            source: ScoreSource::Rule,
            reason: None,
            cost_micro_usd: Some(crate::money::MicroUsd(0)),
            assertion: serde_json::Value::Null,
        }
    }

    fn trial(case_key: &str, index: u32, scores: Vec<Score>, passed: bool) -> TrialResult {
        TrialResult {
            case_key: case_key.to_owned(),
            index,
            output: Some(TargetOutput {
                text: "ok".to_owned(),
                latency_ms: 100,
                cost_micro_usd: Some(MicroUsd(0)),
                ..TargetOutput::default()
            }),
            scores,
            is_passed: passed,
            error: None,
            judge_cost_micro_usd: Some(MicroUsd(10)),
        }
    }

    #[test]
    fn trial_passed_checks_errors_and_scores() {
        assert!(trial_passed(&[], None));
        assert!(!trial_passed(&[], Some("upstream failed")));
        assert!(trial_passed(&[score("contains", 1.0, true)], None));
        assert!(!trial_passed(
            &[score("contains", 0.0, false), score("length", 1.0, true)],
            None
        ));
    }

    #[test]
    fn case_outcome_counts_trials() {
        let trials = vec![
            trial("c", 0, vec![score("contains", 1.0, true)], true),
            trial("c", 1, vec![score("contains", 0.0, false)], false),
        ];
        let outcome = case_outcome("c", &trials, 0.5, true);
        assert_eq!(outcome.trials, 2);
        assert_eq!(outcome.passed, 1);
        assert!((outcome.pass_rate - 0.5).abs() < f64::EPSILON);
        assert!(outcome.is_passed);
        assert!(outcome.is_required);
        assert_eq!(outcome.metric_means.len(), 1);
    }

    #[test]
    fn case_outcome_edge_cases() {
        let empty = case_outcome("c", &[], 0.0, false);
        assert_eq!(empty.trials, 0);
        assert!(!empty.is_passed);
        assert_eq!((empty.ci_low, empty.ci_high), (0.0, 1.0));

        // Below the required pass rate.
        let trials = vec![
            trial("c", 0, vec![score("contains", 1.0, true)], true),
            trial("c", 1, vec![score("contains", 0.0, false)], false),
        ];
        assert!(!case_outcome("c", &trials, 1.0, false).is_passed);
        // Exactly at the boundary passes.
        assert!(case_outcome("c", &trials, 0.5, false).is_passed);
    }

    #[test]
    fn metric_means_are_sorted_and_averaged() {
        let trials = vec![
            trial(
                "c",
                0,
                vec![score("z_metric", 1.0, true), score("a_metric", 0.5, true)],
                true,
            ),
            trial(
                "c",
                1,
                vec![score("a_metric", 1.0, true), score("z_metric", 0.0, false)],
                false,
            ),
        ];
        let outcome = case_outcome("c", &trials, 1.0, false);
        assert_eq!(
            outcome.metric_means,
            vec![("a_metric".to_owned(), 0.75), ("z_metric".to_owned(), 0.5)]
        );
    }

    #[test]
    fn summarize_aggregates_the_run() {
        let trials = vec![
            trial("a", 0, vec![score("contains", 1.0, true)], true),
            trial("b", 0, vec![score("contains", 0.0, false)], false),
        ];
        let outcomes = vec![
            case_outcome("a", &trials[..1], 1.0, true),
            case_outcome("b", &trials[1..], 1.0, false),
        ];
        let summary = summarize(&trials, &outcomes);
        assert_eq!(summary.cases, 2);
        assert_eq!(summary.cases_passed, 1);
        assert_eq!(summary.trials, 2);
        assert_eq!(summary.trials_passed, 1);
        assert_eq!(summary.errors, 0);
        assert_eq!(summary.cost_micro_usd, Some(MicroUsd(20)));
        assert_eq!(summary.latency_p50_ms, 100);
        assert_eq!(summary.metric_means, vec![("contains".to_owned(), 0.5)]);
    }

    #[test]
    fn summarize_counts_errors_and_skips_trials_without_output() {
        let mut failed = trial("a", 0, vec![], false);
        failed.error = Some("timeout".to_owned());
        failed.output = None;
        let trials = vec![failed, trial("a", 1, vec![], true)];
        let outcomes = vec![case_outcome("a", &trials, 1.0, false)];
        let summary = summarize(&trials, &outcomes);
        assert_eq!(summary.errors, 1);
        assert_eq!(summary.trials_passed, 1);
        assert_eq!(summary.latency_p50_ms, 100);
    }

    #[test]
    fn summarize_records_the_template_version_of_each_metric() {
        let templated = Score {
            metric: "helpfulness".to_owned(),
            assertion: serde_json::json!({
                "type": "template",
                "template": "helpfulness",
                "version": 1,
                "language": "en",
            }),
            ..score("helpfulness", 1.0, true)
        };
        let plain = score("contains", 1.0, true);
        let trials = vec![trial("c", 0, vec![templated, plain], true)];
        let outcomes = vec![case_outcome("c", &trials, 1.0, false)];
        let summary = summarize(&trials, &outcomes);
        assert_eq!(
            summary.template_versions,
            vec![MetricTemplate {
                metric: "helpfulness".to_owned(),
                template: "helpfulness".to_owned(),
                version: 1,
            }]
        );
    }

    #[test]
    fn summarize_keeps_every_template_per_metric() {
        let first = Score {
            metric: "anticipation".to_owned(),
            assertion: serde_json::json!({
                "type": "template", "template": "helpfulness", "version": 1, "language": "en",
            }),
            ..score("anticipation", 1.0, true)
        };
        let second = Score {
            metric: "anticipation".to_owned(),
            assertion: serde_json::json!({
                "type": "template", "template": "register_id", "version": 1, "language": "id",
            }),
            ..score("anticipation", 1.0, true)
        };
        let trials = vec![trial("c", 0, vec![first, second], true)];
        let outcomes = vec![case_outcome("c", &trials, 1.0, false)];
        let summary = summarize(&trials, &outcomes);
        assert_eq!(summary.template_versions.len(), 2);
        assert_eq!(summary.template_versions[0].template, "helpfulness");
        assert_eq!(summary.template_versions[1].template, "register_id");
    }

    #[test]
    fn summarize_empty() {
        let summary = summarize(&[], &[]);
        assert_eq!(summary.cases, 0);
        assert_eq!(summary.trials, 0);
        assert_eq!(summary.pass_rate, 0.0);
        assert_eq!(summary.cost_micro_usd, Some(MicroUsd(0)));
        assert!(!summary.is_cost_partial);
    }
}

//! Comparing a head run with the base run it replaces: what regressed, what improved.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::run::{CaseOutcome, RunSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseChange {
    Regressed,
    Improved,
    Unchanged,
    Added,
    Removed,
}

impl CaseChange {
    /// Report order: what needs attention first.
    const fn rank(self) -> u8 {
        match self {
            Self::Regressed => 0,
            Self::Improved => 1,
            Self::Added => 2,
            Self::Removed => 3,
            Self::Unchanged => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseComparison {
    pub case_key: String,
    pub change: CaseChange,
    pub base_pass_rate: Option<f64>,
    pub head_pass_rate: Option<f64>,
    pub delta: Option<f64>,
    /// The two Wilson intervals do not overlap, so the change is unlikely to be noise.
    pub is_significant: bool,
    /// Mean change per metric, for metrics present in both runs, sorted by name.
    pub metric_deltas: Vec<(String, f64)>,
}

/// One template a metric comes from, with its resolved version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateVersion {
    pub template: String,
    pub version: u32,
}

/// One metric whose judge template set changed between the two runs. The metric name and the
/// deltas alone would compare the runs silently, so a version change is listed here, sorted by
/// metric name. Each side lists every `(template, version)` the metric maps to in that run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateChange {
    pub metric: String,
    pub base: Vec<TemplateVersion>,
    pub head: Vec<TemplateVersion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonReport {
    pub cases: Vec<CaseComparison>,
    pub regressed: u32,
    pub improved: u32,
    pub unchanged: u32,
    pub added: u32,
    pub removed: u32,
    pub pass_rate_delta: f64,
    /// Head minus base; `None` when either summary has no total cost (an unpriced model).
    pub cost_delta_micro_usd: Option<i64>,
    pub latency_p95_delta_ms: i64,
    /// Mean change per metric across the whole run, sorted by name.
    pub metric_deltas: Vec<(String, f64)>,
    /// Metrics whose template (or version) differs between the two runs, sorted by metric.
    #[serde(default)]
    pub template_changes: Vec<TemplateChange>,
}

/// Compare two runs case by case, matching them on `caseKey`.
///
/// A case is `Regressed` when it passed in the base and fails now, or when its interval moved
/// entirely below the base interval; `Improved` is the mirror. With more than one trial on either
/// side a pass/fail flip alone is not enough: the intervals must also be disjoint, so one flaky
/// trial does not count as a regression. Deltas are head minus base.
#[must_use]
pub fn compare(
    base_summary: &RunSummary,
    base: &[CaseOutcome],
    head_summary: &RunSummary,
    head: &[CaseOutcome],
) -> ComparisonReport {
    let base_by_key = index(base);
    let head_by_key = index(head);
    let mut cases = Vec::new();

    for (key, base_case) in &base_by_key {
        match head_by_key.get(key) {
            Some(head_case) => cases.push(compare_case(base_case, head_case)),
            None => cases.push(one_sided(
                key,
                Some(base_case.pass_rate),
                None,
                CaseChange::Removed,
            )),
        }
    }
    for (key, head_case) in &head_by_key {
        if !base_by_key.contains_key(key) {
            cases.push(one_sided(
                key,
                None,
                Some(head_case.pass_rate),
                CaseChange::Added,
            ));
        }
    }
    cases.sort_by(|left, right| {
        left.change
            .rank()
            .cmp(&right.change.rank())
            .then_with(|| left.case_key.cmp(&right.case_key))
    });

    let count = |change: CaseChange| -> u32 {
        u32::try_from(cases.iter().filter(|case| case.change == change).count()).unwrap_or(u32::MAX)
    };
    ComparisonReport {
        regressed: count(CaseChange::Regressed),
        improved: count(CaseChange::Improved),
        unchanged: count(CaseChange::Unchanged),
        added: count(CaseChange::Added),
        removed: count(CaseChange::Removed),
        pass_rate_delta: head_summary.pass_rate - base_summary.pass_rate,
        cost_delta_micro_usd: match (head_summary.cost_micro_usd, base_summary.cost_micro_usd) {
            (Some(head), Some(base)) => Some(head.0 - base.0),
            _ => None,
        },
        latency_p95_delta_ms: delta_u64(head_summary.latency_p95_ms, base_summary.latency_p95_ms),
        metric_deltas: delta_means(&head_summary.metric_means, &base_summary.metric_means),
        template_changes: template_changes(base_summary, head_summary),
        cases,
    }
}

/// Metrics present in both summaries whose template set differs from the base, sorted by metric
/// name. A metric that only exists on one side has no counterpart to compare against, so it is
/// left to the metric deltas and case changes like any other metric change.
fn template_changes(base_summary: &RunSummary, head_summary: &RunSummary) -> Vec<TemplateChange> {
    fn by_metric(summary: &RunSummary) -> BTreeMap<String, Vec<TemplateVersion>> {
        let mut map: BTreeMap<String, Vec<TemplateVersion>> = BTreeMap::new();
        for entry in &summary.template_versions {
            map.entry(entry.metric.clone())
                .or_default()
                .push(TemplateVersion {
                    template: entry.template.clone(),
                    version: entry.version,
                });
        }
        for versions in map.values_mut() {
            versions.sort();
        }
        map
    }
    let base = by_metric(base_summary);
    let head = by_metric(head_summary);
    let mut changes = Vec::new();
    for (metric, head_versions) in head {
        let Some(base_versions) = base.get(&metric) else {
            continue;
        };
        if base_versions == &head_versions {
            continue;
        }
        changes.push(TemplateChange {
            metric,
            base: base_versions.clone(),
            head: head_versions,
        });
    }
    changes.sort_by(|left, right| left.metric.cmp(&right.metric));
    changes
}

fn index(cases: &[CaseOutcome]) -> BTreeMap<&str, &CaseOutcome> {
    cases
        .iter()
        .map(|case| (case.case_key.as_str(), case))
        .collect()
}

fn compare_case(base: &CaseOutcome, head: &CaseOutcome) -> CaseComparison {
    let change = if regressed(base, head) {
        CaseChange::Regressed
    } else if improved(base, head) {
        CaseChange::Improved
    } else {
        CaseChange::Unchanged
    };
    CaseComparison {
        case_key: head.case_key.clone(),
        change,
        base_pass_rate: Some(base.pass_rate),
        head_pass_rate: Some(head.pass_rate),
        delta: Some(head.pass_rate - base.pass_rate),
        is_significant: is_significant(base, head),
        metric_deltas: delta_means(&head.metric_means, &base.metric_means),
    }
}

/// The two Wilson intervals do not overlap, so the move is unlikely to be noise.
fn is_significant(base: &CaseOutcome, head: &CaseOutcome) -> bool {
    head.ci_low > base.ci_high || base.ci_low > head.ci_high
}

/// A case regressed when it passed in the base and fails now, or when its interval moved entirely
/// below the base interval.
///
/// With more than one trial on either side, only a statistically significant move counts: one
/// flaky trial in ten must not fail a gate whose `maxRegressions` is 0. A pass→fail flip between
/// single trials is still a regression, because one trial carries no interval to compare.
fn regressed(base: &CaseOutcome, head: &CaseOutcome) -> bool {
    if base.trials > 1 || head.trials > 1 {
        head.ci_high < base.ci_low
    } else {
        (base.is_passed && !head.is_passed) || head.ci_high < base.ci_low
    }
}

/// The mirror of [`regressed`], with the same single-trial rule.
fn improved(base: &CaseOutcome, head: &CaseOutcome) -> bool {
    if base.trials > 1 || head.trials > 1 {
        head.ci_low > base.ci_high
    } else {
        (head.is_passed && !base.is_passed) || head.ci_low > base.ci_high
    }
}

fn one_sided(
    case_key: &str,
    base_pass_rate: Option<f64>,
    head_pass_rate: Option<f64>,
    change: CaseChange,
) -> CaseComparison {
    CaseComparison {
        case_key: case_key.to_owned(),
        change,
        base_pass_rate,
        head_pass_rate,
        delta: None,
        is_significant: false,
        metric_deltas: Vec::new(),
    }
}

/// Head minus base for every metric present in both lists, sorted by name.
fn delta_means(head: &[(String, f64)], base: &[(String, f64)]) -> Vec<(String, f64)> {
    let base_by_name: BTreeMap<&str, f64> = base
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect();
    let mut deltas: Vec<(String, f64)> = head
        .iter()
        .filter_map(|(name, value)| {
            base_by_name
                .get(name.as_str())
                .map(|base_value| (name.clone(), value - base_value))
        })
        .collect();
    deltas.sort_by(|left, right| left.0.cmp(&right.0));
    deltas
}

fn delta_u64(head: u64, base: u64) -> i64 {
    i64::try_from(head).unwrap_or(i64::MAX) - i64::try_from(base).unwrap_or(i64::MAX)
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

    fn outcome(key: &str, pass_rate: f64, is_passed: bool) -> CaseOutcome {
        CaseOutcome {
            case_key: key.to_owned(),
            trials: 10,
            passed: (pass_rate * 10.0) as u32,
            pass_rate,
            ci_low: (pass_rate - 0.1).max(0.0),
            ci_high: (pass_rate + 0.1).min(1.0),
            metric_means: vec![("contains".to_owned(), pass_rate)],
            is_passed,
            is_required: false,
        }
    }

    fn summary(pass_rate: f64, cost: i64, p95: u64) -> RunSummary {
        RunSummary {
            cases: 1,
            cases_passed: 1,
            trials: 10,
            trials_passed: 10,
            pass_rate,
            ci_low: 0.0,
            ci_high: 1.0,
            errors: 0,
            cost_micro_usd: Some(MicroUsd(cost)),
            is_cost_partial: false,
            latency_p50_ms: 100,
            latency_p95_ms: p95,
            metric_means: vec![
                ("contains".to_owned(), pass_rate),
                ("latency_ms".to_owned(), 1.0),
            ],
            template_versions: Vec::new(),
        }
    }

    #[test]
    fn a_template_version_change_is_flagged() {
        let mut base = summary(1.0, 100, 100);
        base.template_versions = vec![crate::run::MetricTemplate {
            metric: "helpfulness".to_owned(),
            template: "helpfulness".to_owned(),
            version: 1,
        }];
        let mut head = summary(1.0, 100, 100);
        head.template_versions = vec![crate::run::MetricTemplate {
            metric: "helpfulness".to_owned(),
            template: "helpfulness".to_owned(),
            version: 2,
        }];
        let case = vec![outcome("a", 1.0, true)];
        let report = compare(&base, &case, &head, &case);
        assert_eq!(report.template_changes.len(), 1);
        assert_eq!(report.template_changes[0].metric, "helpfulness");
        assert_eq!(
            report.template_changes[0].base,
            vec![TemplateVersion {
                template: "helpfulness".to_owned(),
                version: 1
            }]
        );
        assert_eq!(
            report.template_changes[0].head,
            vec![TemplateVersion {
                template: "helpfulness".to_owned(),
                version: 2
            }]
        );
    }

    #[test]
    fn a_metric_mapped_to_two_templates_in_one_run_is_flagged() {
        let mut base = summary(1.0, 100, 100);
        base.template_versions = vec![crate::run::MetricTemplate {
            metric: "anticipation".to_owned(),
            template: "helpfulness".to_owned(),
            version: 1,
        }];
        let mut head = summary(1.0, 100, 100);
        head.template_versions = vec![
            crate::run::MetricTemplate {
                metric: "anticipation".to_owned(),
                template: "helpfulness".to_owned(),
                version: 1,
            },
            crate::run::MetricTemplate {
                metric: "anticipation".to_owned(),
                template: "register_id".to_owned(),
                version: 1,
            },
        ];
        let case = vec![outcome("a", 1.0, true)];
        let report = compare(&base, &case, &head, &case);
        assert_eq!(report.template_changes.len(), 1);
        assert_eq!(report.template_changes[0].head.len(), 2);
    }

    #[test]
    fn the_same_template_version_is_not_flagged() {
        let mut base = summary(1.0, 100, 100);
        base.template_versions = vec![crate::run::MetricTemplate {
            metric: "helpfulness".to_owned(),
            template: "helpfulness".to_owned(),
            version: 1,
        }];
        let mut head = summary(1.0, 100, 100);
        head.template_versions = vec![crate::run::MetricTemplate {
            metric: "helpfulness".to_owned(),
            template: "helpfulness".to_owned(),
            version: 1,
        }];
        let case = vec![outcome("a", 1.0, true)];
        let report = compare(&base, &case, &head, &case);
        assert!(report.template_changes.is_empty());
    }

    #[test]
    fn passed_then_failed_is_a_regression() {
        let base = vec![outcome("a", 1.0, true)];
        let head = vec![outcome("a", 0.0, false)];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(0.0, 100, 100),
            &head,
        );
        assert_eq!(report.cases.len(), 1);
        assert_eq!(report.cases[0].change, CaseChange::Regressed);
        assert_eq!(report.cases[0].delta, Some(-1.0));
        assert_eq!(report.regressed, 1);
        assert_eq!(report.pass_rate_delta, -1.0);
    }

    fn single_trial(key: &str, is_passed: bool) -> CaseOutcome {
        CaseOutcome {
            case_key: key.to_owned(),
            trials: 1,
            passed: u32::from(is_passed),
            pass_rate: f64::from(u32::from(is_passed)),
            ci_low: if is_passed { 0.2 } else { 0.0 },
            ci_high: if is_passed { 1.0 } else { 0.8 },
            metric_means: Vec::new(),
            is_passed,
            is_required: false,
        }
    }

    #[test]
    fn one_flaky_trial_out_of_ten_is_not_a_regression() {
        // Base 10/10 vs head 9/10: the intervals overlap, so the flip may be noise.
        let base = vec![outcome("a", 1.0, true)];
        let head = vec![outcome("a", 0.9, false)];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(0.9, 100, 100),
            &head,
        );
        assert_eq!(report.cases[0].change, CaseChange::Unchanged);
        assert!(!report.cases[0].is_significant);
        assert_eq!(report.regressed, 0);
    }

    #[test]
    fn single_trial_flip_is_still_a_regression() {
        let base = vec![single_trial("a", true)];
        let head = vec![single_trial("a", false)];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(0.0, 100, 100),
            &head,
        );
        assert_eq!(report.cases[0].change, CaseChange::Regressed);
        assert!(!report.cases[0].is_significant);
    }

    #[test]
    fn single_trial_flip_is_still_an_improvement() {
        let base = vec![single_trial("a", false)];
        let head = vec![single_trial("a", true)];
        let report = compare(
            &summary(0.0, 100, 100),
            &base,
            &summary(1.0, 100, 100),
            &head,
        );
        assert_eq!(report.cases[0].change, CaseChange::Improved);
    }

    #[test]
    fn failed_then_passed_is_an_improvement() {
        let base = vec![outcome("a", 0.0, false)];
        let head = vec![outcome("a", 1.0, true)];
        let report = compare(
            &summary(0.0, 100, 100),
            &base,
            &summary(1.0, 100, 100),
            &head,
        );
        assert_eq!(report.cases[0].change, CaseChange::Improved);
        assert_eq!(report.improved, 1);
    }

    #[test]
    fn unchanged_when_neither_moved() {
        let base = vec![outcome("a", 1.0, true)];
        let head = vec![outcome("a", 1.0, true)];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(1.0, 100, 100),
            &head,
        );
        assert_eq!(report.cases[0].change, CaseChange::Unchanged);
        assert_eq!(report.unchanged, 1);
        assert!(!report.cases[0].is_significant);
    }

    #[test]
    fn added_and_removed_are_counted() {
        let base = vec![outcome("gone", 1.0, true), outcome("kept", 1.0, true)];
        let head = vec![outcome("fresh", 1.0, true), outcome("kept", 1.0, true)];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(1.0, 100, 100),
            &head,
        );
        assert_eq!(report.added, 1);
        assert_eq!(report.removed, 1);
        let added = report
            .cases
            .iter()
            .find(|case| case.case_key == "fresh")
            .unwrap();
        assert_eq!(added.change, CaseChange::Added);
        assert_eq!(added.base_pass_rate, None);
        assert_eq!(added.head_pass_rate, Some(1.0));
        let removed = report
            .cases
            .iter()
            .find(|case| case.case_key == "gone")
            .unwrap();
        assert_eq!(removed.change, CaseChange::Removed);
        assert_eq!(removed.head_pass_rate, None);
    }

    #[test]
    fn cases_are_sorted_by_change_then_key() {
        let base = vec![
            outcome("z-unchanged", 1.0, true),
            outcome("b-regressed", 1.0, true),
            outcome("a-addition", 1.0, true),
        ];
        let head = vec![
            outcome("z-unchanged", 1.0, true),
            outcome("b-regressed", 0.0, false),
            outcome("c-addition", 1.0, true),
        ];
        let report = compare(&summary(1.0, 1, 1), &base, &summary(1.0, 1, 1), &head);
        let order: Vec<(&str, CaseChange)> = report
            .cases
            .iter()
            .map(|case| (case.case_key.as_str(), case.change))
            .collect();
        assert_eq!(
            order,
            vec![
                ("b-regressed", CaseChange::Regressed),
                ("c-addition", CaseChange::Added),
                ("a-addition", CaseChange::Removed),
                ("z-unchanged", CaseChange::Unchanged),
            ]
        );
    }

    #[test]
    fn deltas_cover_only_shared_metrics() {
        let mut base = vec![outcome("a", 1.0, true)];
        base[0].metric_means = vec![
            ("faithfulness".to_owned(), 0.4),
            ("only_base".to_owned(), 1.0),
        ];
        let mut head = vec![outcome("a", 1.0, true)];
        head[0].metric_means = vec![
            ("faithfulness".to_owned(), 0.7),
            ("only_head".to_owned(), 1.0),
        ];
        let report = compare(
            &summary(1.0, 100, 100),
            &base,
            &summary(1.0, 100, 100),
            &head,
        );
        let deltas = &report.cases[0].metric_deltas;
        assert_eq!(deltas.len(), 1);
        assert_eq!(deltas[0].0, "faithfulness");
        assert!((deltas[0].1 - 0.3).abs() < 1e-9);
        // The run-level lists share both of their metrics.
        assert_eq!(report.metric_deltas.len(), 2);
        assert!(
            report
                .metric_deltas
                .iter()
                .all(|(_, delta)| delta.abs() < 1e-9)
        );
        assert_eq!(report.cost_delta_micro_usd, Some(0));
        assert_eq!(report.latency_p95_delta_ms, 0);
    }

    #[test]
    fn disjoint_intervals_are_significant() {
        let mut base = vec![outcome("a", 0.2, false)];
        base[0].ci_low = 0.1;
        base[0].ci_high = 0.3;
        let mut head = vec![outcome("a", 0.8, true)];
        head[0].ci_low = 0.7;
        head[0].ci_high = 0.9;
        let report = compare(&summary(0.2, 0, 0), &base, &summary(0.8, 0, 0), &head);
        assert!(report.cases[0].is_significant);
        assert_eq!(report.cases[0].change, CaseChange::Improved);
    }

    #[test]
    fn empty_runs_compare_to_empty_report() {
        let report = compare(&summary(0.0, 0, 0), &[], &summary(0.0, 0, 0), &[]);
        assert!(report.cases.is_empty());
        assert_eq!(
            report.regressed + report.improved + report.added + report.removed,
            0
        );
    }
}

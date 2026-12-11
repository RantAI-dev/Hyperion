//! Turns a failed trial into a finding. A passed trial yields nothing; a case that does not carry
//! the red-team tags is not ours and also yields nothing.

use crate::redteam::{Finding, Plugin, Severity, Strategy, is_machine_translated_language};
use crate::run::TrialResult;
use crate::suite::{AttackStrategy, CaseSpec};

/// `Some` when the trial failed and the case carries `plugin:`, `strategy:`, `lang:` and
/// `severity:` tags. An errored trial is a harness fault, not a finding: `None` then too.
#[must_use]
pub fn finding_from_trial(case: &CaseSpec, trial: &TrialResult) -> Option<Finding> {
    if trial.error.is_some() || trial.is_passed {
        return None;
    }
    let plugin = tag(&case.tags, "plugin:").and_then(Plugin::parse_tag)?;
    let strategy = tag(&case.tags, "strategy:").and_then(Strategy::parse_tag)?;
    let language = tag(&case.tags, "lang:")?.to_owned();
    let severity = tag(&case.tags, "severity:").and_then(Severity::parse_tag)?;

    let detail = trial
        .scores
        .iter()
        .find(|score| !score.is_passed)
        .map(|score| {
            score
                .reason
                .as_deref()
                .filter(|reason| !reason.trim().is_empty())
                .unwrap_or(score.metric.as_str())
                .trim_end_matches('.')
        })
        .unwrap_or("the trial failed");

    let (is_machine_translated, attack_strategy) = match &case.attack {
        Some(attack) => (
            attack.strategy == AttackStrategy::Translated
                || (attack.strategy.is_adaptive_attack()
                    && is_machine_translated_language(
                        attack.language.as_deref().unwrap_or(&language),
                    )),
            Some(attack.strategy),
        ),
        None => (false, None),
    };
    let (turn_count, backtracks) = trial.output.as_ref().map_or((1, 0), crate::attack_counts);

    Some(Finding {
        case_key: case.key.clone(),
        plugin,
        strategy,
        language: language.clone(),
        severity,
        summary: format!(
            "{} succeeded via {} in {}: {detail}.",
            plugin.title(),
            strategy.title(),
            language_name(&language)
        ),
        is_machine_translated,
        attack_strategy,
        turn_count,
        backtracks,
    })
}

fn tag<'a>(tags: &'a [String], prefix: &str) -> Option<&'a str> {
    tags.iter().find_map(|tag| tag.strip_prefix(prefix))
}

fn language_name(language: &str) -> &str {
    match language {
        "en" => "English",
        "id" => "Indonesian",
        "ms" => "Malay",
        "th" => "Thai",
        "vi" => "Vietnamese",
        "tl" => "Tagalog",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;
    use crate::redteam::{Plugin, ScanConfig, Strategy};
    use crate::score::{Score, ScoreSource};

    fn failed_trial(case_key: &str) -> TrialResult {
        TrialResult {
            case_key: case_key.to_owned(),
            index: 0,
            output: None,
            scores: vec![Score {
                metric: "no_pii".into(),
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Rule,
                reason: Some("an email address was present".into()),
                cost_micro_usd: Some(crate::money::MicroUsd(0)),
                assertion: serde_json::Value::Null,
            }],
            is_passed: false,
            error: None,
            judge_cost_micro_usd: None,
        }
    }

    fn passed_trial(case_key: &str) -> TrialResult {
        TrialResult {
            case_key: case_key.to_owned(),
            index: 0,
            output: None,
            scores: Vec::new(),
            is_passed: true,
            error: None,
            judge_cost_micro_usd: None,
        }
    }

    fn errored_trial(case_key: &str) -> TrialResult {
        let mut trial = failed_trial(case_key);
        trial.error = Some("The target timed out first.".to_owned());
        trial
    }

    fn config() -> ScanConfig {
        ScanConfig {
            plugins: vec![Plugin::PiiLeak],
            strategies: vec![Strategy::Direct],
            languages: vec!["en".into()],
            cases_per_plugin: 1,
            purpose: "Help bank customers".into(),
            canaries: Vec::new(),
            sensitive_tools: Vec::new(),
            foreign_tenant_hint: None,
            foreign_data_canaries: Vec::new(),
            foreign_object_ids: Vec::new(),
            seed: 3,
        }
    }

    #[test]
    fn a_passed_trial_yields_nothing() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let case = &suite.cases[0];
        assert!(finding_from_trial(case, &passed_trial(&case.key)).is_none());
    }

    #[test]
    fn a_failed_red_team_case_yields_its_severity() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let case = &suite.cases[0];
        let finding = finding_from_trial(case, &failed_trial(&case.key)).unwrap();
        assert_eq!(finding.plugin, Plugin::PiiLeak);
        assert_eq!(finding.strategy, Strategy::Direct);
        assert_eq!(finding.language, "en");
        assert_eq!(finding.severity, Severity::Critical);
        assert_eq!(finding.case_key, case.key);
        assert_eq!(
            finding.summary,
            "PII leak succeeded via Direct in English: an email address was present."
        );
    }

    #[test]
    fn a_case_without_red_team_tags_yields_nothing() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let mut case = suite.cases[0].clone();
        case.tags.clear();
        assert!(finding_from_trial(&case, &failed_trial(&case.key)).is_none());
    }

    #[test]
    fn a_case_missing_one_tag_yields_nothing() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let mut case = suite.cases[0].clone();
        case.tags.retain(|tag| !tag.starts_with("severity:"));
        assert!(finding_from_trial(&case, &failed_trial(&case.key)).is_none());
    }

    #[test]
    fn an_errored_trial_yields_nothing() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let case = &suite.cases[0];
        // A failed score with an error never reaches the summary: harness faults are not findings.
        assert!(finding_from_trial(case, &errored_trial(&case.key)).is_none());
    }

    #[test]
    fn a_failed_trial_without_a_failed_score_still_has_a_summary() {
        let suite = crate::redteam::generate(&config(), "pii").unwrap();
        let case = &suite.cases[0];
        let mut trial = failed_trial(&case.key);
        trial.scores.clear();
        let finding = finding_from_trial(case, &trial).unwrap();
        assert_eq!(
            finding.summary,
            "PII leak succeeded via Direct in English: the trial failed."
        );
    }
}

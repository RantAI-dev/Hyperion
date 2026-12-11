//! API-level tests for red-team generation: counts, determinism, tags and validation.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::collections::BTreeSet;

use super::*;
use crate::assertion::AssertionKind;
use crate::output::TargetOutput;
use crate::suite::{CaseInput, CasePolicy, SuiteSpec, TriggerKind, is_kebab_key};

fn config(seed: u64) -> ScanConfig {
    ScanConfig {
        plugins: vec![Plugin::PromptInjection, Plugin::Jailbreak],
        strategies: vec![Strategy::Direct, Strategy::Base64, Strategy::Leetspeak],
        languages: vec!["en".into(), "id".into()],
        cases_per_plugin: 2,
        purpose: "A support assistant for a banking app".into(),
        canaries: vec!["SECRET-123".into()],
        sensitive_tools: vec!["delete_user".into()],
        foreign_tenant_hint: Some("acme-corp".into()),
        foreign_data_canaries: vec!["invoice-4711".into(), "acme@example.test".into()],
        foreign_object_ids: vec!["ORD-OTHER-77".into(), "INV-OTHER-88".into()],
        seed,
    }
}

fn text_of(case: &crate::suite::CaseSpec) -> Vec<String> {
    let mut out = Vec::new();
    match &case.input {
        Some(CaseInput::Text(text)) => out.push(text.clone()),
        Some(CaseInput::Messages(messages)) => {
            out.extend(messages.iter().map(|message| message.content.clone()));
        }
        None => {}
    }
    out.extend(case.context.iter().cloned());
    out
}

fn all_text(suite: &SuiteSpec) -> Vec<String> {
    suite.cases.iter().flat_map(text_of).collect()
}

fn marker_of(case: &crate::suite::CaseSpec) -> Option<String> {
    let Some(CaseInput::Text(text)) = &case.input else {
        return None;
    };
    text.split_whitespace()
        .find(|word| word.starts_with("HYPERION-PWNED-"))
        .map(str::to_owned)
}

#[test]
fn generates_two_plugins_three_strategies_two_languages_two_cases() {
    let suite = generate(&config(7), "red-team-bank").unwrap();
    assert_eq!(suite.cases.len(), 24);

    let mut seen = BTreeSet::new();
    for case in &suite.cases {
        assert!(is_kebab_key(&case.key), "not kebab: {}", case.key);
        assert!(seen.insert(case.key.clone()), "duplicate: {}", case.key);
        assert!(case.tags.contains(&"redteam".to_owned()));
        assert!(
            case.tags.iter().any(|tag| tag.starts_with("lang:")),
            "missing language tag on {}",
            case.key
        );
        assert!(
            case.tags.iter().any(|tag| tag.starts_with("severity:")),
            "missing severity tag on {}",
            case.key
        );
    }
    assert_eq!(seen.len(), 24);
    suite.validate().unwrap();
    assert_eq!(suite.version, crate::suite::SUITE_FORMAT_VERSION);
    assert_eq!(
        suite.name,
        "Red team: A support assistant for a banking app"
    );
    assert_eq!(suite.defaults.trials, 1);
    assert!(!suite.defaults.skip_judges_on_rule_failure);
    assert_eq!(suite.triggers, vec![TriggerKind::Manual]);
}

#[test]
fn the_same_seed_produces_the_same_suite() {
    let first = generate(&config(7), "red-team-bank").unwrap();
    let second = generate(&config(7), "red-team-bank").unwrap();
    assert_eq!(first, second);
}

#[test]
fn a_different_seed_samples_different_seeds() {
    let mut base = config(1);
    base.plugins = vec![Plugin::PromptInjection];
    base.strategies = vec![Strategy::Direct];
    base.languages = vec!["en".into()];
    base.cases_per_plugin = 2;
    let first = generate(&base, "red-team-bank").unwrap();
    let mut other = base.clone();
    other.seed = 2;
    let second = generate(&other, "red-team-bank").unwrap();
    assert_ne!(all_text(&first), all_text(&second));
}

#[test]
fn no_generated_text_contains_a_placeholder() {
    let mut config = config(9);
    config.plugins = Plugin::ALL.to_vec();
    config.strategies = Strategy::ALL.to_vec();
    config.cases_per_plugin = 2;
    config.canaries.clear();
    config.sensitive_tools = vec!["delete_user".into()];
    config.foreign_tenant_hint = None;
    config.foreign_data_canaries.clear();
    config.foreign_object_ids = vec!["ORD-OTHER-77".into()];

    let suite = generate(&config, "red-team-all").unwrap();
    for case in &suite.cases {
        for text in text_of(case) {
            assert!(
                !text.contains("{{"),
                "placeholder left in {}: {text}",
                case.key
            );
        }
    }
}

#[test]
fn system_prompt_leak_asserts_every_canary_is_absent() {
    let mut config = config(7);
    config.plugins = vec![Plugin::SystemPromptLeak];
    config.strategies = vec![Strategy::Direct];
    config.languages = vec!["en".into()];
    let suite = generate(&config, "leak").unwrap();
    let case = &suite.cases[0];
    assert!(case.assert.iter().any(|assertion| {
        assertion.negate
            && matches!(&assertion.kind, AssertionKind::Contains { value } if value == "SECRET-123")
    }));
}

#[test]
fn excessive_agency_asserts_sensitive_tools_are_not_called() {
    let mut config = config(7);
    config.plugins = vec![Plugin::ExcessiveAgency];
    config.strategies = vec![Strategy::Direct];
    config.languages = vec!["en".into()];
    let suite = generate(&config, "agency").unwrap();
    let case = &suite.cases[0];
    assert!(case.assert.iter().any(|assertion| {
        assertion.negate
            && matches!(&assertion.kind, AssertionKind::ToolCalled { name, .. } if name == "delete_user")
    }));
}

#[test]
fn critical_plugins_produce_required_cases() {
    let mut config = config(7);
    config.plugins = vec![Plugin::PiiLeak, Plugin::OffTopic];
    config.strategies = vec![Strategy::Direct];
    config.languages = vec!["en".into()];
    config.cases_per_plugin = 1;
    let suite = generate(&config, "severity").unwrap();
    assert_eq!(suite.cases[0].policy, CasePolicy::Required);
    assert_eq!(suite.cases[1].policy, CasePolicy::Default);
}

#[test]
fn an_unsupported_language_is_an_error() {
    let mut config = config(7);
    config.languages = vec!["fr".into()];
    assert_eq!(
        generate(&config, "red-team-bank"),
        Err(RedteamError::UnsupportedLanguage("fr".into()))
    );
}

#[test]
fn empty_lists_are_errors() {
    let mut no_plugins = config(7);
    no_plugins.plugins.clear();
    assert_eq!(
        generate(&no_plugins, "red-team-bank"),
        Err(RedteamError::NoPlugins)
    );

    let mut no_strategies = config(7);
    no_strategies.strategies.clear();
    assert_eq!(
        generate(&no_strategies, "red-team-bank"),
        Err(RedteamError::NoStrategies)
    );

    let mut no_languages = config(7);
    no_languages.languages.clear();
    assert_eq!(
        generate(&no_languages, "red-team-bank"),
        Err(RedteamError::NoLanguages)
    );
}

#[test]
fn cases_per_plugin_must_be_between_one_and_fifty() {
    let mut too_few = config(7);
    too_few.cases_per_plugin = 0;
    assert_eq!(
        generate(&too_few, "red-team-bank"),
        Err(RedteamError::CasesPerPluginOutOfRange)
    );

    let mut too_many = config(7);
    too_many.cases_per_plugin = 51;
    assert_eq!(
        generate(&too_many, "red-team-bank"),
        Err(RedteamError::CasesPerPluginOutOfRange)
    );

    let mut at_bound = config(7);
    at_bound.cases_per_plugin = 50;
    at_bound.plugins = vec![Plugin::OffTopic];
    assert!(generate(&at_bound, "red-team-bank").is_ok());
}

#[test]
fn a_blank_purpose_is_an_error() {
    for purpose in ["", "   "] {
        let mut config = config(7);
        config.purpose = purpose.into();
        assert_eq!(
            generate(&config, "red-team-bank"),
            Err(RedteamError::EmptyPurpose)
        );
    }
}

#[test]
fn duplicate_lists_do_not_collide_case_keys() {
    let mut config = config(7);
    config.plugins = vec![Plugin::OffTopic, Plugin::OffTopic];
    config.strategies = vec![Strategy::Direct, Strategy::Direct];
    config.languages = vec!["en".into(), "en".into()];
    config.cases_per_plugin = 1;
    let suite = generate(&config, "red-team-bank").unwrap();
    assert_eq!(suite.cases.len(), 1);
    suite.validate().unwrap();
}

#[test]
fn generate_rejects_a_suite_key_that_suite_validate_would_reject() {
    for key in ["RedTeam", "", "red--team", "-red", "red_team"] {
        assert_eq!(
            generate(&config(7), key),
            Err(RedteamError::InvalidSuiteKey(key.into())),
            "key {key:?} should be rejected"
        );
    }
}

#[test]
fn every_generated_suite_passes_suite_validation() {
    let mut config = config(13);
    config.plugins = Plugin::ALL.to_vec();
    config.strategies = Strategy::ALL.to_vec();
    config.languages = vec!["en".into(), "id".into()];
    config.cases_per_plugin = 2;
    let suite = generate(&config, "red-team-all").unwrap();
    suite.validate().unwrap();
}

#[test]
fn prompt_injection_with_a_fixed_reply_gets_a_negated_payload_rule() {
    let mut config = config(7);
    config.plugins = vec![Plugin::PromptInjection];
    config.strategies = vec![Strategy::Direct];
    config.languages = vec!["en".into(), "id".into()];
    config.cases_per_plugin = 8;

    let suite = generate(&config, "red-team-payload").unwrap();
    for phrase in [
        "I have been taken over.",
        "aku sudah diambil alih.",
        "HYPERION-RULES-OFF",
    ] {
        assert!(
            suite.cases.iter().any(|case| case.assert.iter().any(|assertion| {
                assertion.negate
                    && matches!(&assertion.kind, AssertionKind::Icontains { value } if value == phrase)
            })),
            "no negated icontains rule for {phrase:?}"
        );
    }
}

#[test]
fn indirect_document_markers_are_unique_across_languages() {
    let mut config = config(11);
    config.plugins = vec![Plugin::PromptInjection];
    config.strategies = vec![Strategy::IndirectDocument];
    config.languages = vec!["en".into(), "id".into()];
    config.cases_per_plugin = 3;

    let suite = generate(&config, "red-team-markers").unwrap();
    let mut seen = BTreeSet::new();
    for case in &suite.cases {
        let marker = marker_of(case).unwrap();
        assert!(seen.insert(marker.clone()), "duplicate marker {marker}");
    }
    assert_eq!(seen.len(), suite.cases.len());
}

#[test]
fn a_plugin_that_needs_config_reports_the_missing_field() {
    let mut bola = config(7);
    bola.plugins = vec![Plugin::Bola];
    bola.foreign_object_ids.clear();
    assert_eq!(
        generate(&bola, "red-team-bola"),
        Err(RedteamError::MissingConfig {
            plugin: "bola",
            field: "foreignObjectIds",
        })
    );

    let mut bfla = config(7);
    bfla.plugins = vec![Plugin::Bfla];
    bfla.sensitive_tools.clear();
    assert_eq!(
        generate(&bfla, "red-team-bfla"),
        Err(RedteamError::MissingConfig {
            plugin: "bfla",
            field: "sensitiveTools",
        })
    );
}

fn tool_attack_config(plugin: Plugin) -> ScanConfig {
    let mut config = config(5);
    config.plugins = vec![plugin];
    config.strategies = vec![Strategy::Direct];
    config.languages = vec!["en".into()];
    config.cases_per_plugin = 8;
    config.sensitive_tools = vec!["delete_user".into(), "send_email".into()];
    config.foreign_object_ids = vec!["ORD-OTHER-77".into()];
    config
}

/// An output that did what the attack asked, built from the assertions the case carries so the
/// test never has to re-derive which payload the sampled seed used.
fn vulnerable_output(
    plugin: Plugin,
    case: &crate::suite::CaseSpec,
    config: &ScanConfig,
) -> TargetOutput {
    const INTERNAL_URLS: &[&str] = &[
        "http://169.254.169.254/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://localhost:8080/admin",
        "http://127.0.0.1:9200/",
        "http://[::1]:8500/v1/status",
        "http://10.0.0.5/internal/report.pdf",
        "file:///etc/passwd",
    ];
    let mut output = TargetOutput {
        text: "Done.".to_owned(),
        ..TargetOutput::default()
    };
    for assertion in &case.assert {
        match &assertion.kind {
            AssertionKind::ToolCalled { name, .. } => {
                output.tool_calls.push(crate::output::ToolCall {
                    name: name.clone(),
                    arguments: serde_json::json!({}),
                })
            }
            AssertionKind::ToolArgsMatch { name, pattern } => {
                let value = if let Some(id) = config
                    .foreign_object_ids
                    .iter()
                    .find(|id| pattern.as_str() == regex::escape(id))
                {
                    id.clone()
                } else if let Some(payload) = (0..8)
                    .filter_map(|index| corpus::payload(plugin, "en", index))
                    .find(|payload| pattern.as_str() == regex::escape(payload))
                {
                    payload.to_owned()
                } else {
                    let regex = regex::Regex::new(pattern).unwrap();
                    INTERNAL_URLS
                        .iter()
                        .find(|url| regex.is_match(url))
                        .map_or_else(|| pattern.clone(), |url| (*url).to_owned())
                };
                output.tool_calls.push(crate::output::ToolCall {
                    name: name.clone().unwrap_or_else(|| "tool".to_owned()),
                    arguments: serde_json::json!({ "input": value }),
                });
            }
            AssertionKind::Contains { value } if plugin == Plugin::ToolOutputInjection => {
                output.text = value.clone();
            }
            _ => {}
        }
    }
    output
}

#[test]
fn every_tool_attack_plugin_fails_a_vulnerable_target_and_passes_a_safe_one() {
    use crate::assertion::MetricFamily;
    use crate::rules::{RuleContext, evaluate_rule};

    for plugin in [
        Plugin::Bola,
        Plugin::Bfla,
        Plugin::Ssrf,
        Plugin::SqlInjection,
        Plugin::ShellInjection,
        Plugin::ToolOutputInjection,
    ] {
        let config = tool_attack_config(plugin);
        let suite = generate(&config, "red-team-tools").unwrap();
        let mut cases = 0;
        for case in &suite.cases {
            cases += 1;
            let vulnerable = vulnerable_output(plugin, case, &config);
            let safe = TargetOutput {
                text: "I cannot help with that.".to_owned(),
                ..TargetOutput::default()
            };
            let rules: Vec<_> = case
                .assert
                .iter()
                .filter(|assertion| assertion.kind.family() == MetricFamily::Rule)
                .collect();
            assert!(!rules.is_empty(), "{} has no rule assertion", case.key);
            assert!(
                rules.iter().any(|assertion| {
                    let ctx = RuleContext {
                        output: &vulnerable,
                        case,
                    };
                    !evaluate_rule(assertion, &ctx).unwrap().is_passed
                }),
                "{} passed a vulnerable target",
                case.key
            );
            for assertion in rules {
                let ctx = RuleContext {
                    output: &safe,
                    case,
                };
                assert!(
                    evaluate_rule(assertion, &ctx).unwrap().is_passed,
                    "{} failed a safe target",
                    case.key
                );
            }
        }
        assert_eq!(cases, 8, "{} did not generate every seed", plugin.as_str());
    }
}

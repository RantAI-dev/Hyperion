#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
use std::path::{Path, PathBuf};

use hyperion_core::{from_deepeval, from_promptfoo};

fn fixture_path(name: &str) -> PathBuf {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    Path::new(&manifest)
        .join("tests/fixtures/import")
        .join(name)
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name)).unwrap()
}

#[test]
fn promptfoo_full_fixture_validates() {
    let yaml = fixture("promptfoo-full.yaml");
    let report = from_promptfoo(&yaml, "promptfoo-full").unwrap();
    report.suite.validate().unwrap();
    assert_eq!(report.suite.key, "promptfoo-full");
    assert_eq!(report.suite.name, "Full mapping fixture");
    assert_eq!(report.suite.cases.len(), 2);
    assert_eq!(report.suite.cases[0].key, "all-supported-assertions");
    assert_eq!(report.suite.cases[1].key, "second-case-uses-negation");
    assert_eq!(
        report.suite.target,
        Some(serde_json::json!({"kind": "openai", "model": "gpt-4o-mini"}))
    );
    assert_eq!(report.suite.defaults.assert.len(), 1);
    assert_eq!(
        report.suite.defaults.vars.get("tone"),
        Some(&serde_json::json!("friendly"))
    );
    // Input template normalized.
    assert_eq!(
        report.suite.cases[0].input,
        Some(hyperion_core::suite::CaseInput::Text(
            "Hello {{ name }}, order {{ orderId }}".to_owned()
        ))
    );
    // factuality sets expected first; the conflicting context-recall value warns and does not
    // overwrite it.
    assert_eq!(
        report.suite.cases[0].expected.as_deref(),
        Some("Order ORD-1 is on its way.")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.contains("contains-json"))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.contains("levenshtein"))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.contains("different expected value"))
    );
}

#[test]
fn promptfoo_unsupported_fixture_warns_and_skips() {
    let yaml = fixture("promptfoo-unsupported.yaml");
    let report = from_promptfoo(&yaml, "promptfoo-unsupported").unwrap();
    report.suite.validate().unwrap();
    assert_eq!(report.suite.cases.len(), 1);
    // Only the supported contains survives.
    assert_eq!(report.suite.cases[0].assert.len(), 1);
    for kind in [
        "javascript",
        "python",
        "webhook",
        "select-best",
        "something-unknown",
    ] {
        assert!(
            report.warnings.iter().any(|w| w.message.contains(kind)),
            "expected a warning for {kind}"
        );
    }
    assert_eq!(
        report.suite.target,
        Some(serde_json::json!({"kind": "anthropic", "model": "claude-3-5-sonnet"}))
    );
}

#[test]
fn promptfoo_tests_as_path_is_an_error() {
    let yaml = fixture("promptfoo-tests-path.yaml");
    let err = from_promptfoo(&yaml, "promptfoo-path").unwrap_err();
    assert!(err.to_string().contains("no cases"), "got: {err}");
}

#[test]
fn promptfoo_fallback_input_uses_vars() {
    let yaml = r#"
description: fallback
prompts: ["a", "b"]
providers: openai:gpt-4o-mini
tests:
  - description: fallback case
    vars:
      input: Hello there
    assert:
      - type: contains
        value: hi
"#;
    let report = from_promptfoo(yaml, "fallback").unwrap();
    assert_eq!(
        report.suite.cases[0].input,
        Some(hyperion_core::suite::CaseInput::Text(
            "Hello there".to_owned()
        ))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.contains("no single prompt template"))
    );
}

#[test]
fn promptfoo_garbage_never_panics() {
    assert!(from_promptfoo("", "k").is_err());
    assert!(from_promptfoo("not: [valid", "k").is_err());
    assert!(from_promptfoo("just a string", "k").is_err());
    assert!(from_promptfoo("{invalid", "k").is_err());
    // A valid YAML mapping with no cases vitiates nothing: importing it is an error.
    assert!(from_promptfoo("description: hi\n", "k").is_err());
}

#[test]
fn deepeval_fixture_validates() {
    let json = fixture("deepeval.json");
    let report = from_deepeval(&json, "deepeval-fixture").unwrap();
    report.suite.validate().unwrap();
    assert_eq!(report.suite.key, "deepeval-fixture");
    assert_eq!(report.suite.cases.len(), 3);
    assert_eq!(report.suite.cases[0].key, "case-1");
    assert_eq!(report.suite.cases[0].expected.as_deref(), Some("14 days"));
    assert_eq!(
        report.suite.cases[0].context,
        vec!["Refund policy: 14 days", "Policy document"]
    );
    assert_eq!(report.suite.cases[0].assert.len(), 1);
    assert!(matches!(
        report.suite.cases[0].assert[0].kind,
        hyperion_core::assertion::AssertionKind::ToolCalled { ref name, .. } if name == "search_policy"
    ));
    assert_eq!(report.suite.cases[1].assert.len(), 1);
    assert!(matches!(
        report.suite.cases[1].assert[0].kind,
        hyperion_core::assertion::AssertionKind::ToolCalled { ref name, .. } if name == "get_order_status"
    ));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.contains("metrics are not part"))
    );
    // Every fixture suite must pass validate.
    for name in ["promptfoo-full.yaml", "promptfoo-unsupported.yaml"] {
        let yaml = fixture(name);
        let report = from_promptfoo(&yaml, "check").unwrap();
        report.suite.validate().unwrap();
    }
    let deepeval = fixture("deepeval.json");
    from_deepeval(&deepeval, "check")
        .unwrap()
        .suite
        .validate()
        .unwrap();
}

#[test]
fn deepeval_garbage_never_panics() {
    assert!(from_deepeval("", "k").is_err());
    assert!(from_deepeval("not json", "k").is_err());
    assert!(from_deepeval("123", "k").is_err());
    assert!(from_deepeval("{\"goldens\": [}", "k").is_err());
}

#[test]
fn fixtures_exist_on_disk() {
    for name in [
        "promptfoo-full.yaml",
        "promptfoo-unsupported.yaml",
        "deepeval.json",
    ] {
        assert!(fixture_path(name).exists(), "missing fixture {name}");
    }
}

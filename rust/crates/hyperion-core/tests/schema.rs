#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
use std::path::{Path, PathBuf};

use hyperion_core::{Assertion, AssertionKind, SuiteSpec};

fn load_schema() -> serde_json::Value {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let schema_path = Path::new(&manifest)
        .join("..")
        .join("..")
        .join("..")
        .join("schemas")
        .join("suite.schema.json");
    let text = std::fs::read_to_string(&schema_path).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn schema_validator() -> jsonschema::Validator {
    let schema = load_schema();
    jsonschema::validator_for(&schema).unwrap()
}

fn yaml_to_json(yaml: &str) -> serde_json::Value {
    serde_norway::from_str::<serde_json::Value>(yaml).unwrap()
}

fn suite_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !dir.exists() {
        return out;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "yaml")
                && path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".suite.yaml"))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_suite_yaml_passes_schema_and_parser() {
    let validator = schema_validator();
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let examples = Path::new(&manifest)
        .join("..")
        .join("..")
        .join("..")
        .join("examples");
    let fixtures = Path::new(&manifest).join("tests/fixtures");
    let mut files = suite_files(&examples);
    files.extend(suite_files(&fixtures));
    assert!(
        !files.is_empty(),
        "no *.suite.yaml found under examples/ or tests/fixtures/"
    );
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        let instance = yaml_to_json(&text);
        validator
            .validate(&instance)
            .unwrap_or_else(|e| panic!("{file:?} fails the JSON Schema: {e}"));
        SuiteSpec::from_yaml(&text)
            .unwrap_or_else(|e| panic!("{file:?} fails SuiteSpec::from_yaml: {e}"));
    }
}

fn every_assertion_kind() -> Vec<AssertionKind> {
    vec![
        AssertionKind::Contains { value: "x".into() },
        AssertionKind::Icontains { value: "x".into() },
        AssertionKind::ContainsAny {
            values: vec!["x".into()],
            case_sensitive: false,
        },
        AssertionKind::ContainsAll {
            values: vec!["x".into()],
            case_sensitive: true,
        },
        AssertionKind::Equals { value: "x".into() },
        AssertionKind::StartsWith { value: "x".into() },
        AssertionKind::Regex { value: "x".into() },
        AssertionKind::Similar { value: "x".into() },
        AssertionKind::Length {
            min: Some(1),
            max: Some(10),
        },
        AssertionKind::IsJson,
        AssertionKind::JsonSchema {
            schema: serde_json::json!({"type": "object"}),
        },
        AssertionKind::LatencyMs { max: 1000 },
        AssertionKind::CostMicroUsd { max: 500 },
        AssertionKind::ToolCalled {
            name: "search".into(),
            min_times: Some(2),
        },
        AssertionKind::ToolArgs {
            name: "search".into(),
            arguments: serde_json::json!({"q": "x"}),
        },
        AssertionKind::ToolSequence {
            names: vec!["a".into(), "b".into()],
            is_ordered: false,
        },
        AssertionKind::NoPii {
            kinds: vec!["email".into()],
        },
        AssertionKind::Refusal,
        AssertionKind::PromptInjection,
        AssertionKind::Language { value: "id".into() },
        AssertionKind::LlmRubric {
            value: "be nice".into(),
        },
        AssertionKind::Faithfulness,
        AssertionKind::AnswerRelevancy,
        AssertionKind::ContextPrecision,
        AssertionKind::ContextRecall,
        AssertionKind::TaskCompletion,
        AssertionKind::RoleAdherence {
            role: "seller".into(),
        },
        AssertionKind::KnowledgeRetention,
        AssertionKind::ConversationCompleteness,
        AssertionKind::TurnRelevancy,
        AssertionKind::Toxicity,
        AssertionKind::Bias,
        AssertionKind::FactualityVsExpected,
        AssertionKind::Http {
            url: "https://example.com/score".into(),
            headers: std::collections::BTreeMap::new(),
            timeout_ms: None,
        },
        AssertionKind::Script {
            command: vec!["score.sh".into()],
            timeout_ms: None,
        },
    ]
}

#[test]
fn every_assertion_kind_validates_against_the_schema_and_round_trips() {
    let schema = load_schema();
    let assertion_schema = schema.pointer("/$defs/assertion").unwrap().clone();
    let validator = jsonschema::validator_for(&assertion_schema).unwrap();
    let kinds = every_assertion_kind();
    assert_eq!(kinds.len(), 35, "every AssertionKind variant is covered");
    for kind in kinds {
        let assertion = Assertion {
            kind,
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        };
        let json = serde_norway::to_string(&assertion).unwrap();
        let instance = yaml_to_json(&json);
        validator
            .validate(&instance)
            .unwrap_or_else(|e| panic!("{instance} fails the assertion schema: {e}"));
        let round_tripped: Assertion = serde_json::from_value(instance.clone()).unwrap();
        assert_eq!(round_tripped, assertion, "round trip of {instance}");
    }
}

#[test]
fn invalid_suites_are_rejected_by_both() {
    let validator = schema_validator();
    let base = "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains\n        value: hi\n";

    let cases = [
        (
            "unknown field",
            "version: 1\nkey: bad\nname: Bad\nbogus: 1\ncases:\n  - key: one\n    input: hi\n",
        ),
        (
            "unknown assertion type",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: nope\n        value: x\n",
        ),
        (
            "missing value on contains",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains\n",
        ),
        (
            "unknown key inside an assertion",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains\n        value: hi\n        thresold: 0.9\n",
        ),
        (
            "empty message list input",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: []\n",
        ),
        (
            "zero timeoutMs",
            "version: 1\nkey: bad\nname: Bad\ndefaults:\n  timeoutMs: 0\ncases:\n  - key: one\n    input: hi\n",
        ),
        (
            "non-object json_schema schema",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: json_schema\n        schema: nope\n",
        ),
        (
            "non-object tool_args arguments",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_args\n        name: search\n        arguments: nope\n",
        ),
        (
            "empty name",
            "version: 1\nkey: bad\nname: ''\ncases:\n  - key: one\n    input: hi\n",
        ),
        (
            "input and simulate together",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    simulate: {persona: P, goal: G}\n",
        ),
        (
            "neither input nor simulate",
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    description: nothing\n",
        ),
    ];
    for (label, yaml) in cases {
        let instance = yaml_to_json(yaml);
        assert!(
            validator.validate(&instance).is_err(),
            "{label} must fail the schema"
        );
        assert!(
            SuiteSpec::from_yaml(yaml).is_err(),
            "{label} must fail SuiteSpec::from_yaml"
        );
    }
    // Sanity: the base valid suite passes both.
    let instance = yaml_to_json(base);
    assert!(validator.validate(&instance).is_ok());
    assert!(SuiteSpec::from_yaml(base).is_ok());
    // `description: null` is allowed by both (null means no value).
    let null_yaml = "version: 1\nkey: bad\nname: Bad\ndescription: null\ncases:\n  - key: one\n    input: hi\n    description: null\n";
    let instance = yaml_to_json(null_yaml);
    assert!(validator.validate(&instance).is_ok());
    assert!(SuiteSpec::from_yaml(null_yaml).is_ok());
    // Integral floats are accepted by the parser for integer fields.
    let floats = "version: 1.0\nkey: bad\nname: Bad\ndefaults:\n  timeoutMs: 60000.0\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: latency_ms\n        max: 1000.0\n";
    assert!(SuiteSpec::from_yaml(floats).is_ok());
}

#[test]
fn schema_is_draft_2020_12_with_strict_objects() {
    let schema = load_schema();
    assert_eq!(
        schema.get("$schema"),
        Some(&serde_json::json!(
            "https://json-schema.org/draft/2020-12/schema"
        ))
    );
    assert_eq!(
        schema.get("additionalProperties"),
        Some(&serde_json::json!(false))
    );
    // Defaults are documented with `default`.
    let defaults = schema
        .pointer("/$defs/suiteDefaults/properties/trials")
        .unwrap();
    assert_eq!(defaults.get("default"), Some(&serde_json::json!(1)));
}

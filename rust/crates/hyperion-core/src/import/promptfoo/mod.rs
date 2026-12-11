//! Promptfoo `promptfooconfig.yaml` to Hyperion suite import.
mod assertions;
mod cases;

use std::collections::BTreeMap;

use serde_json::Value;

use crate::suite::{SuiteDefaults, SuiteSpec};

use super::{ImportError, ImportReport, ImportWarning, finish, parse_yaml_value, provider_target};

pub fn from_promptfoo(yaml: &str, suite_key: &str) -> Result<ImportReport, ImportError> {
    let root = parse_yaml_value(yaml)?;
    let obj = match &root {
        Value::Object(map) => map,
        _ => {
            return Err(ImportError::Invalid(
                "promptfoo config must be a YAML mapping".to_owned(),
            ));
        }
    };
    let mut warnings: Vec<ImportWarning> = Vec::new();

    if obj.contains_key("<<") {
        warnings.push(ImportWarning {
            path: "/".to_owned(),
            message: "YAML merge keys (<<) are not expanded and were ignored".to_owned(),
        });
    }
    if obj.contains_key("scenarios") {
        warnings.push(ImportWarning {
            path: "/scenarios".to_owned(),
            message: "promptfoo scenarios do not map to Hyperion cases and were ignored".to_owned(),
        });
    }

    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let suite_name = description.clone().unwrap_or_else(|| suite_key.to_owned());

    let single_prompt = extract_single_prompt(obj, &mut warnings);
    let target = extract_target(obj, &mut warnings);

    let (defaults, default_threshold) = extract_defaults(obj, &mut warnings);

    let cases = cases::extract_cases(
        obj,
        &single_prompt,
        &mut warnings,
        &defaults,
        default_threshold,
    );

    let suite = SuiteSpec {
        version: 1,
        key: suite_key.to_owned(),
        name: suite_name,
        description,
        extends: Vec::new(),
        target,
        judge: None,
        defaults,
        triggers: Vec::new(),
        opt_outs: BTreeMap::new(),
        cases,
    };
    finish(suite, warnings)
}

fn extract_single_prompt(
    obj: &serde_json::Map<String, Value>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<String> {
    let prompts = obj.get("prompts")?;
    let items: Vec<Value> = match prompts {
        Value::String(_) | Value::Object(_) => vec![prompts.clone()],
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let mut usable: Vec<String> = Vec::new();
    for item in &items {
        match item {
            Value::String(s) if s.starts_with("file://") => {
                warnings.push(ImportWarning {
                    path: "/prompts".to_owned(),
                    message: format!(
                        "prompt file \"{s}\" cannot be followed and was ignored; cases need a vars-only input or they are skipped"
                    ),
                });
            }
            Value::String(s) => usable.push(s.clone()),
            _ => {
                warnings.push(ImportWarning {
                    path: "/prompts".to_owned(),
                    message: "a prompt entry is not a plain string and was ignored".to_owned(),
                });
            }
        }
    }
    if usable.len() == 1 {
        usable.into_iter().next()
    } else if usable.len() > 1 {
        warnings.push(ImportWarning {
            path: "/prompts".to_owned(),
            message: format!(
                "promptfoo lists {} plain prompts but Hyperion imports only one template; cases fall back to vars.input",
                usable.len()
            ),
        });
        None
    } else {
        None
    }
}

fn extract_target(
    obj: &serde_json::Map<String, Value>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<Value> {
    let providers = obj.get("providers")?;
    if let Value::Array(items) = providers
        && items.len() > 1
    {
        warnings.push(ImportWarning {
            path: "/providers".to_owned(),
            message: format!(
                "promptfoo lists {} providers; only the first (\"{}\") is used",
                items.len(),
                provider_id_of(providers).unwrap_or_default()
            ),
        });
    }
    let id = provider_id_of(providers)?;
    match provider_target(&id) {
        Some(target) => Some(target),
        None => {
            warnings.push(ImportWarning {
                path: "/providers".to_owned(),
                message: format!(
                    "provider \"{id}\" cannot be mapped to a Hyperion target (expected openai:chat:<model>, openai:<model>, anthropic:messages:<model> or anthropic:<model>) and was ignored"
                ),
            });
            None
        }
    }
}

fn provider_id_of(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => {
            let first = items.first()?;
            match first {
                Value::String(s) => Some(s.clone()),
                Value::Object(map) => map.get("id").and_then(|v| v.as_str()).map(str::to_owned),
                _ => None,
            }
        }
        Value::Object(map) => map.get("id").and_then(|v| v.as_str()).map(str::to_owned),
        _ => None,
    }
}

fn extract_defaults(
    obj: &serde_json::Map<String, Value>,
    warnings: &mut Vec<ImportWarning>,
) -> (SuiteDefaults, Option<f64>) {
    let Some(default_test) = obj.get("defaultTest") else {
        return (SuiteDefaults::default(), None);
    };
    let Some(map) = default_test.as_object() else {
        warnings.push(ImportWarning {
            path: "/defaultTest".to_owned(),
            message: "defaultTest as a file path or string cannot be followed and was ignored"
                .to_owned(),
        });
        return (SuiteDefaults::default(), None);
    };
    for key in map.keys() {
        if !["threshold", "vars", "assert"].contains(&key.as_str()) {
            warnings.push(ImportWarning {
                path: format!("/defaultTest/{key}"),
                message: format!("defaultTest `{key}` does not map to Hyperion and was ignored"),
            });
        }
    }
    let default_threshold = map.get("threshold").and_then(|v| v.as_f64());
    let mut vars = BTreeMap::new();
    if let Some(Value::Object(vars_map)) = map.get("vars") {
        cases::warn_on_vars(vars_map, "/defaultTest/vars", warnings);
        for (k, v) in vars_map {
            vars.insert(k.clone(), v.clone());
        }
    }
    let mut assertions = Vec::new();
    let assert_raws: Vec<&Value> = match map.get("assert") {
        Some(Value::Array(list)) => list.iter().collect(),
        Some(single) => vec![single],
        None => Vec::new(),
    };
    for (i, raw) in assert_raws.iter().enumerate() {
        let path = if map.get("assert").is_some_and(|v| v.is_array()) {
            format!("/defaultTest/assert/{i}")
        } else {
            "/defaultTest/assert".to_owned()
        };
        let mut expected = None;
        if let Some(assertion) = assertions::map_assertion(
            raw,
            &path,
            None,
            default_threshold,
            &mut expected,
            warnings,
            "defaults",
        ) {
            assertions.push(assertion);
        }
        if expected.is_some() {
            warnings.push(ImportWarning {
                path,
                message: "expected output from a defaults assertion was ignored because defaults have no case to attach it to".to_owned(),
            });
        }
    }
    (
        SuiteDefaults {
            assert: assertions,
            vars,
            ..SuiteDefaults::default()
        },
        default_threshold,
    )
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::*;

    fn import(yaml: &str) -> ImportReport {
        from_promptfoo(yaml, "test-suite").unwrap()
    }

    fn has_warning(report: &ImportReport, needle: &str) -> bool {
        report.warnings.iter().any(|w| w.message.contains(needle))
    }

    #[test]
    fn maps_every_supported_type() {
        let yaml = r#"
description: test
prompts:
  - "Hello {{name}}"
providers: openai:chat:gpt-4o
tests:
  - description: checks
    vars:
      name: Ada
    assert:
      - type: contains
        value: hi
      - type: icontains
        value: hi
      - type: contains-any
        value: [a, b]
      - type: contains-all
        value: [a, b]
      - type: equals
        value: exact
      - type: starts-with
        value: pre
      - type: regex
        value: "^a.*$"
      - type: is-json
      - type: similar
        value: hello
        threshold: 0.8
      - type: llm-rubric
        value: be nice
      - type: is-refusal
      - type: answer-relevance
      - type: context-faithfulness
      - type: context-recall
        value: the answer
      - type: context-relevance
      - type: factuality
        value: expected fact
      - type: latency
        threshold: 1000
      - type: cost
        threshold: 0.05
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases.len(), 1);
        let kinds: Vec<&str> = report.suite.cases[0]
            .assert
            .iter()
            .map(|a| a.kind.name())
            .collect();
        assert_eq!(
            kinds,
            vec![
                "contains",
                "icontains",
                "contains_any",
                "contains_all",
                "equals",
                "starts_with",
                "regex",
                "is_json",
                "similar",
                "llm_rubric",
                "refusal",
                "answer_relevancy",
                "faithfulness",
                "context_recall",
                "context_precision",
                "factuality_vs_expected",
                "latency_ms",
                "cost_micro_usd",
            ]
        );
        // context-recall sets expected first; the later factuality value warns instead.
        assert_eq!(
            report.suite.cases[0].expected.as_deref(),
            Some("the answer")
        );
        assert!(has_warning(&report, "different expected value"));
        assert_eq!(
            report.suite.cases[0].input,
            Some(crate::suite::CaseInput::Text("Hello {{ name }}".to_owned()))
        );
        report.suite.validate().unwrap();
    }

    #[test]
    fn not_prefix_negates_binary_rules() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: neg
    assert:
      - type: not-contains
        value: bad
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases[0].assert.len(), 1);
        assert!(report.suite.cases[0].assert[0].negate);
    }

    #[test]
    fn negated_graded_and_judge_assertions_are_skipped_with_warning() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: neg
    assert:
      - type: not-contains-all
        value: [a, b]
      - type: not-similar
        value: hello
      - type: not-llm-rubric
        value: be nice
      - type: contains
        value: ok
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases[0].assert.len(), 1);
        assert!(has_warning(&report, "not-contains-all"));
        assert!(has_warning(&report, "not-similar"));
        assert!(has_warning(&report, "not-llm-rubric"));
    }

    #[test]
    fn levenshtein_is_skipped_with_scale_warning() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: lev
    assert:
      - type: levenshtein
        value: hello
        threshold: 2
      - type: contains
        value: ok
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases[0].assert.len(), 1);
        assert!(has_warning(&report, "levenshtein"));
        assert!(has_warning(&report, "distance"));
    }

    #[test]
    fn similar_warns_about_embedding_vs_characters() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: sim
    assert:
      - type: similar
        value: hello
        threshold: 0.8
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases[0].assert.len(), 1);
        assert!(has_warning(&report, "character"));
    }

    #[test]
    fn weight_warns_and_is_dropped() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: w
    assert:
      - type: contains
        value: hi
        weight: 0
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "weight"));
        assert_eq!(report.suite.cases[0].assert[0].weight, None);
    }

    #[test]
    fn file_prompt_is_skipped_and_case_falls_back_to_vars() {
        let yaml = r#"
prompts: file://prompts/main.txt
providers: openai:gpt-4o
tests:
  - description: fw
    vars:
      input: Hello there
    assert:
      - type: contains
        value: hi
  - description: nopes
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases.len(), 1);
        assert!(has_warning(&report, "file://"));
    }

    #[test]
    fn regex_that_rust_cannot_compile_warns() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: rx
    assert:
      - type: regex
        value: "(?<=lookbehind"
      - type: contains
        value: ok
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "regex"));
    }

    #[test]
    fn list_of_providers_warns_only_first_is_used() {
        let yaml = r#"
prompts: ["hi"]
providers: [openai:gpt-4o, anthropic:claude-3]
tests:
  - description: a
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "only the first"));
    }

    #[test]
    fn default_threshold_reaches_only_judge_assertions() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
defaultTest:
  threshold: 0.9
tests:
  - description: a
    threshold: 0.7
    assert:
      - type: llm-rubric
        value: be nice
      - type: latency
        threshold: 500
      - type: contains
        value: hi
  - description: b
    assert:
      - type: llm-rubric
        value: be nice
      - type: contains
        value: hi
      - type: latency
        threshold: 500
"#;
        let report = import(yaml);
        let first = &report.suite.cases[0].assert;
        assert_eq!(first[0].threshold, Some(0.7));
        // latency never takes the test-level threshold; its own threshold stays the max.
        assert_eq!(first[1].threshold, None);
        let second = &report.suite.cases[1].assert;
        // A test with no test-level threshold inherits the default on judges only.
        assert_eq!(second[0].threshold, Some(0.9));
        assert_eq!(second[1].threshold, None);
        assert_eq!(second[2].threshold, None);
    }

    #[test]
    fn garbage_input_errors_without_panic() {
        assert!(from_promptfoo("not: [valid", "k").is_err());
        assert!(from_promptfoo("", "k").is_err());
        assert!(from_promptfoo("just a string", "k").is_err());
    }

    #[test]
    fn scenarios_and_per_test_extras_warn() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
scenarios:
  - description: chained
tests:
  - description: a
    prompt: "other {{name}}"
    options:
      temperature: 0.5
    metadata:
      owner: team
    vars:
      name: Ada
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "scenarios"));
        assert!(has_warning(&report, "per-test `prompt`"));
        assert!(has_warning(&report, "per-test `options`"));
        assert!(has_warning(&report, "per-test `metadata`"));
    }

    #[test]
    fn default_test_as_file_warns_and_uses_empty_defaults() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
defaultTest: file://defaults.yaml
tests:
  - description: a
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert!(report.warnings.iter().any(|w| w.path == "/defaultTest"));
        assert!(report.suite.defaults.assert.is_empty());
    }

    #[test]
    fn empty_case_list_is_an_error() {
        assert!(from_promptfoo("description: hi\n", "k").is_err());
        let yaml = "prompts: [\"hi\"]\nproviders: openai:gpt-4o\ntests: tests.yaml\n";
        let err = from_promptfoo(yaml, "k").unwrap_err();
        assert!(err.to_string().contains("no cases"));
    }

    #[test]
    fn transform_and_config_warn_and_are_dropped() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: a
    assert:
      - type: contains
        value: hi
        transform: "output.upper()"
        config:
          foo: bar
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "transform"));
        assert!(has_warning(&report, "config"));
    }

    #[test]
    fn multiple_plain_prompts_warn_and_use_vars_input() {
        let yaml = r#"
prompts: ["a", "b"]
providers: openai:gpt-4o
tests:
  - description: a
    vars:
      input: Hello
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert!(has_warning(&report, "only one template"));
        assert_eq!(
            report.suite.cases[0].input,
            Some(crate::suite::CaseInput::Text("Hello".to_owned()))
        );
    }

    #[test]
    fn unknown_default_test_keys_warn() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
defaultTest:
  threshold: 0.9
  description: hello
  options:
    temperature: 0.5
tests:
  - description: a
    assert:
      - type: contains
        value: hi
"#;
        let report = import(yaml);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("defaultTest `description`"))
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("defaultTest `options`"))
        );
    }

    #[test]
    fn not_context_faithfulness_maps_to_faithfulness() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: a
    assert:
      - type: context-faithfulness
      - type: not-context-faithfulness
"#;
        let report = import(yaml);
        // context-faithfulness maps to faithfulness; the `not-` form is a negated judge
        // and is skipped with the judge-negation warning rather than "unknown".
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("not-context-faithfulness"))
        );
        let judge_skipped = report
            .warnings
            .iter()
            .any(|w| w.message.contains("only supported for binary"));
        assert!(judge_skipped);
        // The non-negated faithfulness maps to the faithfulness judge kind.
        // It is among the imported assertions (the `not-` one was skipped).
        assert!(
            report.suite.cases[0]
                .assert
                .iter()
                .any(|a| a.kind.name() == "faithfulness")
        );
    }
}

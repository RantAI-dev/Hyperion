//! Promptfoo test listing to Hyperion cases.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::suite::{CaseInput, CasePolicy, CaseSpec};

use super::super::{ImportWarning, case_key, normalize_placeholders, value_to_string};
use super::assertions::map_assertion;

pub(super) fn extract_cases(
    obj: &serde_json::Map<String, Value>,
    single_prompt: &Option<String>,
    warnings: &mut Vec<ImportWarning>,
    defaults: &crate::suite::SuiteDefaults,
    default_threshold: Option<f64>,
) -> Vec<CaseSpec> {
    let Some(tests) = obj.get("tests") else {
        return Vec::new();
    };
    match tests {
        Value::String(path) => {
            warnings.push(ImportWarning {
                path: "/tests".to_owned(),
                message: format!(
                    "tests as a file path (\"{path}\") cannot be followed and was skipped"
                ),
            });
            Vec::new()
        }
        Value::Array(items) => {
            let mut cases = Vec::new();
            let mut seen = BTreeSet::new();
            for (i, raw) in items.iter().enumerate() {
                match raw {
                    Value::String(path) => {
                        warnings.push(ImportWarning {
                            path: format!("/tests/{i}"),
                            message: format!(
                                "tests entry as a file path (\"{path}\") cannot be followed and was skipped"
                            ),
                        });
                    }
                    Value::Object(map) => {
                        if let Some(case) = convert_test(
                            map,
                            i,
                            single_prompt,
                            warnings,
                            defaults,
                            default_threshold,
                            &mut seen,
                        ) {
                            cases.push(case);
                        }
                    }
                    _ => {
                        warnings.push(ImportWarning {
                            path: format!("/tests/{i}"),
                            message: "unsupported tests entry; skipped".to_owned(),
                        });
                    }
                }
            }
            cases
        }
        _ => {
            warnings.push(ImportWarning {
                path: "/tests".to_owned(),
                message: "unsupported `tests` value; expected a list of tests or a file path"
                    .to_owned(),
            });
            Vec::new()
        }
    }
}

fn convert_test(
    map: &serde_json::Map<String, Value>,
    index: usize,
    single_prompt: &Option<String>,
    warnings: &mut Vec<ImportWarning>,
    defaults: &crate::suite::SuiteDefaults,
    default_threshold: Option<f64>,
    seen: &mut BTreeSet<String>,
) -> Option<CaseSpec> {
    let path = format!("/tests/{index}");
    let description = map
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let key = case_key(description.as_deref(), index, seen);

    for dropped in ["prompt", "options", "metadata"] {
        if map.contains_key(dropped) {
            warnings.push(ImportWarning {
                path: format!("{path}/{dropped}"),
                message: format!("per-test `{dropped}` does not map to Hyperion and was ignored"),
            });
        }
    }

    let mut vars = BTreeMap::new();
    if let Some(Value::Object(vars_map)) = map.get("vars") {
        warn_on_vars(vars_map, &format!("{path}/vars"), warnings);
        for (k, v) in vars_map {
            vars.insert(k.clone(), v.clone());
        }
    }
    let _ = defaults;

    let test_threshold = map.get("threshold").and_then(|v| v.as_f64());

    let (input_text, used_fallback) = resolve_input(map, &vars, single_prompt);
    if input_text.is_empty() {
        warnings.push(ImportWarning {
            path: path.clone(),
            message: "no single prompt template and no vars input/query/question, so the case was skipped".to_owned(),
        });
        return None;
    }
    if used_fallback {
        warnings.push(ImportWarning {
            path: path.clone(),
            message: "no single prompt template, so vars.input/vars.query/vars.question is used as the case input".to_owned(),
        });
    }

    let mut expected: Option<String> = None;
    let mut assertions = Vec::new();
    let assert_raws: Vec<&Value> = match map.get("assert") {
        Some(Value::Array(list)) => list.iter().collect(),
        Some(single) => vec![single],
        None => Vec::new(),
    };
    for (j, raw) in assert_raws.iter().enumerate() {
        let assert_path = if map.get("assert").is_some_and(|v| v.is_array()) {
            format!("{path}/assert/{j}")
        } else {
            format!("{path}/assert")
        };
        if let Some(assertion) = map_assertion(
            raw,
            &assert_path,
            test_threshold,
            default_threshold,
            &mut expected,
            warnings,
            &key,
        ) {
            assertions.push(assertion);
        }
    }

    Some(CaseSpec {
        key,
        description,
        input: Some(CaseInput::Text(input_text)),
        simulate: None,
        attack: None,
        vars,
        expected,
        context: Vec::new(),
        assert: assertions,
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    })
}

pub(super) fn warn_on_vars(
    vars_map: &serde_json::Map<String, Value>,
    path_prefix: &str,
    warnings: &mut Vec<ImportWarning>,
) {
    for (name, value) in vars_map {
        match value {
            Value::Array(_) => warnings.push(ImportWarning {
                path: format!("{path_prefix}/{name}"),
                message: format!(
                    "var \"{name}\" is a list: promptfoo expands it into a cartesian product of cases, which Hyperion does not, so only one case was created"
                ),
            }),
            Value::String(s) if s.starts_with("file://") => warnings.push(ImportWarning {
                path: format!("{path_prefix}/{name}"),
                message: format!("var \"{name}\" points at a file (\"{s}\") that cannot be followed and was kept as-is"),
            }),
            _ => {}
        }
    }
}

fn resolve_input(
    map: &serde_json::Map<String, Value>,
    vars: &BTreeMap<String, Value>,
    single_prompt: &Option<String>,
) -> (String, bool) {
    if let Some(template) = single_prompt {
        return (normalize_placeholders(template), false);
    }
    let _ = map;
    for field in ["input", "query", "question"] {
        if let Some(v) = vars.get(field) {
            if let Some(s) = v.as_str() {
                return (s.to_owned(), true);
            }
            if let Some(s) = value_to_string(v) {
                return (s, true);
            }
        }
    }
    (String::new(), true)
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
    use crate::import::from_promptfoo;

    #[test]
    fn is_json_with_schema_maps_to_json_schema() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: js
    assert:
      - type: is-json
        value:
          type: object
          required: [name]
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        assert!(matches!(
            report.suite.cases[0].assert[0].kind,
            crate::assertion::AssertionKind::JsonSchema { .. }
        ));
    }

    #[test]
    fn array_valued_vars_warn() {
        let yaml = r#"
prompts: ["Hi {{name}}"]
providers: openai:gpt-4o
tests:
  - description: av
    vars:
      name: [Ada, Budi]
    assert:
      - type: contains
        value: hi
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("cartesian product"))
        );
    }

    #[test]
    fn multiple_providers_warn_and_use_first() {
        let yaml = r#"
prompts: ["hi"]
providers:
  - openai:gpt-4o
  - anthropic:claude-3
tests:
  - description: a
    assert:
      - type: contains
        value: hi
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        assert_eq!(
            report.suite.target,
            Some(serde_json::json!({"kind": "openai", "model": "gpt-4o"}))
        );
    }
}

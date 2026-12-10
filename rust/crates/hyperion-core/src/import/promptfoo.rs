//! Promptfoo `promptfooconfig.yaml` to Hyperion suite import.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::assertion::{Assertion, AssertionKind};
use crate::suite::{CaseInput, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec};

use super::{
    ImportError, ImportReport, ImportWarning, case_key, finish, normalize_placeholders,
    parse_yaml_value, provider_target, value_to_string,
};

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

    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let suite_name = description.clone().unwrap_or_else(|| suite_key.to_owned());

    let single_prompt = extract_single_prompt(obj);
    let target = extract_target(obj, &mut warnings);

    let defaults = extract_defaults(obj, &mut warnings);

    let cases = extract_cases(obj, &single_prompt, &mut warnings, &defaults);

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

fn extract_single_prompt(obj: &serde_json::Map<String, Value>) -> Option<String> {
    match obj.get("prompts") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(items)) => {
            let strings: Vec<String> = items
                .iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            if strings.len() == 1 {
                strings.into_iter().next()
            } else {
                None
            }
        }
        _ => None,
    }
}

fn extract_target(
    obj: &serde_json::Map<String, Value>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<Value> {
    let providers = obj.get("providers")?;
    let id = provider_id_of(providers)?;
    match provider_target(&id) {
        Some(target) => Some(target),
        None => {
            warnings.push(ImportWarning {
                path: "/providers".to_owned(),
                message: format!(
                    "provider \"{id}\" cannot be mapped to a Hyperion target (expected openai:chat:<model>, openai:<model> or anthropic:messages:<model>) and was ignored"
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
) -> SuiteDefaults {
    let Some(default_test) = obj.get("defaultTest") else {
        return SuiteDefaults::default();
    };
    let Some(map) = default_test.as_object() else {
        return SuiteDefaults::default();
    };
    let mut vars = BTreeMap::new();
    if let Some(Value::Object(vars_map)) = map.get("vars") {
        for (k, v) in vars_map {
            vars.insert(k.clone(), v.clone());
        }
    }
    let mut assertions = Vec::new();
    if let Some(Value::Array(list)) = map.get("assert") {
        for (i, raw) in list.iter().enumerate() {
            let path = format!("/defaultTest/assert/{i}");
            let mut expected = None;
            if let Some(assertion) =
                map_assertion(raw, &path, None, &mut expected, warnings, "defaults")
            {
                assertions.push(assertion);
            }
            if expected.is_some() {
                warnings.push(ImportWarning {
                    path,
                    message: "expected output from a defaults assertion was ignored because defaults have no case to attach it to".to_owned(),
                });
            }
        }
    } else if let Some(single) = map.get("assert") {
        let mut expected = None;
        if let Some(assertion) = map_assertion(
            single,
            "/defaultTest/assert",
            None,
            &mut expected,
            warnings,
            "defaults",
        ) {
            assertions.push(assertion);
        }
        if expected.is_some() {
            warnings.push(ImportWarning {
                path: "/defaultTest/assert".to_owned(),
                message: "expected output from a defaults assertion was ignored because defaults have no case to attach it to".to_owned(),
            });
        }
    }
    SuiteDefaults {
        trials: 1,
        assert: assertions,
        case_pass_rate: 1.0,
        skip_judges_on_rule_failure: true,
        vars,
        budget_micro_usd: None,
        concurrency: 4,
        timeout_ms: 60_000,
    }
}

fn extract_cases(
    obj: &serde_json::Map<String, Value>,
    single_prompt: &Option<String>,
    warnings: &mut Vec<ImportWarning>,
    defaults: &SuiteDefaults,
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
                        if let Some(case) =
                            convert_test(map, i, single_prompt, warnings, defaults, &mut seen)
                        {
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
    defaults: &SuiteDefaults,
    seen: &mut BTreeSet<String>,
) -> Option<CaseSpec> {
    let path = format!("/tests/{index}");
    let description = map
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let key = case_key(description.as_deref(), index, seen);

    let mut vars = BTreeMap::new();
    if let Some(Value::Object(vars_map)) = map.get("vars") {
        for (k, v) in vars_map {
            vars.insert(k.clone(), v.clone());
        }
    }
    // Include defaults vars that the case does not override? No: case vars only from the test,
    // defaults live on the suite. Keep case vars as-is.
    let _ = defaults;

    let test_threshold = map.get("threshold").and_then(|v| v.as_f64());

    let (input_text, used_fallback) = resolve_input(map, &vars, single_prompt);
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
        input: CaseInput::Text(input_text),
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

fn map_assertion(
    raw: &Value,
    path: &str,
    test_threshold: Option<f64>,
    expected: &mut Option<String>,
    warnings: &mut Vec<ImportWarning>,
    case_label: &str,
) -> Option<Assertion> {
    let (type_name, raw_value, raw_threshold, weight, metric) = extract_fields(raw);
    let Some(type_name) = type_name else {
        warnings.push(ImportWarning {
            path: path.to_owned(),
            message: format!("assertion in case \"{case_label}\" has no type and was skipped"),
        });
        return None;
    };
    let (negate, base) = if let Some(stripped) = type_name.strip_prefix("not-") {
        (true, stripped.to_owned())
    } else {
        (false, type_name.clone())
    };
    let base_lower = base.to_ascii_lowercase();

    match base_lower.as_str() {
        "contains" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::Contains { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "icontains" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::Icontains { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "contains-any" => {
            let Some(values) = string_list(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::ContainsAny { values },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "contains-all" => {
            let Some(values) = string_list(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::ContainsAll { values },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "equals" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::Equals { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "starts-with" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::StartsWith { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "regex" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            Some(base_assertion(
                AssertionKind::Regex { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "is-json" => {
            let kind = match raw_value {
                None => AssertionKind::IsJson,
                Some(v) => match v {
                    Value::Object(_) | Value::Array(_) => {
                        AssertionKind::JsonSchema { schema: v.clone() }
                    }
                    Value::String(s) => match serde_json::from_str::<Value>(s) {
                        Ok(parsed) if parsed.is_object() => {
                            AssertionKind::JsonSchema { schema: parsed }
                        }
                        _ => {
                            warnings.push(ImportWarning {
                                path: path.to_owned(),
                                message: format!(
                                    "assertion type \"{type_name}\" in case \"{case_label}\" has a value that is not a JSON Schema; falling back to is_json"
                                ),
                            });
                            AssertionKind::IsJson
                        }
                    },
                    _ => {
                        warnings.push(ImportWarning {
                            path: path.to_owned(),
                            message: format!(
                                "assertion type \"{type_name}\" in case \"{case_label}\" has a value that is not a JSON Schema; falling back to is_json"
                            ),
                        });
                        AssertionKind::IsJson
                    }
                },
            };
            Some(base_assertion(kind, raw_threshold, negate, weight, metric))
        }
        "contains-json" => {
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" maps to is_json and may be stricter than promptfoo"
                ),
            });
            Some(base_assertion(
                AssertionKind::IsJson,
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "similar" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            let threshold = raw_threshold.or(test_threshold);
            Some(base_assertion(
                AssertionKind::Similar { value },
                threshold,
                negate,
                weight,
                metric,
            ))
        }
        "levenshtein" => {
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" maps to similar (Levenshtein distance)"
                ),
            });
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
                ) });
                    return None;
                };
            };
            let threshold = raw_threshold.or(test_threshold);
            Some(base_assertion(
                AssertionKind::Similar { value },
                threshold,
                negate,
                weight,
                metric,
            ))
        }
        "latency" => {
            let Some(raw_t) = raw_threshold.or(test_threshold) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a threshold (max milliseconds) and was skipped"
                ) });
                    return None;
                };
            };
            if raw_t < 0.0 {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" has a negative threshold and was skipped"
                ) });
                    return None;
                };
            }
            #[allow(clippy::cast_possible_truncation, reason = "milliseconds, saturating")]
            let max = raw_t as u64;
            Some(base_assertion(
                AssertionKind::LatencyMs { max },
                None,
                negate,
                weight,
                metric,
            ))
        }
        "cost" => {
            let Some(raw_t) = raw_threshold.or(test_threshold) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a threshold (max dollars) and was skipped"
                ) });
                    return None;
                };
            };
            let micro = (raw_t * 1_000_000.0).round();
            #[allow(clippy::cast_possible_truncation, reason = "micro-USD integer")]
            #[allow(clippy::cast_sign_loss, reason = "negative guarded below")]
            let max = micro as i64;
            if max < 0 {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" has a negative threshold and was skipped"
                ) });
                    return None;
                };
            }
            Some(base_assertion(
                AssertionKind::CostMicroUsd { max },
                None,
                negate,
                weight,
                metric,
            ))
        }
        "llm-rubric" => {
            let Some(value) = string_value(raw_value) else {
                {
                    warnings.push(ImportWarning { path: path.to_owned(), message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" needs a value (rubric) and was skipped"
                ) });
                    return None;
                };
            };
            let threshold = raw_threshold.or(test_threshold);
            Some(base_assertion(
                AssertionKind::LlmRubric { value },
                threshold,
                negate,
                weight,
                metric,
            ))
        }
        "factuality" => {
            if let Some(v) = raw_value
                && let Some(s) = value_to_string(v)
            {
                *expected = Some(s);
            }
            Some(base_assertion(
                AssertionKind::FactualityVsExpected,
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "answer-relevance" => Some(base_assertion(
            AssertionKind::AnswerRelevancy,
            raw_threshold,
            negate,
            weight,
            metric,
        )),
        "context-faithfulness" => Some(base_assertion(
            AssertionKind::Faithfulness,
            raw_threshold,
            negate,
            weight,
            metric,
        )),
        "context-recall" => {
            if let Some(v) = raw_value
                && let Some(s) = value_to_string(v)
            {
                *expected = Some(s);
            }
            Some(base_assertion(
                AssertionKind::ContextRecall,
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "context-relevance" => Some(base_assertion(
            AssertionKind::ContextPrecision,
            raw_threshold,
            negate,
            weight,
            metric,
        )),
        "is-refusal" => Some(base_assertion(
            AssertionKind::Refusal,
            raw_threshold,
            negate,
            weight,
            metric,
        )),
        "javascript" | "python" | "webhook" | "select-best" => {
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" is not supported and was skipped"
                ),
            });
            None
        }
        _ => {
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" is unknown and was skipped"
                ),
            });
            None
        }
    }
}

fn base_assertion(
    kind: AssertionKind,
    threshold: Option<f64>,
    negate: bool,
    weight: Option<f64>,
    metric: Option<String>,
) -> Assertion {
    Assertion {
        kind,
        metric,
        threshold,
        negate,
        weight,
    }
}

#[allow(
    clippy::type_complexity,
    reason = "five optional fields from one assertion"
)]
fn extract_fields(
    raw: &Value,
) -> (
    Option<String>,
    Option<&Value>,
    Option<f64>,
    Option<f64>,
    Option<String>,
) {
    match raw {
        Value::String(s) => (Some(s.clone()), None, None, None, None),
        Value::Object(map) => (
            map.get("type")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or_else(|| map.get("type_").and_then(|v| v.as_str()).map(str::to_owned)),
            map.get("value"),
            map.get("threshold").and_then(|v| v.as_f64()),
            map.get("weight").and_then(|v| v.as_f64()),
            map.get("metric")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
        ),
        _ => (None, None, None, None, None),
    }
}

fn string_value(raw_value: Option<&Value>) -> Option<String> {
    raw_value.and_then(value_to_string)
}

fn string_list(raw_value: Option<&Value>) -> Option<Vec<String>> {
    match raw_value {
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                {
                    let s = value_to_string(item)?;
                    out.push(s)
                }
            }
            Some(out)
        }
        Some(v) => value_to_string(v).map(|s| vec![s]),
        None => None,
    }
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
        assert_eq!(
            report.suite.cases[0].expected.as_deref(),
            Some("expected fact")
        );
        assert_eq!(
            report.suite.cases[0].input,
            CaseInput::Text("Hello {{ name }}".to_owned())
        );
        report.suite.validate().unwrap();
    }

    #[test]
    fn not_prefix_negates() {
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
    fn unsupported_types_warn_and_skip() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: uns
    assert:
      - type: javascript
        value: "({output}) => true"
      - type: unknown-thing
        value: x
      - type: contains
        value: ok
"#;
        let report = import(yaml);
        assert_eq!(report.suite.cases[0].assert.len(), 1);
        assert_eq!(report.warnings.len(), 2);
        assert!(report.warnings[0].message.contains("javascript"));
        assert!(report.warnings[1].message.contains("unknown-thing"));
    }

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
        let report = import(yaml);
        assert!(matches!(
            report.suite.cases[0].assert[0].kind,
            AssertionKind::JsonSchema { .. }
        ));
    }

    #[test]
    fn provider_mapping_warns_for_unsupported() {
        let yaml = r#"
prompts: ["hi"]
providers: cohere:embed
tests:
  - description: a
"#;
        let report = import(yaml);
        assert!(report.suite.target.is_none());
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].path == "/providers");
    }

    #[test]
    fn default_test_maps_to_defaults() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
defaultTest:
  vars:
    tone: friendly
  assert:
    - type: contains
      value: hi
tests:
  - description: a
"#;
        let report = import(yaml);
        assert_eq!(report.suite.defaults.assert.len(), 1);
        assert_eq!(
            report.suite.defaults.vars.get("tone"),
            Some(&Value::String("friendly".to_owned()))
        );
    }

    #[test]
    fn cost_threshold_converts_to_micro_usd() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: c
    assert:
      - type: cost
        threshold: 0.02
"#;
        let report = import(yaml);
        assert!(matches!(
            report.suite.cases[0].assert[0].kind,
            AssertionKind::CostMicroUsd { max: 20000 }
        ));
    }

    #[test]
    fn garbage_input_errors_without_panic() {
        assert!(from_promptfoo("not: [valid", "k").is_err());
        assert!(from_promptfoo("", "k").is_err());
        assert!(from_promptfoo("just a string", "k").is_err());
    }
}

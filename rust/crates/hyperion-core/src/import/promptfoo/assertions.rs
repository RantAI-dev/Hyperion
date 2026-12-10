//! Promptfoo assertion mapping.
use serde_json::Value;

use crate::assertion::{Assertion, AssertionKind, MetricFamily};

use super::super::{ImportWarning, base_assertion, require_string, value_to_string};

#[allow(
    clippy::too_many_arguments,
    reason = "path, thresholds, expected slot and warnings from one assertion"
)]
pub(super) fn map_assertion(
    raw: &Value,
    path: &str,
    test_threshold: Option<f64>,
    default_threshold: Option<f64>,
    expected: &mut Option<String>,
    warnings: &mut Vec<ImportWarning>,
    case_label: &str,
) -> Option<Assertion> {
    for dropped in ["transform", "config"] {
        if let Value::Object(map) = raw
            && map.contains_key(dropped)
        {
            warnings.push(ImportWarning {
                path: format!("{path}/{dropped}"),
                message: format!(
                    "assertion in case \"{case_label}\" carries `{dropped}`, which changes what is checked and was ignored"
                ),
            });
        }
    }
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

    let mapped = match base_lower.as_str() {
        "contains" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            Some(base_assertion(
                AssertionKind::Contains { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "icontains" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            Some(base_assertion(
                AssertionKind::Icontains { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "contains-any" => {
            let values = string_list(raw_value).or_else(|| {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                    ),
                });
                None
            })?;
            Some(base_assertion(
                AssertionKind::ContainsAny {
                    values,
                    case_sensitive: true,
                },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "icontains-any" => {
            let values = string_list(raw_value).or_else(|| {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                    ),
                });
                None
            })?;
            Some(base_assertion(
                AssertionKind::ContainsAny {
                    values,
                    case_sensitive: false,
                },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "contains-all" => {
            let values = string_list(raw_value).or_else(|| {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                    ),
                });
                None
            })?;
            Some(base_assertion(
                AssertionKind::ContainsAll {
                    values,
                    case_sensitive: true,
                },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "icontains-all" => {
            let values = string_list(raw_value).or_else(|| {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a value list and was skipped"
                    ),
                });
                None
            })?;
            Some(base_assertion(
                AssertionKind::ContainsAll {
                    values,
                    case_sensitive: false,
                },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "equals" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            Some(base_assertion(
                AssertionKind::Equals { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "starts-with" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            Some(base_assertion(
                AssertionKind::StartsWith { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "regex" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            if regex::Regex::new(&value).is_err() {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" has a regex that Rust cannot compile; the check will fail at run time"
                    ),
                });
            }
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
            // promptfoo checks whether the output *contains* a JSON value; without a schema
            // `is_json` (whole output is JSON) is close but stricter, so warn.
            let kind = match raw_value {
                Some(v) if v.is_object() || v.is_array() => {
                    AssertionKind::JsonSchema { schema: v.clone() }
                }
                Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
                    Ok(parsed) if parsed.is_object() || parsed.is_array() => {
                        AssertionKind::JsonSchema { schema: parsed }
                    }
                    _ => {
                        warnings.push(ImportWarning {
                            path: path.to_owned(),
                            message: format!(
                                "assertion type \"{type_name}\" in case \"{case_label}\" maps to is_json and may be stricter than promptfoo"
                            ),
                        });
                        AssertionKind::IsJson
                    }
                },
                _ => {
                    warnings.push(ImportWarning {
                        path: path.to_owned(),
                        message: format!(
                            "assertion type \"{type_name}\" in case \"{case_label}\" maps to is_json and may be stricter than promptfoo"
                        ),
                    });
                    AssertionKind::IsJson
                }
            };
            Some(base_assertion(kind, raw_threshold, negate, weight, metric))
        }
        "similar" => {
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" maps to similar, but promptfoo compares embedding cosine while Hyperion compares character similarity"
                ),
            });
            Some(base_assertion(
                AssertionKind::Similar { value },
                raw_threshold,
                negate,
                weight,
                metric,
            ))
        }
        "levenshtein" => {
            // promptfoo's threshold is a maximum edit distance; Hyperion scores normalised
            // similarity. The import cannot convert the scales, so skip with an explanation.
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" was skipped: promptfoo threshold is a maximum edit distance while Hyperion similar is a normalised 0..1 similarity, and the two cannot be converted"
                ),
            });
            None
        }
        "latency" => {
            let Some(raw_t) = raw_threshold else {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a threshold (max milliseconds) and was skipped"
                    ),
                });
                return None;
            };
            if raw_t < 0.0 {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" has a negative threshold and was skipped"
                    ),
                });
                return None;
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
            let Some(raw_t) = raw_threshold else {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" needs a threshold (max dollars) and was skipped"
                    ),
                });
                return None;
            };
            let micro = (raw_t * 1_000_000.0).round();
            #[allow(clippy::cast_possible_truncation, reason = "micro-USD integer")]
            #[allow(clippy::cast_sign_loss, reason = "negative guarded below")]
            let max = micro as i64;
            if max < 0 {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: format!(
                        "assertion type \"{type_name}\" in case \"{case_label}\" has a negative threshold and was skipped"
                    ),
                });
                return None;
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
            let value = require_string(raw_value, path, &type_name, case_label, warnings)?;
            let threshold = raw_threshold.or(test_threshold).or(default_threshold);
            Some(base_assertion(
                AssertionKind::LlmRubric { value },
                threshold,
                negate,
                weight,
                metric,
            ))
        }
        "factuality" => Some(map_judge_with_expected(
            AssertionKind::FactualityVsExpected,
            raw_value,
            raw_threshold,
            test_threshold,
            default_threshold,
            negate,
            weight,
            metric,
            expected,
            path,
            &type_name,
            case_label,
            warnings,
        )),
        "answer-relevance" => Some(base_assertion(
            AssertionKind::AnswerRelevancy,
            raw_threshold.or(test_threshold).or(default_threshold),
            negate,
            weight,
            metric,
        )),
        "context-faithfulness" => Some(base_assertion(
            AssertionKind::Faithfulness,
            raw_threshold.or(test_threshold).or(default_threshold),
            negate,
            weight,
            metric,
        )),
        "context-recall" => Some(map_judge_with_expected(
            AssertionKind::ContextRecall,
            raw_value,
            raw_threshold,
            test_threshold,
            default_threshold,
            negate,
            weight,
            metric,
            expected,
            path,
            &type_name,
            case_label,
            warnings,
        )),
        "context-relevance" => Some(base_assertion(
            AssertionKind::ContextPrecision,
            raw_threshold.or(test_threshold).or(default_threshold),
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
    };

    let mut assertion = mapped?;
    if let Some(w) = weight {
        warnings.push(ImportWarning {
            path: path.to_owned(),
            message: format!(
                "assertion type \"{type_name}\" in case \"{case_label}\" carries weight {w}, which Hyperion does not consume (every check must pass); the weight was dropped"
            ),
        });
        assertion.weight = None;
    }
    if negate && (assertion.kind.family() == MetricFamily::Judge || !assertion.kind.is_binary()) {
        warnings.push(ImportWarning {
            path: path.to_owned(),
            message: format!(
                "assertion type \"{type_name}\" in case \"{case_label}\" was skipped: `not-` is only supported for binary rule assertions (for graded rules 1 - value is not the logical inverse, and judge kinds have no negation)"
            ),
        });
        return None;
    }
    Some(assertion)
}

#[allow(
    clippy::too_many_arguments,
    reason = "expected slot, thresholds and warnings from one assertion"
)]
fn map_judge_with_expected(
    kind: AssertionKind,
    raw_value: Option<&Value>,
    raw_threshold: Option<f64>,
    test_threshold: Option<f64>,
    default_threshold: Option<f64>,
    negate: bool,
    weight: Option<f64>,
    metric: Option<String>,
    expected: &mut Option<String>,
    path: &str,
    type_name: &str,
    case_label: &str,
    warnings: &mut Vec<ImportWarning>,
) -> Assertion {
    if let Some(v) = raw_value
        && let Some(s) = value_to_string(v)
    {
        match expected {
            None => *expected = Some(s),
            Some(existing) if *existing == s => {}
            Some(existing) => warnings.push(ImportWarning {
                path: path.to_owned(),
                message: format!(
                    "assertion type \"{type_name}\" in case \"{case_label}\" sets a different expected value (\"{s}\"); the first (\"{existing}\") is kept"
                ),
            }),
        }
    }
    base_assertion(
        kind,
        raw_threshold.or(test_threshold).or(default_threshold),
        negate,
        weight,
        metric,
    )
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

fn string_list(raw_value: Option<&Value>) -> Option<Vec<String>> {
    match raw_value {
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                out.push(value_to_string(item)?);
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
    use crate::import::from_promptfoo;

    #[test]
    fn contains_any_is_case_sensitive_icontains_any_is_not() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: c
    assert:
      - type: contains-any
        value: [Ab]
      - type: icontains-any
        value: [Ab]
      - type: icontains-all
        value: [Ab]
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        let asserts = &report.suite.cases[0].assert;
        assert!(matches!(
            asserts[0].kind,
            AssertionKind::ContainsAny {
                case_sensitive: true,
                ..
            }
        ));
        assert!(matches!(
            asserts[1].kind,
            AssertionKind::ContainsAny {
                case_sensitive: false,
                ..
            }
        ));
        assert!(matches!(
            asserts[2].kind,
            AssertionKind::ContainsAll {
                case_sensitive: false,
                ..
            }
        ));
    }

    #[test]
    fn contains_json_with_schema_maps_to_json_schema() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: cj
    assert:
      - type: contains-json
        value:
          type: object
          required: [a]
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        assert!(matches!(
            report.suite.cases[0].assert[0].kind,
            AssertionKind::JsonSchema { .. }
        ));
    }

    #[test]
    fn conflicting_expected_values_keep_the_first_with_warning() {
        let yaml = r#"
prompts: ["hi"]
providers: openai:gpt-4o
tests:
  - description: cf
    assert:
      - type: factuality
        value: first answer
      - type: context-recall
        value: second answer
"#;
        let report = from_promptfoo(yaml, "k").unwrap();
        assert_eq!(
            report.suite.cases[0].expected.as_deref(),
            Some("first answer")
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("different expected value"))
        );
    }
}

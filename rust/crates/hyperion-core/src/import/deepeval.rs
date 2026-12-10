//! DeepEval dataset JSON to Hyperion suite import.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::assertion::{Assertion, AssertionKind};
use crate::suite::{CaseInput, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec};

use super::{ImportError, ImportReport, ImportWarning, finish, value_to_string};

pub fn from_deepeval(json: &str, suite_key: &str) -> Result<ImportReport, ImportError> {
    let root: Value = serde_json::from_str(json).map_err(|e| ImportError::Parse(e.to_string()))?;

    let mut warnings: Vec<ImportWarning> = Vec::new();
    warnings.push(ImportWarning {
        path: String::new(),
        message: "metrics are not part of the dataset file and must be added to the imported suite"
            .to_owned(),
    });

    let mut cases = Vec::new();
    match &root {
        Value::Array(items) => {
            for (i, raw) in items.iter().enumerate() {
                if let Some(case) = convert_item(raw, &format!("/{i}"), i, &mut warnings) {
                    cases.push(case);
                }
            }
        }
        Value::Object(map) => {
            for section in ["goldens", "test_cases", "testCases"] {
                if let Some(Value::Array(items)) = map.get(section) {
                    for (i, raw) in items.iter().enumerate() {
                        let path = format!("/{section}/{i}");
                        let global_index = cases.len();
                        if let Some(case) = convert_item(raw, &path, global_index, &mut warnings) {
                            cases.push(case);
                        }
                    }
                }
            }
        }
        _ => {
            return Err(ImportError::Invalid(
                "DeepEval dataset must be a JSON object or array".to_owned(),
            ));
        }
    }

    let suite = SuiteSpec {
        version: 1,
        key: suite_key.to_owned(),
        name: suite_key.to_owned(),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: BTreeMap::new(),
        cases,
    };
    finish(suite, warnings)
}

fn convert_item(
    raw: &Value,
    path: &str,
    index: usize,
    warnings: &mut Vec<ImportWarning>,
) -> Option<CaseSpec> {
    let map = match raw.as_object() {
        Some(m) => m,
        None => {
            warnings.push(ImportWarning {
                path: path.to_owned(),
                message: "dataset entry must be an object; skipped".to_owned(),
            });
            return None;
        }
    };
    let input = match string_field(map, &["input", "Input"]) {
        Some(s) => s,
        None => {
            warnings.push(ImportWarning {
                path: format!("{path}/input"),
                message: "dataset entry has no input; skipped".to_owned(),
            });
            return None;
        }
    };
    let expected = string_field(map, &["expected_output", "expectedOutput"]);
    let mut context: Vec<String> = Vec::new();
    collect_context(map, &["context"], &mut context);
    let mut retrieval: Vec<String> = Vec::new();
    collect_context(
        map,
        &["retrieval_context", "retrievalContext"],
        &mut retrieval,
    );
    for entry in retrieval {
        if !context.contains(&entry) {
            context.push(entry);
        }
    }

    let mut assertions = Vec::new();
    let tools = string_list_field(map, &["expected_tools", "expectedTools"]);
    for name in tools {
        assertions.push(Assertion {
            kind: AssertionKind::ToolCalled {
                name,
                min_times: None,
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        });
    }

    Some(CaseSpec {
        key: format!("case-{}", index + 1),
        description: None,
        input: CaseInput::Text(input),
        vars: BTreeMap::new(),
        expected,
        context,
        assert: assertions,
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    })
}

fn string_field(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = map.get(*key) {
            if let Some(s) = v.as_str() {
                return Some(s.to_owned());
            }
            if let Some(s) = value_to_string(v) {
                return Some(s);
            }
        }
    }
    None
}

fn collect_context(map: &serde_json::Map<String, Value>, keys: &[&str], out: &mut Vec<String>) {
    for key in keys {
        let Some(v) = map.get(*key) else {
            continue;
        };
        match v {
            Value::String(s) => {
                if !out.contains(s) {
                    out.push(s.clone());
                }
            }
            Value::Array(items) => {
                for item in items {
                    if let Some(s) = value_to_string(item)
                        && !out.contains(&s)
                    {
                        out.push(s);
                    }
                }
            }
            _ => {}
        }
    }
}

fn string_list_field(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Vec<String> {
    for key in keys {
        let Some(v) = map.get(*key) else {
            continue;
        };
        match v {
            Value::String(s) => return vec![s.clone()],
            Value::Array(items) => {
                let mut out = Vec::new();
                let mut seen = BTreeSet::new();
                for item in items {
                    if let Some(s) = value_to_string(item) {
                        if seen.insert(s.clone()) {
                            // keep dataset order, drop duplicates
                        }
                        out.push(s);
                    }
                }
                // Deduplicate preserving order
                let mut deduped = Vec::new();
                let mut uniq = BTreeSet::new();
                for s in out {
                    if uniq.insert(s.clone()) {
                        deduped.push(s);
                    }
                }
                return deduped;
            }
            _ => {}
        }
    }
    Vec::new()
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

    #[test]
    fn maps_dataset_fields() {
        let json = r#"{
            "goldens": [
                {
                    "input": "hello?",
                    "expected_output": "hi",
                    "context": ["c1"],
                    "retrieval_context": ["c2", "c1"],
                    "expected_tools": ["search", "lookup"]
                }
            ]
        }"#;
        let report = from_deepeval(json, "deepeval-suite").unwrap();
        assert_eq!(report.suite.cases.len(), 1);
        assert_eq!(report.suite.cases[0].key, "case-1");
        assert_eq!(
            report.suite.cases[0].input,
            CaseInput::Text("hello?".to_owned())
        );
        assert_eq!(report.suite.cases[0].expected.as_deref(), Some("hi"));
        assert_eq!(report.suite.cases[0].context, vec!["c1", "c2"]);
        assert_eq!(report.suite.cases[0].assert.len(), 2);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("metrics are not part"))
        );
    }

    #[test]
    fn accepts_test_cases_array() {
        let json = r#"{"test_cases": [{"input": "q", "expected_output": "a"}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        assert_eq!(report.suite.cases.len(), 1);
    }

    #[test]
    fn string_context_becomes_single_entry() {
        let json = r#"{"goldens": [{"input": "q", "context": "single"}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        assert_eq!(report.suite.cases[0].context, vec!["single"]);
    }

    #[test]
    fn missing_input_skips_with_warning() {
        let json = r#"{"goldens": [{"expected_output": "a"}, {"input": "ok"}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        assert_eq!(report.suite.cases.len(), 1);
        assert!(report.warnings.iter().any(|w| w.path == "/goldens/0/input"));
    }

    #[test]
    fn garbage_input_errors_without_panic() {
        assert!(from_deepeval("not json", "k").is_err());
        assert!(from_deepeval("", "k").is_err());
        assert!(from_deepeval("123", "k").is_err());
    }
}

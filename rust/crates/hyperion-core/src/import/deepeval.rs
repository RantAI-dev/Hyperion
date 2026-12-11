//! DeepEval dataset JSON to Hyperion suite import.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::assertion::{Assertion, AssertionKind};
use crate::suite::{CaseInput, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec};

use super::{ImportError, ImportReport, ImportWarning, base_assertion, case_key, finish};

const IGNORED_FIELDS: &[&str] = &[
    "actual_output",
    "tools_called",
    "comments",
    "additional_metadata",
    "dataset_alias",
];

pub fn from_deepeval(json: &str, suite_key: &str) -> Result<ImportReport, ImportError> {
    let root: Value = serde_json::from_str(json).map_err(|e| ImportError::Parse {
        reason: "the file is not valid JSON".to_owned(),
        detail: e.to_string(),
    })?;

    let mut warnings: Vec<ImportWarning> = Vec::new();
    warnings.push(ImportWarning {
        path: String::new(),
        message: "metrics are not part of the dataset file and must be added to the imported suite"
            .to_owned(),
    });
    warnings.push(ImportWarning {
        path: String::new(),
        message: "DeepEval tool-correctness data maps to one tool_called assertion per tool name; full correctness (call order, arguments) is not checked".to_owned(),
    });

    let mut cases = Vec::new();
    let mut seen = BTreeSet::new();
    match &root {
        Value::Array(items) => {
            for (i, raw) in items.iter().enumerate() {
                if let Some(case) = convert_item(raw, &format!("/{i}"), i, &mut warnings, &mut seen)
                {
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
                        if let Some(case) =
                            convert_item(raw, &path, global_index, &mut warnings, &mut seen)
                        {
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
    seen: &mut BTreeSet<String>,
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
        StringField::Found(s) => s,
        StringField::Missing => {
            warnings.push(ImportWarning {
                path: format!("{path}/input"),
                message: "dataset entry has no input; skipped".to_owned(),
            });
            return None;
        }
        StringField::NonString => {
            warnings.push(ImportWarning {
                path: format!("{path}/input"),
                message: "dataset entry input is not a string; skipped".to_owned(),
            });
            return None;
        }
    };
    let expected = match string_field(map, &["expected_output", "expectedOutput"]) {
        StringField::Found(s) => Some(s),
        StringField::NonString => {
            warnings.push(ImportWarning {
                path: format!("{path}/expected_output"),
                message: "dataset entry expected_output is not a string; ignored".to_owned(),
            });
            None
        }
        StringField::Missing => None,
    };
    for ignored in IGNORED_FIELDS {
        if map.contains_key(*ignored) {
            warnings.push(ImportWarning {
                path: format!("{path}/{ignored}"),
                message: format!(
                    "dataset field \"{ignored}\" does not map to Hyperion and was ignored"
                ),
            });
        }
    }

    let mut context: Vec<String> = Vec::new();
    collect_context(map, &["context"], &mut context);
    let mut retrieval: Vec<String> = Vec::new();
    collect_context(
        map,
        &["retrieval_context", "retrievalContext"],
        &mut retrieval,
    );
    let retrieval_non_empty = retrieval.iter().any(|entry| !context.contains(entry));
    for entry in retrieval {
        if !context.contains(&entry) {
            context.push(entry);
        }
    }
    if retrieval_non_empty {
        warnings.push(ImportWarning {
            path: format!("{path}/retrieval_context"),
            message: "context and retrieval_context were merged into one context list; Hyperion keeps a single context per case".to_owned(),
        });
    }

    let mut assertions: Vec<Assertion> = Vec::new();
    for name in tool_names(
        map,
        &["expected_tools", "expectedTools"],
        &format!("{path}/expected_tools"),
        warnings,
    ) {
        assertions.push(base_assertion(
            AssertionKind::ToolCalled {
                name,
                min_times: None,
            },
            None,
            false,
            None,
            None,
        ));
    }

    Some(CaseSpec {
        key: case_key(None, index, seen),
        description: None,
        input: Some(CaseInput::Text(input)),
        simulate: None,
        attack: None,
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

enum StringField {
    Found(String),
    Missing,
    NonString,
}

fn string_field(map: &serde_json::Map<String, Value>, keys: &[&str]) -> StringField {
    for key in keys {
        if let Some(v) = map.get(*key) {
            match v {
                Value::String(s) => return StringField::Found(s.clone()),
                Value::Null => return StringField::Missing,
                _ => return StringField::NonString,
            }
        }
    }
    StringField::Missing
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
                    if let Value::String(s) = item
                        && !out.contains(s)
                    {
                        out.push(s.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

fn tool_names(
    map: &serde_json::Map<String, Value>,
    keys: &[&str],
    path: &str,
    warnings: &mut Vec<ImportWarning>,
) -> Vec<String> {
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
                    let name = match item {
                        Value::String(s) => Some(s.clone()),
                        // DeepEval allows objects such as {"name": "search", ...}.
                        Value::Object(entry) => entry
                            .get("name")
                            .and_then(|n| n.as_str())
                            .map(str::to_owned),
                        _ => None,
                    };
                    if let Some(name) = name {
                        if seen.insert(name.clone()) {
                            out.push(name);
                        }
                    } else {
                        warnings.push(ImportWarning {
                            path: path.to_owned(),
                            message: "a tool entry is not a string and has no name; it was ignored"
                                .to_owned(),
                        });
                    }
                }
                return out;
            }
            _ => {
                warnings.push(ImportWarning {
                    path: path.to_owned(),
                    message: "expected_tools is not a string or list and was ignored".to_owned(),
                });
            }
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
            Some(CaseInput::Text("hello?".to_owned()))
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
    fn expected_tools_objects_read_their_name() {
        let json = r#"{"goldens": [{"input": "q", "expected_tools": [{"name": "search", "rules": []}, {"name": "lookup"}, "fetch"]}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        let names: Vec<&str> = report.suite.cases[0]
            .assert
            .iter()
            .map(|a| match &a.kind {
                AssertionKind::ToolCalled { name, .. } => name.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(names, vec!["search", "lookup", "fetch"]);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("tool_called"))
        );
    }

    #[test]
    fn ignored_and_non_string_fields_warn() {
        let json = r#"{"goldens": [{"input": "q", "actual_output": "a", "expected_output": 42, "context": "c"}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        assert!(report.suite.cases[0].expected.is_none());
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("actual_output"))
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.message.contains("expected_output is not a string"))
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
    fn zero_cases_is_an_error() {
        let err = from_deepeval(r#"{"goldens": [{"expected_output": "a"}]}"#, "k").unwrap_err();
        assert!(err.to_string().contains("no cases"));
    }

    #[test]
    fn garbage_input_errors_without_panic() {
        assert!(from_deepeval("not json", "k").is_err());
        assert!(from_deepeval("", "k").is_err());
        assert!(from_deepeval("123", "k").is_err());
    }

    #[test]
    fn non_string_tool_entries_warn_instead_of_vanishing() {
        let json = r#"{"goldens": [{"input": "q", "expected_tools": [42, "search", {"name": 123}, {"name": "ok"}]}]}"#;
        let report = from_deepeval(json, "k").unwrap();
        assert_eq!(report.suite.cases[0].assert.len(), 2);
        let warnings = report
            .warnings
            .iter()
            .filter(|w| w.message.contains("tool entry is not a string"))
            .count();
        assert_eq!(warnings, 2);
    }
}

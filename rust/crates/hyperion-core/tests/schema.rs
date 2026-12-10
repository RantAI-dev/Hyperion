#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
use std::path::{Path, PathBuf};

use hyperion_core::SuiteSpec;

fn schema_validator() -> jsonschema::Validator {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let schema_path = Path::new(&manifest)
        .join("..")
        .join("..")
        .join("..")
        .join("schemas")
        .join("suite.schema.json");
    let text = std::fs::read_to_string(&schema_path).unwrap();
    let schema: serde_json::Value = serde_json::from_str(&text).unwrap();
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
}

#[test]
fn schema_is_draft_2020_12_with_strict_objects() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let schema_path = Path::new(&manifest)
        .join("..")
        .join("..")
        .join("..")
        .join("schemas")
        .join("suite.schema.json");
    let text = std::fs::read_to_string(&schema_path).unwrap();
    let schema: serde_json::Value = serde_json::from_str(&text).unwrap();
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

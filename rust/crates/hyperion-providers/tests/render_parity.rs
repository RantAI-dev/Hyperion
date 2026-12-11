//! The renderer here is the oracle for both SDKs' `render`. `packages/sdk/testdata/render-parity.json`
//! is read by this test, by packages/sdk/src/prompts.test.ts and by packages/python/tests/test_prompts.py,
//! so a formatting change on the server fails here before an SDK can drift from it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_providers::template::render_str;
use serde_json::Value;

#[test]
fn the_sdk_parity_table_matches_the_server_renderer() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../packages/sdk/testdata/render-parity.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let document: Value = serde_json::from_str(&raw).unwrap();
    let cases = document["cases"].as_array().unwrap();
    assert!(!cases.is_empty(), "the parity table has no cases");

    for (index, case) in cases.iter().enumerate() {
        let template = case["template"].as_str().unwrap();
        let vars = &case["vars"];
        if case.get("error").is_some() {
            let name = case["name"].as_str().unwrap();
            let error = render_str(template, vars)
                .expect_err(&format!("case {index} {template:?} must fail"));
            assert!(
                error.to_string().contains(name),
                "case {index} {template:?} names {name} but said: {error}"
            );
        } else {
            let expected = case["expected"].as_str().unwrap();
            let rendered = render_str(template, vars).unwrap();
            assert_eq!(rendered, expected, "case {index} {template:?}");
        }
    }
}

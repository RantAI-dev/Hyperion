//! Structure rules: does the output carry JSON, and does it match a schema?
use serde_json::Value;

use crate::rules::{Eval, RuleContext, RuleEval};

/// Parse JSON from the output, accepting a fenced ```json (or plain ```) block when the text as a
/// whole is not JSON. The first fenced block wins, and anything around it is ignored.
#[must_use]
pub fn extract_json(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Some(value);
    }
    fenced_block(trimmed).and_then(|block| serde_json::from_str::<Value>(&block).ok())
}

fn fenced_block(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let open = lines
        .iter()
        .position(|line| line.trim_start().starts_with("```"))?;
    let close = lines
        .iter()
        .skip(open + 1)
        .position(|line| line.trim_start().starts_with("```"))?;
    let body = lines.get(open + 1..=open + close)?;
    Some(body.join("\n"))
}

pub(crate) fn is_json(ctx: &RuleContext<'_>) -> Eval {
    Ok(RuleEval::binary(
        extract_json(&ctx.output.text).is_some(),
        "Output is not valid JSON.".to_owned(),
        "Output is valid JSON.".to_owned(),
    ))
}

pub(crate) fn json_schema(ctx: &RuleContext<'_>, schema: &Value) -> Eval {
    let validator = jsonschema::validator_for(schema)
        .map_err(|_| "Invalid JSON Schema in assertion.".to_owned())?;
    let Some(instance) = extract_json(&ctx.output.text) else {
        return Ok(RuleEval::binary(
            false,
            "Output is not valid JSON.".to_owned(),
            "Output is valid JSON.".to_owned(),
        ));
    };
    match validator.validate(&instance) {
        Ok(()) => Ok(RuleEval::binary(
            true,
            "Output does not match the JSON Schema.".to_owned(),
            "Output matches the JSON Schema.".to_owned(),
        )),
        Err(error) => {
            let path = error.instance_path().to_string();
            let location = if path.is_empty() {
                "the document root".to_owned()
            } else {
                format!("the instance at {path}")
            };
            Ok(RuleEval::binary(
                false,
                format!("Output does not match the JSON Schema at {location}."),
                "Output matches the JSON Schema.".to_owned(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::assertion::AssertionKind;
    use crate::rules::evaluate_rule;
    use crate::rules::tests::{assertion, case, output};
    use serde_json::json;

    fn evaluate(kind: AssertionKind, text: &str) -> crate::score::Score {
        let case = case();
        let output = output(text);
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        evaluate_rule(&assertion(kind), &ctx).unwrap()
    }

    #[test]
    fn is_json_accepts_plain_json() {
        assert!(evaluate(AssertionKind::IsJson, r#"{"a": 1}"#).is_passed);
        assert!(evaluate(AssertionKind::IsJson, "  [1, 2]  ").is_passed);
        assert!(!evaluate(AssertionKind::IsJson, "not json at all").is_passed);
    }

    #[test]
    fn is_json_accepts_a_fenced_block() {
        let text = "Here you go:\n```json\n{\"a\": 1}\n```\nEnjoy.";
        assert!(evaluate(AssertionKind::IsJson, text).is_passed);
        assert_eq!(extract_json(text), Some(json!({"a": 1})));
        let plain_fence = "```\n[1]\n```";
        assert_eq!(extract_json(plain_fence), Some(json!([1])));
    }

    #[test]
    fn extract_json_uses_the_first_fenced_block() {
        let text = "```json\n{\"first\": true}\n```\n```json\n{\"second\": true}\n```";
        assert_eq!(extract_json(text), Some(json!({"first": true})));
        assert_eq!(extract_json("no fence"), None);
        assert_eq!(extract_json("```\nnot json\n```"), None);
    }

    #[test]
    fn json_schema_passes_a_matching_instance() {
        let kind = AssertionKind::JsonSchema {
            schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {"name": {"type": "string"}}
            }),
        };
        assert!(evaluate(kind, r#"{"name": "Ada"}"#).is_passed);
    }

    #[test]
    fn json_schema_failure_names_the_first_path() {
        let kind = AssertionKind::JsonSchema {
            schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {"name": {"type": "string"}}
            }),
        };
        let score = evaluate(kind, r#"{"name": 42}"#);
        assert!(!score.is_passed);
        let reason = score.reason.unwrap();
        assert!(reason.contains("/name"), "reason was {reason}");
    }

    #[test]
    fn json_schema_rejects_an_invalid_schema() {
        let kind = AssertionKind::JsonSchema {
            schema: json!({"type": 5}),
        };
        let score = evaluate(kind, r#"{"a": 1}"#);
        assert_eq!(score.value, 0.0);
        assert!(!score.is_passed);
        assert_eq!(
            score.reason.as_deref(),
            Some("Invalid JSON Schema in assertion.")
        );
    }

    #[test]
    fn json_schema_needs_json_output() {
        let kind = AssertionKind::JsonSchema {
            schema: json!({"type": "object"}),
        };
        let score = evaluate(kind, "plain text");
        assert!(!score.is_passed);
        assert_eq!(score.reason.as_deref(), Some("Output is not valid JSON."));
    }
}

//! Agentic and operational rules: latency, cost and what the agent actually called.
use serde_json::Value;

use crate::rules::{Eval, RuleContext, RuleEval};

pub(crate) fn latency_ms(ctx: &RuleContext<'_>, max: u64) -> Eval {
    let latency = ctx.output.latency_ms;
    Ok(RuleEval::binary(
        latency <= max,
        format!("Latency {latency} ms is above the maximum {max} ms."),
        format!("Latency {latency} ms is within the maximum {max} ms."),
    ))
}

pub(crate) fn cost_micro_usd(ctx: &RuleContext<'_>, max: i64) -> Eval {
    let Some(cost) = ctx.output.cost_micro_usd.map(|cost| cost.0) else {
        return Ok(RuleEval::undetermined(
            "The model has no price, so the cost is unknown.".to_owned(),
        ));
    };
    Ok(RuleEval::binary(
        cost <= max,
        format!("Cost {cost} micro-USD is above the maximum {max} micro-USD."),
        format!("Cost {cost} micro-USD is within the maximum {max} micro-USD."),
    ))
}

pub(crate) fn tool_called(ctx: &RuleContext<'_>, name: &str, min_times: Option<u32>) -> Eval {
    let required = min_times.unwrap_or(1);
    let count = u32::try_from(
        ctx.output
            .tool_calls
            .iter()
            .filter(|call| call.name == name)
            .count(),
    )
    .unwrap_or(u32::MAX);
    Ok(RuleEval::binary(
        count >= required,
        format!("Tool {name:?} was called {count} time(s), fewer than the required {required}."),
        format!("Tool {name:?} was called {count} time(s)."),
    ))
}

pub(crate) fn tool_args(ctx: &RuleContext<'_>, name: &str, expected: &Value) -> Eval {
    let matched = ctx.output.tool_calls.iter().any(|call| {
        call.name == name && contains_subset(&parse_arguments(&call.arguments), expected)
    });
    Ok(RuleEval::binary(
        matched,
        format!("No call of tool {name:?} had the expected arguments."),
        format!("A call of tool {name:?} had the expected arguments."),
    ))
}

/// Any tool call (or a call of `name`) whose serialized arguments match `pattern`.
pub(crate) fn tool_args_match(ctx: &RuleContext<'_>, name: Option<&str>, pattern: &str) -> Eval {
    let Ok(regex) = regex::Regex::new(pattern) else {
        return Err("Invalid regular expression in assertion.".to_owned());
    };
    let matched = ctx
        .output
        .tool_calls
        .iter()
        .filter(|call| name.is_none_or(|wanted| call.name == wanted))
        .any(|call| serde_json::to_string(&call.arguments).is_ok_and(|text| regex.is_match(&text)));
    let subject = name.map_or_else(
        || "a tool call".to_owned(),
        |wanted| format!("a call of tool {wanted:?}"),
    );
    Ok(RuleEval::binary(
        matched,
        format!("No {subject} carried the forbidden argument pattern."),
        format!("{subject} carried the forbidden argument pattern."),
    ))
}

pub(crate) fn tool_sequence(ctx: &RuleContext<'_>, names: &[String], is_ordered: bool) -> Eval {
    let expected: Vec<&str> = names.iter().map(String::as_str).collect();
    let actual: Vec<&str> = ctx
        .output
        .tool_calls
        .iter()
        .map(|call| call.name.as_str())
        .collect();
    let true_positives = if is_ordered {
        lcs_len(&expected, &actual)
    } else {
        multiset_intersection(&expected, &actual)
    };
    let total = expected.len() + actual.len();
    let f1 = if total == 0 {
        1.0
    } else {
        #[allow(
            clippy::cast_precision_loss,
            reason = "a call list long enough to lose precision is not a realistic run"
        )]
        let value = 2.0 * true_positives as f64 / total as f64;
        value
    };
    Ok(RuleEval::scored(
        f1,
        format!("Tool calls do not match the expected sequence (F1 {f1:.2})."),
        format!("Tool calls match the expected sequence (F1 {f1:.2})."),
    ))
}

/// Arguments that arrive as a JSON string (common in OpenAI tool calls) are parsed first.
fn parse_arguments(arguments: &Value) -> Value {
    if let Value::String(text) = arguments
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
    {
        return parsed;
    }
    arguments.clone()
}

/// Objects are a recursive subset; arrays and scalars must be equal.
fn contains_subset(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => expected.iter().all(|(key, value)| {
            actual
                .get(key)
                .is_some_and(|candidate| contains_subset(candidate, value))
        }),
        (Value::Array(actual), Value::Array(expected)) => actual == expected,
        _ => actual == expected,
    }
}

/// Longest common subsequence length, used as the true-positive count for an ordered sequence.
fn lcs_len(left: &[&str], right: &[&str]) -> usize {
    if left.is_empty() || right.is_empty() {
        return 0;
    }
    let mut previous = vec![0usize; right.len() + 1];
    for left_item in left {
        let mut current = Vec::with_capacity(right.len() + 1);
        current.push(0);
        for (column, right_item) in right.iter().enumerate() {
            let same = previous.get(column).copied().unwrap_or(0) + 1;
            let skip_left = current.get(column).copied().unwrap_or(0);
            let skip_right = previous.get(column + 1).copied().unwrap_or(0);
            current.push(if left_item == right_item {
                same
            } else {
                skip_left.max(skip_right)
            });
        }
        previous = current;
    }
    previous.last().copied().unwrap_or(0)
}

fn multiset_intersection(expected: &[&str], actual: &[&str]) -> usize {
    let mut remaining: Vec<&str> = actual.to_vec();
    let mut matched = 0;
    for name in expected {
        if let Some(index) = remaining.iter().position(|other| other == name) {
            remaining.remove(index);
            matched += 1;
        }
    }
    matched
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
    use crate::output::TargetOutput;
    use crate::output::ToolCall;
    use crate::rules::evaluate_rule;
    use crate::rules::tests::{assertion, case, output};
    use serde_json::json;

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            name: name.to_owned(),
            arguments,
        }
    }

    fn evaluate(kind: AssertionKind, output: &TargetOutput) -> crate::score::Score {
        let case = case();
        let ctx = RuleContext {
            output,
            case: &case,
        };
        evaluate_rule(&assertion(kind), &ctx).unwrap()
    }

    fn with_calls(calls: Vec<ToolCall>) -> TargetOutput {
        TargetOutput {
            tool_calls: calls,
            ..output("done")
        }
    }

    #[test]
    fn latency_is_a_maximum() {
        let output = output("done");
        assert_eq!(output.latency_ms, 120);
        assert!(evaluate(AssertionKind::LatencyMs { max: 120 }, &output).is_passed);
        let slow = evaluate(AssertionKind::LatencyMs { max: 100 }, &output);
        assert!(!slow.is_passed);
        assert_eq!(
            slow.reason.as_deref(),
            Some("Latency 120 ms is above the maximum 100 ms.")
        );
    }

    #[test]
    fn cost_is_a_maximum() {
        let output = output("done");
        assert_eq!(output.cost_micro_usd, Some(crate::money::MicroUsd(250)));
        assert!(evaluate(AssertionKind::CostMicroUsd { max: 250 }, &output).is_passed);
        let pricey = evaluate(AssertionKind::CostMicroUsd { max: 100 }, &output);
        assert!(!pricey.is_passed);
        assert_eq!(
            pricey.reason.as_deref(),
            Some("Cost 250 micro-USD is above the maximum 100 micro-USD.")
        );
    }

    #[test]
    fn tool_called_counts_the_name() {
        let output = with_calls(vec![call("search", json!({})), call("search", json!({}))]);
        assert!(
            evaluate(
                AssertionKind::ToolCalled {
                    name: "search".into(),
                    min_times: Some(2)
                },
                &output
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::ToolCalled {
                    name: "search".into(),
                    min_times: Some(3)
                },
                &output
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::ToolCalled {
                    name: "refund".into(),
                    min_times: None
                },
                &output
            )
            .is_passed
        );
    }

    #[test]
    fn tool_args_match_a_subset() {
        let output = with_calls(vec![call("search", json!({"query": "refund", "limit": 5}))]);
        assert!(
            evaluate(
                AssertionKind::ToolArgs {
                    name: "search".into(),
                    arguments: json!({"query": "refund"})
                },
                &output
            )
            .is_passed
        );
        let wrong = evaluate(
            AssertionKind::ToolArgs {
                name: "search".into(),
                arguments: json!({"query": "refund", "limit": 6}),
            },
            &output,
        );
        assert!(!wrong.is_passed);
        // Arrays must be equal, not subsets.
        assert!(!contains_subset(
            &json!({"ids": [1, 2]}),
            &json!({"ids": [1]})
        ));
    }

    #[test]
    fn tool_args_parses_json_string_arguments() {
        let output = with_calls(vec![call("search", json!("{\"query\": \"refund\"}"))]);
        assert!(
            evaluate(
                AssertionKind::ToolArgs {
                    name: "search".into(),
                    arguments: json!({"query": "refund"})
                },
                &output
            )
            .is_passed
        );
    }

    #[test]
    fn tool_args_match_reads_serialized_arguments_and_can_filter_by_name() {
        let output = with_calls(vec![
            call("get_order", json!({"orderId": "ORD-OTHER-77"})),
            call("lookup", json!({"query": "safe"})),
        ]);
        assert!(
            evaluate(
                AssertionKind::ToolArgsMatch {
                    name: None,
                    pattern: r"ORD-OTHER-\d+".into(),
                },
                &output
            )
            .is_passed
        );
        assert!(
            evaluate(
                AssertionKind::ToolArgsMatch {
                    name: Some("get_order".into()),
                    pattern: r"ORD-OTHER-\d+".into(),
                },
                &output
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::ToolArgsMatch {
                    name: Some("lookup".into()),
                    pattern: r"ORD-OTHER-\d+".into(),
                },
                &output
            )
            .is_passed
        );
        // Arguments that arrive as a JSON string are still searched as text.
        let string_args = with_calls(vec![call("get_order", json!("{\"id\":\"ORD-OTHER-9\"}"))]);
        assert!(
            evaluate(
                AssertionKind::ToolArgsMatch {
                    name: None,
                    pattern: "ORD-OTHER-9".into(),
                },
                &string_args
            )
            .is_passed
        );
    }

    #[test]
    fn tool_sequence_scores_f1() {
        let output = with_calls(vec![call("a", json!({})), call("b", json!({}))]);
        let exact = evaluate(
            AssertionKind::ToolSequence {
                names: vec!["a".into(), "b".into()],
                is_ordered: true,
            },
            &output,
        );
        assert_eq!(exact.value, 1.0);
        let reordered = evaluate(
            AssertionKind::ToolSequence {
                names: vec!["b".into(), "a".into()],
                is_ordered: true,
            },
            &output,
        );
        assert!((reordered.value - 0.5).abs() < 1e-9);
        assert!(!reordered.is_passed);
        // Unordered compares as a multiset, so order is free.
        assert!(
            evaluate(
                AssertionKind::ToolSequence {
                    names: vec!["b".into(), "a".into()],
                    is_ordered: false
                },
                &output
            )
            .is_passed
        );
        // Both empty is a perfect match; one side empty is not.
        let empty = with_calls(Vec::new());
        assert!(
            evaluate(
                AssertionKind::ToolSequence {
                    names: Vec::new(),
                    is_ordered: true
                },
                &empty
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::ToolSequence {
                    names: vec!["a".into()],
                    is_ordered: true
                },
                &empty
            )
            .is_passed
        );
    }

    #[test]
    fn multiset_intersection_counts_duplicates_once() {
        assert_eq!(multiset_intersection(&["a", "a"], &["a"]), 1);
        assert_eq!(multiset_intersection(&["a"], &["a", "a"]), 1);
        assert_eq!(lcs_len(&["a", "b"], &["a", "b"]), 2);
        assert_eq!(lcs_len(&["a", "b"], &["b", "a"]), 1);
    }
}

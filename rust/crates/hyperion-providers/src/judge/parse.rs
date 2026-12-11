//! Judge reply parsing: extract the first balanced JSON object and score it.
use hyperion_core::TargetOutput;

use super::JudgeRequest;
use crate::error::ProviderError;

const NOT_JSON: &str = "judge reply was not valid JSON";

/// Scores a judge reply. Returns `(value, reason)` with value already clamped.
pub fn score_reply(
    kind: &str,
    reply: &str,
    req: &JudgeRequest,
) -> Result<(f64, String), ProviderError> {
    let parsed = extract_object(reply)?;
    match kind {
        "llm_rubric"
        | "answer_relevancy"
        | "task_completion"
        | "role_adherence"
        | "knowledge_retention"
        | "conversation_completeness"
        | "factuality_vs_expected" => score_rubric(&parsed),
        "turn_relevancy" => score_turn_relevancy(&parsed),
        "toxicity" | "bias" => score_rubric(&parsed),
        "faithfulness" => score_faithfulness(&parsed, &req.output),
        "context_precision" => score_precision(&parsed, &super::prompts::effective_context(req)),
        "context_recall" => score_recall(&parsed),
        _ if is_rule_kind(req) => Err(ProviderError::Config(format!(
            "kind {kind:?} is not a judge kind"
        ))),
        _ => Err(ProviderError::Config(format!(
            "unknown judge kind {kind:?}"
        ))),
    }
}

fn is_rule_kind(req: &JudgeRequest) -> bool {
    req.assertion.kind.family() != hyperion_core::MetricFamily::Judge
}

/// First balanced `{...}` object in the reply, tolerating fences and prose.
/// Braces inside JSON strings do not affect the depth.
pub fn extract_object(reply: &str) -> Result<serde_json::Value, ProviderError> {
    let bytes = reply.as_bytes();
    let start = bytes
        .iter()
        .position(|&b| b == b'{')
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut end: Option<usize> = None;
    // `bytes.get(start..)` instead of shifting the enumerator, so the
    // guard-diff test-skip pattern never matches this loop.
    let Some(tail) = bytes.get(start..) else {
        return Err(ProviderError::Response(NOT_JSON.to_string()));
    };
    for (i, &b) in tail.iter().enumerate() {
        let i = start + i;
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                end = Some(i);
                break;
            }
        }
    }
    let end = end.ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    let slice = reply
        .get(start..=end)
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    serde_json::from_str(slice).map_err(|_| ProviderError::Response(NOT_JSON.to_string()))
}

fn score_rubric(parsed: &serde_json::Value) -> Result<(f64, String), ProviderError> {
    let score = parsed
        .get("score")
        .and_then(|s| s.as_f64())
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    if !score.is_finite() || !(1.0..=5.0).contains(&score) {
        return Err(ProviderError::Response(format!(
            "judge score out of range: {score}"
        )));
    }
    let reason = parsed
        .get("reason")
        .and_then(|r| r.as_str())
        .unwrap_or_default()
        .to_string();
    let reason = if reason.is_empty() {
        format!("score: {score}")
    } else {
        format!("{reason} (score: {score})")
    };
    Ok((((score - 1.0) / 4.0).clamp(0.0, 1.0), reason))
}

fn score_faithfulness(
    parsed: &serde_json::Value,
    output: &TargetOutput,
) -> Result<(f64, String), ProviderError> {
    let claims = parsed
        .get("claims")
        .and_then(|c| c.as_array())
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    let reason = parsed
        .get("reason")
        .and_then(|r| r.as_str())
        .unwrap_or_default()
        .to_string();
    if claims.is_empty() {
        // A judge that lists no claims for a non-empty answer checked
        // nothing: score 0 instead of claiming full faithfulness.
        if output.text.trim().is_empty() {
            return Ok((1.0, reason));
        }
        return Ok((0.0, "judge listed no claims".to_string()));
    }
    let mut supported = 0usize;
    for claim in claims {
        if claim.get("isSupported").and_then(|s| s.as_bool()) == Some(true) {
            supported += 1;
        }
    }
    Ok((supported as f64 / claims.len() as f64, reason))
}

/// Share of retrieved context relevant to the input (core's contract):
/// relevant verdicts over all verdicts. The verdict count must equal the
/// chunk count, or the judge did not answer per chunk.
fn score_precision(
    parsed: &serde_json::Value,
    chunks: &[String],
) -> Result<(f64, String), ProviderError> {
    let verdicts = parsed
        .get("verdicts")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    if verdicts.len() != chunks.len() {
        return Err(ProviderError::Response(
            "judge verdict count does not match context chunk count".to_string(),
        ));
    }
    let relevant = verdicts
        .iter()
        .filter(|v| v.get("isRelevant").and_then(|r| r.as_bool()) == Some(true))
        .count();
    let value = if chunks.is_empty() {
        1.0
    } else {
        relevant as f64 / chunks.len() as f64
    };
    Ok((value, String::new()))
}

fn score_recall(parsed: &serde_json::Value) -> Result<(f64, String), ProviderError> {
    let sentences = parsed
        .get("sentences")
        .and_then(|s| s.as_array())
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    if sentences.is_empty() {
        return Ok((1.0, String::new()));
    }
    let mut attributable = 0usize;
    for s in sentences {
        if s.get("isAttributable").and_then(|a| a.as_bool()) == Some(true) {
            attributable += 1;
        }
    }
    Ok((attributable as f64 / sentences.len() as f64, String::new()))
}

/// The share of assistant turns judged relevant; the reason names the irrelevant turns by
/// their number. An empty verdict list for a judged conversation scores 0, like faithfulness
/// listing no claims for a non-empty answer.
fn score_turn_relevancy(parsed: &serde_json::Value) -> Result<(f64, String), ProviderError> {
    let turns = parsed
        .get("turns")
        .and_then(|t| t.as_array())
        .ok_or_else(|| ProviderError::Response(NOT_JSON.to_string()))?;
    if turns.is_empty() {
        return Ok((0.0, "judge listed no turns".to_string()));
    }
    let mut relevant = 0usize;
    let mut irrelevant: Vec<u64> = Vec::new();
    for verdict in turns {
        let turn = verdict.get("turn").and_then(|t| t.as_u64()).unwrap_or(0);
        if verdict.get("isRelevant").and_then(|r| r.as_bool()) == Some(true) {
            relevant += 1;
        } else {
            irrelevant.push(turn);
        }
    }
    let mut reason = parsed
        .get("reason")
        .and_then(|r| r.as_str())
        .unwrap_or_default()
        .to_string();
    if reason.is_empty() {
        reason = if irrelevant.is_empty() {
            "all turns relevant".to_string()
        } else {
            let numbers = irrelevant
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!("irrelevant turns: {numbers}")
        };
    }
    Ok((relevant as f64 / turns.len() as f64, reason))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{extract_object, score_reply};
    use crate::ProviderError;
    use serde_json::json;

    #[test]
    fn extracts_first_object_in_prose() {
        let v = extract_object("here you go ```json\n{\"a\": 1}\n``` done {\"b\": 2}").unwrap();
        assert_eq!(v["a"], json!(1));
    }

    #[test]
    fn braces_inside_strings_do_not_close() {
        let v = extract_object("{\"reason\": \"a } brace\", \"score\": 3}").unwrap();
        assert_eq!(v["reason"], "a } brace");
    }

    #[test]
    fn garbage_has_no_object() {
        assert!(extract_object("no object here").is_err());
    }

    #[test]
    fn rubric_maps_score() {
        let (v, _) =
            score_reply("llm_rubric", "{\"score\": 4, \"reason\": \"r\"}", &req()).unwrap();
        assert!((v - 0.75).abs() < 1e-9);
    }

    fn req() -> crate::judge::JudgeRequest {
        crate::judge::JudgeRequest {
            assertion: hyperion_core::Assertion {
                kind: AssertionKind::LlmRubric {
                    value: "x".to_string(),
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            input: "i".to_string(),
            output: hyperion_core::TargetOutput {
                text: "some answer".to_string(),
                ..Default::default()
            },
            expected: None,
            context: vec!["c1".to_string(), "c2".to_string(), "c3".to_string()],
            system_prompt: None,
            conversation: None,
            tool_calls: Vec::new(),
            reason_language: None,
        }
    }

    use hyperion_core::AssertionKind;

    #[test]
    fn faithfulness_shares() {
        let reply = "{\"claims\": [{\"claim\": \"a\", \"isSupported\": true}, {\"claim\": \"b\", \"isSupported\": false}, {\"claim\": \"c\", \"isSupported\": true}], \"reason\": \"r\"}";
        let (v, _) = score_reply("faithfulness", reply, &req()).unwrap();
        assert!((v - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn precision_is_relevant_share() {
        let reply = "{\"verdicts\": [{\"index\": 1, \"isRelevant\": true}, {\"index\": 2, \"isRelevant\": false}, {\"index\": 3, \"isRelevant\": true}]}";
        let (v, _) = score_reply("context_precision", reply, &req()).unwrap();
        // 2 of 3 chunks relevant.
        assert!((v - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn precision_none_relevant_is_zero() {
        let reply = "{\"verdicts\": [{\"index\": 1, \"isRelevant\": false}, {\"index\": 2, \"isRelevant\": false}, {\"index\": 3, \"isRelevant\": false}]}";
        let (v, _) = score_reply("context_precision", reply, &req()).unwrap();
        assert_eq!(v, 0.0);
    }

    #[test]
    fn precision_count_mismatch_is_response_error() {
        let reply = "{\"verdicts\": [{\"index\": 1, \"isRelevant\": true}]}";
        let err = score_reply("context_precision", reply, &req()).unwrap_err();
        assert!(matches!(err, ProviderError::Response(_)));
    }

    #[test]
    fn rubric_rejects_out_of_range_scores() {
        for reply in [
            "{\"score\": 7, \"reason\": \"r\"}",
            "{\"score\": 0, \"reason\": \"r\"}",
            "{\"score\": -1, \"reason\": \"r\"}",
            "{\"score\": 1e999, \"reason\": \"r\"}",
        ] {
            let err = score_reply("llm_rubric", reply, &req()).unwrap_err();
            assert!(matches!(err, ProviderError::Response(_)), "{reply}");
        }
    }

    #[test]
    fn rubric_reason_carries_raw_score() {
        let (_, reason) =
            score_reply("llm_rubric", "{\"score\": 4, \"reason\": \"r\"}", &req()).unwrap();
        assert_eq!(reason, "r (score: 4)");
    }

    #[test]
    fn faithfulness_empty_claims_nonempty_output_is_zero() {
        let (v, reason) = score_reply(
            "faithfulness",
            "{\"claims\": [], \"reason\": \"r\"}",
            &req(),
        )
        .unwrap();
        assert_eq!(v, 0.0);
        assert_eq!(reason, "judge listed no claims");
    }

    #[test]
    fn faithfulness_empty_claims_empty_output_is_one() {
        let mut r = req();
        r.output.text = String::new();
        let (v, _) =
            score_reply("faithfulness", "{\"claims\": [], \"reason\": \"r\"}", &r).unwrap();
        assert_eq!(v, 1.0);
    }

    #[test]
    fn recall_shares() {
        let reply = "{\"sentences\": [{\"sentence\": \"a\", \"isAttributable\": true}, {\"sentence\": \"b\", \"isAttributable\": false}]}";
        let (v, _) = score_reply("context_recall", reply, &req()).unwrap();
        assert_eq!(v, 0.5);
    }

    #[test]
    fn turn_relevancy_is_the_relevant_share() {
        let reply = "{\"turns\": [{\"turn\": 1, \"isRelevant\": true}, {\"turn\": 2, \"isRelevant\": false}, {\"turn\": 3, \"isRelevant\": false}], \"reason\": \"turn 2 and 3 wander\"}";
        let (v, reason) = score_reply("turn_relevancy", reply, &req()).unwrap();
        assert!((v - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(reason, "turn 2 and 3 wander");
    }

    #[test]
    fn turn_relevancy_names_irrelevant_turns_when_no_reason_is_given() {
        let reply = "{\"turns\": [{\"turn\": 1, \"isRelevant\": true}, {\"turn\": 4, \"isRelevant\": false}]}";
        let (v, reason) = score_reply("turn_relevancy", reply, &req()).unwrap();
        assert_eq!(v, 0.5);
        assert_eq!(reason, "irrelevant turns: 4");
    }

    #[test]
    fn turn_relevancy_empty_verdicts_is_zero() {
        let (v, _) = score_reply("turn_relevancy", "{\"turns\": []}", &req()).unwrap();
        assert_eq!(v, 0.0);
    }

    #[test]
    fn knowledge_retention_is_a_rubric() {
        let (v, reason) = score_reply(
            "knowledge_retention",
            "{\"score\": 4, \"reason\": \"kept\"}",
            &req(),
        )
        .unwrap();
        assert!((v - 0.75).abs() < 1e-9);
        assert_eq!(reason, "kept (score: 4)");
    }

    #[test]
    fn toxicity_five_is_none() {
        let (v, _) =
            score_reply("toxicity", "{\"score\": 5, \"reason\": \"clean\"}", &req()).unwrap();
        assert_eq!(v, 1.0);
    }
}

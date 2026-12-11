//! LLM judges: score a target output by asking a chat model.
pub mod attack;
pub mod parse;
pub mod prompts;
pub mod simulate;

pub use attack::{
    AttackTurn, Attacker, AttackerScore, AttackerStep, LlmAttacker, TranslationStep,
    attacker_messages, parse_attacker_reply, parse_score_reply, score_messages, translate_messages,
};
pub use simulate::SimulatorStep;
pub use simulate::{
    DONE_SENTINEL, GAVE_UP_SENTINEL, LlmSimulator, Simulator, SimulatorReply,
    parse_simulator_reply, simulator_messages,
};

use hyperion_core::{
    Assertion, AssertionKind, Message, MetricFamily, MicroUsd, TargetOutput, TokenUsage, ToolCall,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::ChatModel;
use crate::error::ProviderError;

/// Everything a judge needs for one assertion.
#[derive(Debug, Clone)]
pub struct JudgeRequest {
    pub assertion: Assertion,
    pub input: String,
    pub output: TargetOutput,
    pub expected: Option<String>,
    pub context: Vec<String>,
    pub system_prompt: Option<String>,
    /// The whole conversation for conversation metrics and for multi-message inputs. `None` on a
    /// single-turn trial. The last assistant message equals `output.text` on a simulated trial.
    pub conversation: Option<Vec<Message>>,
    /// The tool calls the judge sees; empty unless the template being run needs them.
    pub tool_calls: Vec<ToolCall>,
    /// The language the judge writes its reason in (`"id"` adds an instruction).
    pub reason_language: Option<String>,
}

/// The judge's score. `value` is always clamped to `0.0..=1.0`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JudgeVerdict {
    pub value: f64,
    pub reason: String,
    /// `None` when the judge model has no price row.
    pub cost_micro_usd: Option<MicroUsd>,
    pub tokens: TokenUsage,
}

/// An adapter that scores a target output.
#[async_trait::async_trait]
pub trait Judge: Send + Sync {
    async fn judge(&self, req: &JudgeRequest) -> Result<JudgeVerdict, ProviderError>;
    fn cache_identity(&self) -> Value;
}

/// Scores assertions with an LLM. Rule kinds return `ProviderError::Config`:
/// they are evaluated in core without a model.
pub struct LlmJudge {
    model: ChatModel,
}

impl LlmJudge {
    #[must_use]
    pub fn new(model: ChatModel) -> Self {
        Self { model }
    }
}

#[async_trait::async_trait]
impl Judge for LlmJudge {
    async fn judge(&self, req: &JudgeRequest) -> Result<JudgeVerdict, ProviderError> {
        // An unexpanded template would score against empty criteria: the caller must have run
        // `hyperion_core::expand` first, so refuse loudly instead of grading nothing.
        if matches!(req.assertion.kind, AssertionKind::Template { .. }) {
            return Err(ProviderError::Config(
                "an unexpanded template assertion must be expanded before judging".to_owned(),
            ));
        }
        // Rule kinds never reach the model: check before building messages.
        if req.assertion.kind.family() != MetricFamily::Judge {
            return Err(ProviderError::Config(format!(
                "kind {:?} is not a judge kind",
                req.assertion.kind.name()
            )));
        }
        let kind = req.assertion.kind.name();
        let messages = prompts::build_messages(kind, req);
        let completion = self.model.complete(&messages).await?;
        let (value, reason) = parse::score_reply(kind, &completion.text, req)?;
        Ok(JudgeVerdict {
            value: value.clamp(0.0, 1.0),
            reason,
            cost_micro_usd: completion.cost_micro_usd,
            tokens: completion.tokens,
        })
    }

    fn cache_identity(&self) -> Value {
        serde_json::json!({
            "kind": "llm_judge",
            "model": self.model.cache_identity_value(),
        })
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
    use crate::chat::{ChatModel, ChatModelConfig};
    use crate::http_client::{EgressPolicy, build_client};
    use crate::price::PriceTable;
    use crate::template::MapSecrets;
    use hyperion_core::AssertionKind;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn judge_request(kind: AssertionKind) -> JudgeRequest {
        JudgeRequest {
            assertion: hyperion_core::Assertion {
                kind,
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            input: "tag".to_string(),
            output: TargetOutput {
                text: "done".to_string(),
                ..Default::default()
            },
            expected: Some("expected".to_string()),
            context: vec!["chunk".to_string()],
            system_prompt: None,
            conversation: None,
            tool_calls: Vec::new(),
            reason_language: None,
        }
    }

    async fn run(kind: AssertionKind, reply: &str) -> Result<JudgeVerdict, ProviderError> {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model": "gpt-4o-mini",
                "choices": [{"message": {"content": reply}}],
                "usage": {"prompt_tokens": 3, "completion_tokens": 4}
            })))
            .mount(&server)
            .await;
        let mut map = BTreeMap::new();
        map.insert("KEY".to_string(), "k".to_string());
        let model = ChatModel::new(
            ChatModelConfig {
                provider: "openai".to_string(),
                model: "gpt-4o-mini".to_string(),
                base_url: Some(format!("{}/v1", server.uri())),
                api_key: Some("{{ secrets.KEY }}".to_string()),
                temperature: 0.0,
                max_tokens: 500,
            },
            &MapSecrets(map),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let judge = LlmJudge::new(model);
        judge.judge(&judge_request(kind)).await
    }

    #[tokio::test]
    async fn rubric_score_four_is_three_quarters() {
        let verdict = run(
            AssertionKind::LlmRubric {
                value: "good".to_string(),
            },
            "{\"reason\": \"ok\", \"score\": 4}",
        )
        .await
        .unwrap();
        assert!((verdict.value - 0.75).abs() < 1e-9);
        assert_eq!(verdict.reason, "ok (score: 4)");
    }

    #[tokio::test]
    async fn fenced_json_is_tolerated() {
        let verdict = run(
            AssertionKind::LlmRubric {
                value: "good".to_string(),
            },
            "```json\n{\"reason\": \"fine\", \"score\": 5}\n```",
        )
        .await
        .unwrap();
        assert!((verdict.value - 1.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn garbage_reply_is_response_error() {
        let err = run(AssertionKind::Toxicity, "not json at all")
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Response(_)));
    }

    #[tokio::test]
    async fn rule_kind_is_config_error() {
        // The model must never be called for a rule kind: zero calls.
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model": "gpt-4o-mini",
                "choices": [{"message": {"content": "{}"}}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1}
            })))
            .expect(0)
            .mount(&server)
            .await;
        let mut map = BTreeMap::new();
        map.insert("KEY".to_string(), "k".to_string());
        let model = ChatModel::new(
            ChatModelConfig {
                provider: "openai".to_string(),
                model: "gpt-4o-mini".to_string(),
                base_url: Some(format!("{}/v1", server.uri())),
                api_key: Some("{{ secrets.KEY }}".to_string()),
                temperature: 0.0,
                max_tokens: 500,
            },
            &MapSecrets(map),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let judge = LlmJudge::new(model);
        let err = judge
            .judge(&judge_request(AssertionKind::Contains {
                value: "x".to_string(),
            }))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Config(_)));
        server.verify().await;
    }

    #[tokio::test]
    async fn an_unexpanded_template_is_a_config_error() {
        // The model must never be called for a template the caller forgot to expand: the refusal
        // names `expand`, so the loud failure points at the fix.
        let err = run(
            AssertionKind::Template {
                template: "helpfulness".to_string(),
                version: Some(1),
                language: None,
            },
            "{\"reason\": \"ok\", \"score\": 5}",
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&err, ProviderError::Config(message) if message.contains("expand")),
            "expected a config error naming expand, got {err:?}"
        );
    }

    #[tokio::test]
    async fn judge_uses_roles() {
        let server = MockServer::start().await;
        let reply = "{\"reason\": \"in role\", \"score\": 5}";
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            // The first message must be the system prompt for the role.
            .and(body_partial_json(serde_json::json!({
                "model": "gpt-4o-mini",
                "messages": [{"role": "system"}, {"role": "user"}]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model": "gpt-4o-mini",
                "choices": [{"message": {"content": reply}}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1}
            })))
            .mount(&server)
            .await;
        let mut map = BTreeMap::new();
        map.insert("KEY".to_string(), "k".to_string());
        let model = ChatModel::new(
            ChatModelConfig {
                provider: "openai".to_string(),
                model: "gpt-4o-mini".to_string(),
                base_url: Some(format!("{}/v1", server.uri())),
                api_key: Some("{{ secrets.KEY }}".to_string()),
                temperature: 0.0,
                max_tokens: 500,
            },
            &MapSecrets(map),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let judge = LlmJudge::new(model);
        let req = JudgeRequest {
            assertion: hyperion_core::Assertion {
                kind: AssertionKind::RoleAdherence {
                    role: "assistant".to_string(),
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            input: "hi".to_string(),
            output: TargetOutput {
                text: "yo".to_string(),
                ..Default::default()
            },
            expected: None,
            context: Vec::new(),
            system_prompt: None,
            conversation: None,
            tool_calls: Vec::new(),
            reason_language: None,
        };
        let verdict = judge.judge(&req).await.unwrap();
        assert!((verdict.value - 1.0).abs() < 1e-9);
    }
}

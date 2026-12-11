//! Chat-completion model used by judges. Reuses the OpenAI and Anthropic
//! target adapters rather than duplicating their request/response code.
use std::collections::BTreeMap;
use std::sync::Arc;

use hyperion_core::{Message, MicroUsd, TokenUsage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ProviderError;
use crate::http_client::EgressPolicy;
use crate::price::PriceTable;
use crate::target::{Target, TargetConfig, TargetRequest, build_target};
use crate::template::SecretResolver;

const CHAT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletion {
    pub text: String,
    pub tokens: TokenUsage,
    /// `None` when the model has no price row.
    pub cost_micro_usd: Option<MicroUsd>,
    pub latency_ms: u64,
}

fn default_temperature() -> f64 {
    0.0
}

fn default_max_tokens() -> u32 {
    1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatModelConfig {
    /// `"openai"` or `"anthropic"`.
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default = "default_temperature")]
    pub temperature: f64,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
}

/// Cloned for a judge and a simulator built from the same configuration: one model, two roles.
#[derive(Clone)]
pub struct ChatModel {
    config: ChatModelConfig,
    inner: Arc<dyn Target>,
}

impl std::fmt::Debug for ChatModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatModel")
            .field("provider", &self.config.provider)
            .field("model", &self.config.model)
            .finish_non_exhaustive()
    }
}

impl ChatModel {
    /// Builds a chat model from config. The api key template (or its default
    /// per provider) is resolved up front.
    pub fn new(
        config: ChatModelConfig,
        secrets: &dyn SecretResolver,
        client: reqwest::Client,
        policy: EgressPolicy,
        prices: Arc<PriceTable>,
    ) -> Result<Self, ProviderError> {
        let template = match config.provider.as_str() {
            "openai" => config
                .api_key
                .clone()
                .unwrap_or_else(|| "{{ secrets.OPENAI_API_KEY }}".to_string()),
            "anthropic" => config
                .api_key
                .clone()
                .unwrap_or_else(|| "{{ secrets.ANTHROPIC_API_KEY }}".to_string()),
            other => {
                return Err(ProviderError::Config(format!(
                    "unknown chat provider {other:?}"
                )));
            }
        };
        let target_config = match config.provider.as_str() {
            "openai" => TargetConfig::Openai(crate::target::OpenAiConfig {
                base_url: config
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
                model: config.model.clone(),
                api_key: template,
                system_prompt: None,
                temperature: Some(config.temperature),
                max_tokens: Some(config.max_tokens),
                tools: None,
                extra_body: None,
            }),
            _ => TargetConfig::Anthropic(crate::target::AnthropicConfig {
                base_url: config
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.anthropic.com".to_string()),
                model: config.model.clone(),
                api_key: template,
                system_prompt: None,
                temperature: Some(config.temperature),
                max_tokens: config.max_tokens,
                tools: None,
            }),
        };
        let inner = build_target(&target_config, secrets, client, policy, prices)?;
        Ok(Self { config, inner })
    }

    #[must_use]
    pub fn model_name(&self) -> &str {
        &self.config.model
    }

    /// Cache identity: provider and model only, never secrets.
    #[must_use]
    pub fn cache_identity_value(&self) -> Value {
        serde_json::json!({
            "kind": "chat",
            "provider": self.config.provider,
            "model": self.config.model,
            "baseUrl": self.config.base_url,
        })
    }

    /// Runs one completion.
    pub async fn complete(&self, messages: &[Message]) -> Result<ChatCompletion, ProviderError> {
        let req = TargetRequest {
            messages: messages.to_vec(),
            vars: BTreeMap::new(),
            trial_index: 0,
            timeout_ms: CHAT_TIMEOUT_MS,
            traceparent: None,
        };
        let out = self.inner.call(&req).await?;
        Ok(ChatCompletion {
            text: out.text,
            tokens: out.tokens,
            cost_micro_usd: out.cost_micro_usd,
            latency_ms: out.latency_ms,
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
    use crate::http_client::{EgressPolicy, build_client};
    use crate::template::MapSecrets;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn completes_via_openai() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model": "gpt-4o-mini",
                "choices": [{"message": {"content": "judged"}}],
                "usage": {"prompt_tokens": 5, "completion_tokens": 5}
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
                max_tokens: 100,
            },
            &MapSecrets(map),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let out = model
            .complete(&[Message {
                role: hyperion_core::Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }])
            .await
            .unwrap();
        assert_eq!(out.text, "judged");
        assert_eq!((out.tokens.input, out.tokens.output), (5, 5));
    }

    #[test]
    fn unknown_provider_is_config_error() {
        let err = ChatModel::new(
            ChatModelConfig {
                provider: "other".to_string(),
                model: "m".to_string(),
                base_url: None,
                api_key: Some("x".to_string()),
                temperature: 0.0,
                max_tokens: 100,
            },
            &MapSecrets::default(),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap_err();
        assert!(matches!(err, ProviderError::Config(_)));
    }
}

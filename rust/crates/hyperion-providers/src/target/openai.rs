//! OpenAI-compatible target: POST `{baseUrl}/chat/completions`.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use hyperion_core::{Role, TargetOutput, TokenUsage, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Target, TargetRequest, role_name, template_context};
use crate::error::ProviderError;
use crate::http_client::execute_with_retries;
use crate::price::PriceTable;
use crate::template::render_str;

fn default_base_url() -> String {
    "https://api.openai.com/v1".to_string()
}

fn default_api_key() -> String {
    "{{ secrets.OPENAI_API_KEY }}".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenAiConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_api_key")]
    pub api_key: String,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub tools: Option<Value>,
    #[serde(default)]
    pub extra_body: Option<Value>,
}

pub struct OpenAiTarget {
    config: OpenAiConfig,
    secrets: BTreeMap<String, String>,
    client: reqwest::Client,
    prices: Arc<PriceTable>,
}

impl OpenAiTarget {
    #[must_use]
    pub fn new(
        config: OpenAiConfig,
        secrets: BTreeMap<String, String>,
        client: reqwest::Client,
        prices: Arc<PriceTable>,
    ) -> Self {
        Self {
            config,
            secrets,
            client,
            prices,
        }
    }
}

/// Builds the OpenAI chat-completions request body. Shared with `chat.rs` so
/// judges reuse the same request shape.
pub fn build_request_body(
    config: &OpenAiConfig,
    req: &TargetRequest,
    secrets: &BTreeMap<String, String>,
) -> Result<Value, ProviderError> {
    let ctx = template_context(req, secrets);
    let mut messages = Vec::new();
    if let Some(prompt) = &config.system_prompt {
        messages.push(serde_json::json!({"role": "system", "content": render_str(prompt, &ctx)?}));
    }
    for m in &req.messages {
        messages.push(serde_json::json!({"role": role_name(m.role), "content": m.content}));
    }
    let mut body = serde_json::json!({
        "model": config.model,
        "messages": messages,
    });
    let obj = body
        .as_object_mut()
        .ok_or_else(|| ProviderError::Config("request body must be an object".to_string()))?;
    if let Some(t) = config.temperature {
        obj.insert("temperature".to_string(), serde_json::json!(t));
    }
    if let Some(m) = config.max_tokens {
        obj.insert("max_tokens".to_string(), serde_json::json!(m));
    }
    if let Some(tools) = &config.tools {
        obj.insert("tools".to_string(), tools.clone());
    }
    if let Some(extra) = &config.extra_body {
        let extra = crate::template::render_json(extra, &ctx)?;
        if let Some(extra_obj) = extra.as_object() {
            for (k, v) in extra_obj {
                obj.insert(k.clone(), v.clone());
            }
        } else {
            obj.insert("extra".to_string(), extra);
        }
    }
    Ok(body)
}

/// Parses an OpenAI chat-completions response. Shared with `chat.rs`.
pub fn parse_response(
    parsed: &Value,
    prices: &PriceTable,
    fallback_model: &str,
    latency_ms: u64,
) -> Result<TargetOutput, ProviderError> {
    let choice = parsed
        .pointer("/choices/0")
        .ok_or_else(|| ProviderError::Response("choices/0 not found".to_string()))?;
    let message = choice
        .get("message")
        .ok_or_else(|| ProviderError::Response("choices/0/message not found".to_string()))?;
    let text = message
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or_default()
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(|c| c.as_array()) {
        for (i, call) in calls.iter().enumerate() {
            let function = call
                .pointer("/function")
                .ok_or_else(|| ProviderError::Response(format!("tool call {i} has no function")))?;
            let name = function
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .to_string();
            if name.is_empty() {
                return Err(ProviderError::Response(format!(
                    "tool call {i} has no name"
                )));
            }
            let raw_args = function.get("arguments").cloned().unwrap_or(Value::Null);
            let arguments = match &raw_args {
                Value::String(s) => {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone()))
                }
                other => other.clone(),
            };
            tool_calls.push(ToolCall { name, arguments });
        }
    }
    let usage = parsed.get("usage");
    let input = usage
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(|n| n.as_u64())
        .unwrap_or(0);
    let output = usage
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|n| n.as_u64())
        .unwrap_or(0);
    let tokens = TokenUsage { input, output };
    let model = parsed
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or(fallback_model);
    let cost_micro_usd = prices.cost(model, tokens);
    Ok(TargetOutput {
        text,
        tool_calls,
        retrieved_context: Vec::new(),
        latency_ms,
        tokens,
        cost_micro_usd,
        raw: super::http::truncate_raw_pub(parsed),
        trace_id: None,
    })
}

#[async_trait::async_trait]
impl Target for OpenAiTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        let ctx = template_context(req, &self.secrets);
        let api_key = render_str(&self.config.api_key, &ctx)?;
        let body = build_request_body(&self.config, req, &self.secrets)?;
        let url = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), format!("Bearer {api_key}"));
        if let Some(traceparent) = &req.traceparent {
            headers.insert("traceparent".to_string(), traceparent.clone());
        }
        let started = Instant::now();
        let sent = execute_with_retries(
            &self.client,
            "POST",
            &url,
            &headers,
            Some(&body),
            req.timeout_ms,
        )
        .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis().min(u128::from(u32::MAX)))
            .unwrap_or(u64::MAX);
        let parsed: Value = serde_json::from_slice(&sent.body)
            .map_err(|_| ProviderError::Response("response was not valid JSON".to_string()))?;
        let mut out = parse_response(&parsed, &self.prices, &self.config.model, latency_ms)?;
        out.trace_id = sent
            .headers
            .get("traceparent")
            .or_else(|| sent.headers.get("x-trace-id"))
            .cloned();
        if out.raw.is_null() {
            out.raw = super::http::truncate_raw_pub(&parsed);
        }
        // Role Tool messages are passed through as-is; nothing to rewrite.
        let _ = Role::User;
        Ok(out)
    }

    fn cache_identity(&self) -> Value {
        serde_json::json!({
            "kind": "openai",
            "baseUrl": self.config.base_url,
            "model": self.config.model,
            "systemPrompt": self.config.system_prompt,
            "temperature": self.config.temperature,
            "maxTokens": self.config.max_tokens,
            "tools": self.config.tools,
            "extraBody": self.config.extra_body,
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
    use std::sync::Arc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn text_tool_call_and_usage() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "hi there", "tool_calls": [
                {"function": {"name": "search", "arguments": "{\"q\": \"x\"}"}}
            ]}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 20}
        });
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        let cfg = OpenAiConfig {
            base_url: format!("{}/v1", server.uri()),
            model: "gpt-4o-mini".to_string(),
            api_key: "{{ secrets.KEY }}".to_string(),
            system_prompt: None,
            temperature: None,
            max_tokens: None,
            tools: None,
            extra_body: None,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "k".to_string());
        let target = OpenAiTarget::new(
            cfg,
            secrets,
            reqwest::Client::new(),
            Arc::new(PriceTable::builtin()),
        );
        let req = TargetRequest {
            messages: vec![hyperion_core::Message {
                role: hyperion_core::Role::User,
                content: "hi".to_string(),
            }],
            ..Default::default()
        };
        let out = target.call(&req).await.unwrap();
        assert_eq!(out.text, "hi there");
        assert_eq!(out.tool_calls.len(), 1);
        assert_eq!(out.tool_calls[0].arguments, serde_json::json!({"q": "x"}));
        assert_eq!((out.tokens.input, out.tokens.output), (10, 20));
        assert_eq!(out.cost_micro_usd.0, 14);
    }

    #[tokio::test]
    async fn null_content_is_empty() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{"message": {"content": null}}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1}
            })))
            .mount(&server)
            .await;
        let cfg = OpenAiConfig {
            base_url: format!("{}/v1", server.uri()),
            model: "gpt-4o-mini".to_string(),
            api_key: "{{ secrets.KEY }}".to_string(),
            system_prompt: None,
            temperature: None,
            max_tokens: None,
            tools: None,
            extra_body: None,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "k".to_string());
        let target = OpenAiTarget::new(
            cfg,
            secrets,
            reqwest::Client::new(),
            Arc::new(PriceTable::builtin()),
        );
        let out = target.call(&TargetRequest::default()).await.unwrap();
        assert_eq!(out.text, "");
    }
}

//! OpenAI-compatible target: POST `{baseUrl}/chat/completions`.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use hyperion_core::{Role, TargetOutput, TokenUsage, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Target, TargetRequest, role_name, template_context};
use crate::error::ProviderError;
use crate::http_client::{EgressPolicy, Runner, latency_since, trace_id_from_headers};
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
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
}

impl OpenAiTarget {
    #[must_use]
    pub fn new(
        config: OpenAiConfig,
        secrets: BTreeMap<String, String>,
        client: reqwest::Client,
        policy: EgressPolicy,
        prices: Arc<PriceTable>,
    ) -> Self {
        Self {
            config,
            secrets,
            client,
            policy,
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
        match m.role {
            Role::Tool => match &m.tool_call_id {
                Some(id) => messages.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": m.content,
                })),
                // A conversation written before tool ids existed still renders as a user result.
                None => messages
                    .push(serde_json::json!({"role": "user", "content": format!("Tool result: {}", m.content)})),
            },
            Role::Assistant if !m.tool_calls.is_empty() => {
                let calls: Vec<serde_json::Value> = m
                    .tool_calls
                    .iter()
                    .map(|call| {
                        serde_json::json!({
                            "id": call.id,
                            "type": "function",
                            "function": {
                                "name": call.name,
                                "arguments": arguments_string(&call.arguments),
                            }
                        })
                    })
                    .collect();
                messages.push(serde_json::json!({
                    "role": "assistant",
                    "content": m.content,
                    "tool_calls": calls,
                }));
            }
            role => messages.push(serde_json::json!({"role": role_name(role), "content": m.content})),
        }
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

/// OpenAI takes tool arguments as a JSON string; a value already stored as one is not re-encoded.
fn arguments_string(arguments: &serde_json::Value) -> String {
    match arguments {
        serde_json::Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "{}".to_owned()),
    }
}

/// Parses an OpenAI chat-completions response. Shared with `chat.rs`.
/// Token counts must be non-negative integers when present; anything else
/// is a response error rather than a silent 0.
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
    let token = |name: &str| -> Result<u64, ProviderError> {
        match usage.and_then(|u| u.get(name)) {
            None => Ok(0),
            Some(value) => super::http::token_count_value(value).ok_or_else(|| {
                ProviderError::Response(format!("usage.{name} is not a non-negative integer"))
            }),
        }
    };
    let tokens = TokenUsage {
        input: token("prompt_tokens")?,
        output: token("completion_tokens")?,
    };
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
        conversation: None,
        conversation_end: None,
        attack: None,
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
        // LLM completions are idempotent: 5xx/429 still retry.
        let sent = Runner::new(&self.client, &self.policy)
            .execute_with_retries("POST", &url, &headers, Some(&body), req.timeout_ms, true)
            .await?;
        let latency_ms = latency_since(started);
        let parsed: Value = serde_json::from_slice(&sent.body)
            .map_err(|_| ProviderError::Response("response was not valid JSON".to_string()))?;
        let mut out = parse_response(&parsed, &self.prices, &self.config.model, latency_ms)?;
        out.trace_id = trace_id_from_headers(&sent.headers);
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
    use crate::http_client::{EgressPolicy, build_client};
    use std::sync::Arc;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn assistant_tool_call_and_tool_result_keep_the_tool_shape() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(serde_json::json!({
                "messages": [
                    {"role": "user", "content": "hi"},
                    {"role": "assistant", "content": "checking", "tool_calls": [
                        {"id": "call_1", "type": "function", "function": {
                            "name": "lookup", "arguments": "{\"id\":\"x\"}"
                        }}
                    ]},
                    {"role": "tool", "tool_call_id": "call_1", "content": "lookup done"}
                ]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{"message": {"content": "done"}}],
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
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let req = TargetRequest {
            messages: vec![
                hyperion_core::Message {
                    role: hyperion_core::Role::User,
                    content: "hi".to_string(),
                    ..Default::default()
                },
                hyperion_core::Message {
                    role: hyperion_core::Role::Assistant,
                    content: "checking".to_string(),
                    tool_calls: vec![hyperion_core::MessageToolCall {
                        id: "call_1".to_string(),
                        name: "lookup".to_string(),
                        arguments: serde_json::json!({"id": "x"}),
                    }],
                    ..Default::default()
                },
                hyperion_core::Message {
                    role: hyperion_core::Role::Tool,
                    content: "lookup done".to_string(),
                    tool_call_id: Some("call_1".to_string()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = target.call(&req).await.unwrap();
        assert_eq!(out.text, "done");
        server.verify().await;
    }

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
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let req = TargetRequest {
            messages: vec![hyperion_core::Message {
                role: hyperion_core::Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = target.call(&req).await.unwrap();
        assert_eq!(out.text, "hi there");
        assert_eq!(out.tool_calls.len(), 1);
        assert_eq!(out.tool_calls[0].arguments, serde_json::json!({"q": "x"}));
        assert_eq!((out.tokens.input, out.tokens.output), (10, 20));
        assert_eq!(out.cost_micro_usd, Some(hyperion_core::MicroUsd(14)));
    }

    #[tokio::test]
    async fn tool_message_renders_as_user_result() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(wiremock::matchers::body_partial_json(serde_json::json!({
                "messages": [
                    {"role": "user", "content": "hi"},
                    {"role": "user", "content": "Tool result: lookup done"}
                ]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{"message": {"content": "done"}}],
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
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let req = TargetRequest {
            messages: vec![
                hyperion_core::Message {
                    role: hyperion_core::Role::User,
                    content: "hi".to_string(),
                    ..Default::default()
                },
                hyperion_core::Message {
                    role: hyperion_core::Role::Tool,
                    content: "lookup done".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = target.call(&req).await.unwrap();
        assert_eq!(out.text, "done");
        server.verify().await;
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
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let out = target.call(&TargetRequest::default()).await.unwrap();
        assert_eq!(out.text, "");
    }
}

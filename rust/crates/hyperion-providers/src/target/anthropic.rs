//! Anthropic target: POST `{baseUrl}/v1/messages`.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use hyperion_core::{Role, TargetOutput, TokenUsage, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Target, TargetRequest, template_context};
use crate::error::ProviderError;
use crate::http_client::{EgressPolicy, Runner, latency_since, trace_id_from_headers};
use crate::price::PriceTable;
use crate::template::render_str;

fn default_base_url() -> String {
    "https://api.anthropic.com".to_string()
}

fn default_api_key() -> String {
    "{{ secrets.ANTHROPIC_API_KEY }}".to_string()
}

fn default_max_tokens() -> u32 {
    1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnthropicConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_api_key")]
    pub api_key: String,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub tools: Option<Value>,
}

pub struct AnthropicTarget {
    config: AnthropicConfig,
    secrets: BTreeMap<String, String>,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
}

impl AnthropicTarget {
    #[must_use]
    pub fn new(
        config: AnthropicConfig,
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

/// Builds the Anthropic messages request body. Shared with `chat.rs`.
pub fn build_request_body(
    config: &AnthropicConfig,
    req: &TargetRequest,
    secrets: &BTreeMap<String, String>,
) -> Result<Value, ProviderError> {
    let ctx = template_context(req, secrets);
    let mut system_parts: Vec<String> = Vec::new();
    if let Some(prompt) = &config.system_prompt {
        system_parts.push(render_str(prompt, &ctx)?);
    }
    let mut messages = Vec::new();
    for m in &req.messages {
        match m.role {
            Role::System => system_parts.push(m.content.clone()),
            Role::User => messages.push(serde_json::json!({"role": "user", "content": m.content})),
            Role::Assistant if !m.tool_calls.is_empty() => {
                let mut blocks = Vec::new();
                if !m.content.is_empty() {
                    blocks.push(serde_json::json!({"type": "text", "text": m.content}));
                }
                for call in &m.tool_calls {
                    blocks.push(serde_json::json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": tool_input(&call.arguments),
                    }));
                }
                messages.push(serde_json::json!({"role": "assistant", "content": blocks}));
            }
            Role::Assistant => {
                messages.push(serde_json::json!({"role": "assistant", "content": m.content}))
            }
            Role::Tool => match &m.tool_call_id {
                Some(id) => messages.push(serde_json::json!({
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": m.content,
                    }],
                })),
                // A conversation written before tool ids existed still renders as a user result.
                None => messages
                    .push(serde_json::json!({"role": "user", "content": format!("Tool result: {}", m.content)})),
            },
        }
    }
    let mut body = serde_json::json!({
        "model": config.model,
        "messages": messages,
        "max_tokens": config.max_tokens,
    });
    let obj = body
        .as_object_mut()
        .ok_or_else(|| ProviderError::Config("request body must be an object".to_string()))?;
    if !system_parts.is_empty() {
        obj.insert(
            "system".to_string(),
            Value::String(system_parts.join("\n\n")),
        );
    }
    if let Some(t) = config.temperature {
        obj.insert("temperature".to_string(), serde_json::json!(t));
    }
    if let Some(tools) = &config.tools {
        obj.insert("tools".to_string(), tools.clone());
    }
    Ok(body)
}

/// Anthropic takes tool input as a JSON object; a value stored as a JSON string is parsed once.
fn tool_input(arguments: &serde_json::Value) -> serde_json::Value {
    match arguments {
        serde_json::Value::String(text) => {
            serde_json::from_str(text).unwrap_or_else(|_| serde_json::json!({"input": text}))
        }
        other => other.clone(),
    }
}

/// Parses an Anthropic messages response. Shared with `chat.rs`.
pub fn parse_response(
    parsed: &Value,
    prices: &PriceTable,
    fallback_model: &str,
    latency_ms: u64,
) -> Result<TargetOutput, ProviderError> {
    let blocks = parsed
        .get("content")
        .and_then(|c| c.as_array())
        .ok_or_else(|| ProviderError::Response("content not found".to_string()))?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(|t| t.as_str()) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                }
            }
            Some("tool_use") => {
                let name = block
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_string();
                if name.is_empty() {
                    return Err(ProviderError::Response(format!(
                        "tool_use block {i} has no name"
                    )));
                }
                let arguments = block.get("input").cloned().unwrap_or(Value::Null);
                tool_calls.push(ToolCall { name, arguments });
            }
            _ => {}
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
    // Cache tokens are input too: prompt caching still costs a read.
    let input = token("input_tokens")?
        + token("cache_creation_input_tokens")?
        + token("cache_read_input_tokens")?;
    let tokens = TokenUsage {
        input,
        output: token("output_tokens")?,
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
impl Target for AnthropicTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        let ctx = template_context(req, &self.secrets);
        let api_key = render_str(&self.config.api_key, &ctx)?;
        let body = build_request_body(&self.config, req, &self.secrets)?;
        let url = format!("{}/v1/messages", self.config.base_url.trim_end_matches('/'));
        let mut headers = BTreeMap::new();
        headers.insert("x-api-key".to_string(), api_key);
        headers.insert("anthropic-version".to_string(), "2023-06-01".to_string());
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
            "kind": "anthropic",
            "baseUrl": self.config.base_url,
            "model": self.config.model,
            "systemPrompt": self.config.system_prompt,
            "temperature": self.config.temperature,
            "maxTokens": self.config.max_tokens,
            "tools": self.config.tools,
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
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn assistant_tool_call_and_tool_result_use_anthropic_blocks() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(header("x-api-key", "secret-key"))
            .and(header("anthropic-version", "2023-06-01"))
            .and(body_partial_json(serde_json::json!({
                "messages": [
                    {"role": "user", "content": "hi"},
                    {"role": "assistant", "content": [
                        {"type": "text", "text": "checking"},
                        {"type": "tool_use", "id": "call_1", "name": "lookup", "input": {"id": "x"}}
                    ]},
                    {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": "call_1", "content": "lookup done"}
                    ]}
                ]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "content": [{"type": "text", "text": "done"}],
                "usage": {"input_tokens": 1, "output_tokens": 1},
                "model": "claude-3-5-haiku-20241022"
            })))
            .mount(&server)
            .await;
        let cfg = AnthropicConfig {
            base_url: server.uri(),
            model: "claude-3-5-haiku".to_string(),
            api_key: "{{ secrets.KEY }}".to_string(),
            system_prompt: None,
            temperature: None,
            max_tokens: 1024,
            tools: None,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "secret-key".to_string());
        let target = AnthropicTarget::new(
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
    async fn system_text_and_tool_use() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "content": [
                {"type": "text", "text": "hello"},
                {"type": "tool_use", "id": "t1", "name": "search", "input": {"q": "x"}}
            ],
            "usage": {"input_tokens": 5, "output_tokens": 7},
            "model": "claude-3-5-haiku-20241022"
        });
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(header("x-api-key", "secret-key"))
            .and(header("anthropic-version", "2023-06-01"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        let cfg = AnthropicConfig {
            base_url: server.uri(),
            model: "claude-3-5-haiku".to_string(),
            api_key: "{{ secrets.KEY }}".to_string(),
            system_prompt: None,
            temperature: None,
            max_tokens: 1024,
            tools: None,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "secret-key".to_string());
        let target = AnthropicTarget::new(
            cfg,
            secrets,
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let req = TargetRequest {
            messages: vec![
                hyperion_core::Message {
                    role: hyperion_core::Role::System,
                    content: "sys".to_string(),
                    ..Default::default()
                },
                hyperion_core::Message {
                    role: hyperion_core::Role::User,
                    content: "hi".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = target.call(&req).await.unwrap();
        assert_eq!(out.text, "hello");
        assert_eq!(out.tool_calls.len(), 1);
        assert_eq!(out.tool_calls[0].name, "search");
        assert_eq!((out.tokens.input, out.tokens.output), (5, 7));
        // (5*800000 + 7*4000000)/1e6 = 32.
        assert_eq!(out.cost_micro_usd, Some(hyperion_core::MicroUsd(32)));
    }

    #[tokio::test]
    async fn cache_tokens_count_as_input() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "content": [{"type": "text", "text": "hi"}],
            "usage": {"input_tokens": 5, "output_tokens": 7,
                      "cache_creation_input_tokens": 3, "cache_read_input_tokens": 2},
            "model": "claude-3-5-haiku-20241022"
        });
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        let cfg = AnthropicConfig {
            base_url: server.uri(),
            model: "claude-3-5-haiku".to_string(),
            api_key: "{{ secrets.KEY }}".to_string(),
            system_prompt: None,
            temperature: None,
            max_tokens: 1024,
            tools: None,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "k".to_string());
        let target = AnthropicTarget::new(
            cfg,
            secrets,
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        );
        let out = target.call(&TargetRequest::default()).await.unwrap();
        assert_eq!(out.tokens.input, 10);
        assert_eq!(out.tokens.output, 7);
    }
}

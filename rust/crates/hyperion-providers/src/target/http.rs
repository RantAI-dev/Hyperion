//! Generic HTTP target: a templated request with JSON-pointer response mapping.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use hyperion_core::{TargetOutput, TokenUsage, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Target, TargetRequest, template_context};
use crate::error::ProviderError;
use crate::http_client::execute_with_retries;
use crate::price::PriceTable;
use crate::template::{render_json, render_str};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponseMapping {
    /// JSON Pointer into the response body for the assistant text. `""` means
    /// the whole body as a string, for non-JSON text responses.
    pub text: String,
    #[serde(default)]
    pub tool_calls: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub tokens_input: Option<String>,
    #[serde(default)]
    pub tokens_output: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

fn default_method() -> String {
    "POST".to_string()
}

fn default_body() -> Option<Value> {
    Some(serde_json::json!({"input": "{{ input }}"}))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpTargetConfig {
    #[serde(default = "default_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_body")]
    pub body: Option<Value>,
    pub response: ResponseMapping,
}

pub struct HttpTarget {
    config: HttpTargetConfig,
    secrets: BTreeMap<String, String>,
    client: reqwest::Client,
    prices: Arc<PriceTable>,
}

impl HttpTarget {
    #[must_use]
    pub fn new(
        config: HttpTargetConfig,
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

#[async_trait::async_trait]
impl Target for HttpTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        let ctx = template_context(req, &self.secrets);
        let url = render_str(&self.config.url, &ctx)?;
        let mut headers = BTreeMap::new();
        for (name, value_template) in &self.config.headers {
            headers.insert(name.clone(), render_str(value_template, &ctx)?);
        }
        if let Some(traceparent) = &req.traceparent {
            headers.insert("traceparent".to_string(), traceparent.clone());
        }
        let body = match &self.config.body {
            Some(template) => Some(render_json(template, &ctx)?),
            None => None,
        };
        let started = Instant::now();
        let sent = execute_with_retries(
            &self.client,
            &self.config.method,
            &url,
            &headers,
            body.as_ref(),
            req.timeout_ms,
        )
        .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis().min(u128::from(u32::MAX)))
            .unwrap_or(u64::MAX);
        build_output(&sent, &self.config.response, &self.prices, latency_ms)
    }

    fn cache_identity(&self) -> Value {
        serde_json::json!({
            "kind": "http",
            "method": self.config.method,
            "url": self.config.url,
            "headers": self.config.headers,
            "body": self.config.body,
            "response": self.config.response,
        })
    }
}

fn build_output(
    sent: &crate::http_client::SentResponse,
    mapping: &ResponseMapping,
    prices: &PriceTable,
    latency_ms: u64,
) -> Result<TargetOutput, ProviderError> {
    let text = if mapping.text.is_empty() {
        String::from_utf8_lossy(&sent.body).to_string()
    } else {
        let parsed: Value = serde_json::from_slice(&sent.body).unwrap_or(Value::Null);
        let value = pointer_or_error(&parsed, &mapping.text)?;
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_string)
    };
    let parsed: Value = serde_json::from_slice(&sent.body).unwrap_or(Value::Null);
    let tool_calls = match &mapping.tool_calls {
        None => Vec::new(),
        Some(pointer) => parse_tool_calls(&parsed, pointer)?,
    };
    let retrieved_context = match &mapping.context {
        None => Vec::new(),
        Some(pointer) => parse_context(&parsed, pointer)?,
    };
    let tokens_input = pointer_as_u64(&parsed, mapping.tokens_input.as_deref())?;
    let tokens_output = pointer_as_u64(&parsed, mapping.tokens_output.as_deref())?;
    let tokens = TokenUsage {
        input: tokens_input,
        output: tokens_output,
    };
    let model = pointer_as_string(&parsed, mapping.model.as_deref())?;
    let cost_micro_usd = model.map_or(hyperion_core::MicroUsd(0), |m| prices.cost(&m, tokens));
    let trace_id = sent
        .headers
        .get("traceparent")
        .or_else(|| sent.headers.get("x-trace-id"))
        .cloned();
    Ok(TargetOutput {
        text,
        tool_calls,
        retrieved_context,
        latency_ms,
        tokens,
        cost_micro_usd,
        raw: truncate_raw(&parsed),
        trace_id,
    })
}

/// Keeps `raw` bounded: when the serialised body exceeds 32 KiB, stores a marker.
pub fn truncate_raw_pub(parsed: &Value) -> Value {
    truncate_raw(parsed)
}

fn truncate_raw(parsed: &Value) -> Value {
    let serialised = serde_json::to_string(parsed).unwrap_or_default();
    if serialised.len() > 32 * 1024 {
        serde_json::json!({"truncated": true})
    } else {
        parsed.clone()
    }
}

fn pointer_or_error(parsed: &Value, pointer: &str) -> Result<Value, ProviderError> {
    parsed
        .pointer(pointer)
        .cloned()
        .ok_or_else(|| ProviderError::Response(format!("{pointer} not found")))
}

fn parse_tool_calls(parsed: &Value, pointer: &str) -> Result<Vec<ToolCall>, ProviderError> {
    let value = pointer_or_error(parsed, pointer)?;
    let items = value
        .as_array()
        .ok_or_else(|| ProviderError::Response(format!("{pointer} is not an array")))?;
    let mut calls = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or_default()
            .to_string();
        let arguments = item.get("arguments").cloned().unwrap_or(Value::Null);
        if name.is_empty() {
            return Err(ProviderError::Response(format!(
                "tool call {i} has no name"
            )));
        }
        calls.push(ToolCall { name, arguments });
    }
    Ok(calls)
}

fn parse_context(parsed: &Value, pointer: &str) -> Result<Vec<String>, ProviderError> {
    let value = pointer_or_error(parsed, pointer)?;
    let items = value
        .as_array()
        .ok_or_else(|| ProviderError::Response(format!("{pointer} is not an array")))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item.as_str() {
            Some(s) => out.push(s.to_string()),
            None => {
                return Err(ProviderError::Response(format!(
                    "{pointer} is not an array of strings"
                )));
            }
        }
    }
    Ok(out)
}

fn pointer_as_u64(parsed: &Value, pointer: Option<&str>) -> Result<u64, ProviderError> {
    match pointer {
        None => Ok(0),
        Some(p) => pointer_or_error_number(parsed, p),
    }
}

fn pointer_or_error_number(parsed: &Value, pointer: &str) -> Result<u64, ProviderError> {
    let value = pointer_or_error(parsed, pointer)?;
    if let Some(n) = value.as_u64() {
        return Ok(n);
    }
    if let Some(n) = value.as_f64() {
        return Ok(n as u64);
    }
    if let Some(s) = value.as_str()
        && let Ok(n) = s.parse::<u64>()
    {
        return Ok(n);
    }
    Err(ProviderError::Response(format!(
        "{pointer} is not a number"
    )))
}

fn pointer_as_string(
    parsed: &Value,
    pointer: Option<&str>,
) -> Result<Option<String>, ProviderError> {
    match pointer {
        None => Ok(None),
        Some(p) => Ok(Some(
            pointer_or_error(parsed, p)?
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )),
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
    use hyperion_core::{Message, Role};
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn request(text: &str) -> TargetRequest {
        TargetRequest {
            messages: vec![Message {
                role: Role::User,
                content: text.to_string(),
            }],
            vars: BTreeMap::new(),
            trial_index: 0,
            timeout_ms: 10_000,
            traceparent: Some("00-abc-def-01".to_string()),
        }
    }

    fn target(server: &MockServer, header: &str, mapping: ResponseMapping) -> Arc<dyn Target> {
        let mut headers = BTreeMap::new();
        headers.insert("X-Api-Key".to_string(), header.to_string());
        let cfg = HttpTargetConfig {
            method: "POST".to_string(),
            url: format!("{}/t", server.uri()),
            headers,
            body: Some(serde_json::json!({"q": "{{ input }}"})),
            response: mapping,
        };
        let mut secrets = BTreeMap::new();
        secrets.insert("KEY".to_string(), "s-secret".to_string());
        Arc::new(HttpTarget::new(
            cfg,
            secrets,
            reqwest::Client::new(),
            Arc::new(PriceTable::builtin()),
        ))
    }

    #[tokio::test]
    async fn templated_body_and_pointer_mapping() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "output": "hello target",
            "tools": [{"name": "search", "arguments": {"q": "x"}}],
            "ctx": ["chunk one"],
            "usage": {"in": 10, "out": 20},
            "model": "gpt-4o-mini"
        });
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
        let mapping = ResponseMapping {
            text: "/output".to_string(),
            tool_calls: Some("/tools".to_string()),
            context: Some("/ctx".to_string()),
            tokens_input: Some("/usage/in".to_string()),
            tokens_output: Some("/usage/out".to_string()),
            model: Some("/model".to_string()),
        };
        let t = target(&server, "Bearer {{ secrets.KEY }}", mapping);
        let out = t.call(&request("hi")).await.unwrap();
        assert_eq!(out.text, "hello target");
        assert_eq!(out.tool_calls.len(), 1);
        assert_eq!(out.tool_calls[0].name, "search");
        assert_eq!(out.retrieved_context, vec!["chunk one".to_string()]);
        assert_eq!((out.tokens.input, out.tokens.output), (10, 20));
        // (10*150000 + 20*600000)/1e6 = 13.5 -> ceil 14.
        assert_eq!(out.cost_micro_usd.0, 14);
        assert_eq!(out.trace_id, None);
    }

    #[tokio::test]
    async fn missing_pointer_is_response_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"other": 1})))
            .mount(&server)
            .await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let err = t.call(&request("hi")).await.unwrap_err();
        assert!(matches!(err, ProviderError::Response(ref m) if m.contains("/output not found")));
    }

    #[tokio::test]
    async fn non_json_text_with_empty_pointer() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(200).set_body_string("plain text answer"))
            .mount(&server)
            .await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: String::new(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let out = t.call(&request("hi")).await.unwrap();
        assert_eq!(out.text, "plain text answer");
    }

    #[tokio::test]
    async fn retries_500_then_succeeds() {
        let server = MockServer::start().await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let failing = Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let req = request("hi");
        let call = tokio::spawn(async move { t.call(&req).await });
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            failing.wait_until_satisfied(),
        )
        .await
        .unwrap();
        drop(failing);
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"output": "ok"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let out = call.await.unwrap().unwrap();
        assert_eq!(out.text, "ok");
    }

    #[tokio::test]
    async fn retries_429_with_retry_after() {
        let server = MockServer::start().await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let failing = Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "1"))
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let req = request("hi");
        let started = std::time::Instant::now();
        let call = tokio::spawn(async move { t.call(&req).await });
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            failing.wait_until_satisfied(),
        )
        .await
        .unwrap();
        drop(failing);
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"output": "ok"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let out = call.await.unwrap().unwrap();
        assert_eq!(out.text, "ok");
        assert!(started.elapsed() >= std::time::Duration::from_millis(900));
    }

    #[tokio::test]
    async fn status_400_does_not_retry() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(ResponseTemplate::new(400))
            .expect(1)
            .mount(&server)
            .await;
        let t = target(
            &server,
            "Bearer {{ secrets.KEY }}",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let err = t.call(&request("hi")).await.unwrap_err();
        assert!(matches!(err, ProviderError::Upstream { status: 400 }));
        assert!(!err.to_string().contains("s-secret"));
    }

    #[tokio::test]
    async fn timeout_is_timeout_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"output": "ok"}))
                    .set_delay(std::time::Duration::from_secs(10)),
            )
            .mount(&server)
            .await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let mut req = request("hi");
        req.timeout_ms = 500;
        let err = t.call(&req).await.unwrap_err();
        assert!(matches!(err, ProviderError::Timeout));
    }

    #[tokio::test]
    async fn trace_id_and_truncated_raw() {
        let server = MockServer::start().await;
        let big = "x".repeat(40 * 1024);
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("x-trace-id", "trace-123")
                    .set_body_json(serde_json::json!({"output": "ok", "blob": big})),
            )
            .mount(&server)
            .await;
        let t = target(
            &server,
            "x",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let out = t.call(&request("hi")).await.unwrap();
        assert_eq!(out.trace_id.as_deref(), Some("trace-123"));
        assert_eq!(out.raw, serde_json::json!({"truncated": true}));
    }

    #[tokio::test]
    async fn secret_not_in_identity_or_error() {
        let server = MockServer::start().await;
        let t = target(
            &server,
            "Bearer {{ secrets.KEY }}",
            ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
        );
        let identity = serde_json::to_string(&t.cache_identity()).unwrap();
        assert!(!identity.contains("s-secret"));
    }
}

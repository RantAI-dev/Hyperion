//! Targets: adapters that call the agent under test.
pub mod anthropic;
pub mod http;
pub mod openai;

pub use anthropic::{AnthropicConfig, AnthropicTarget};
pub use http::{HttpTarget, HttpTargetConfig, ResponseMapping};
pub use openai::{OpenAiConfig, OpenAiTarget};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hyperion_core::{Message, Role, TargetOutput};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ProviderError;
use crate::http_client::EgressPolicy;
use crate::price::PriceTable;
use crate::template::{resolve_secrets, scan_secret_names, scan_secret_names_in_value};

/// One target call. `messages` is the full conversation; `vars` feeds
/// `{{ vars.* }}` templates; `trial_index` distinguishes trials in cache keys.
#[derive(Debug, Clone)]
pub struct TargetRequest {
    pub messages: Vec<Message>,
    pub vars: BTreeMap<String, Value>,
    pub trial_index: u32,
    pub timeout_ms: u64,
    pub traceparent: Option<String>,
}

impl Default for TargetRequest {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            vars: BTreeMap::new(),
            trial_index: 0,
            timeout_ms: 30_000,
            traceparent: None,
        }
    }
}

/// An adapter that calls an agent under test.
#[async_trait::async_trait]
pub trait Target: Send + Sync {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError>;
    /// Stable hash input for caching: kind plus non-secret config. Never
    /// contains secret values, so rotation does not change cache keys.
    fn cache_identity(&self) -> Value;
}

/// Target configuration, tagged by `kind`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TargetConfig {
    Http(HttpTargetConfig),
    Openai(OpenAiConfig),
    Anthropic(AnthropicConfig),
}

impl TargetConfig {
    /// The address this target calls, for an audit line or an egress check.
    #[must_use]
    pub fn url(&self) -> &str {
        match self {
            Self::Http(config) => &config.url,
            Self::Openai(config) => &config.base_url,
            Self::Anthropic(config) => &config.base_url,
        }
    }
}

/// Builds a target from config. All secrets referenced by the config's
/// templates are resolved up front; a missing secret fails here.
pub fn build_target(
    config: &TargetConfig,
    secrets: &dyn crate::template::SecretResolver,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<Arc<dyn Target>, ProviderError> {
    match config {
        TargetConfig::Http(cfg) => {
            let resolved = resolve_config_secrets(cfg.template_strings(), secrets)?;
            Ok(Arc::new(HttpTarget::new(
                cfg.clone(),
                resolved,
                client,
                policy,
                prices,
            )))
        }
        TargetConfig::Openai(cfg) => {
            let resolved = resolve_config_secrets(cfg.template_strings(), secrets)?;
            Ok(Arc::new(OpenAiTarget::new(
                cfg.clone(),
                resolved,
                client,
                policy,
                prices,
            )))
        }
        TargetConfig::Anthropic(cfg) => {
            let resolved = resolve_config_secrets(cfg.template_strings(), secrets)?;
            Ok(Arc::new(AnthropicTarget::new(
                cfg.clone(),
                resolved,
                client,
                policy,
                prices,
            )))
        }
    }
}

fn resolve_config_secrets(
    templates: Vec<String>,
    secrets: &dyn crate::template::SecretResolver,
) -> Result<BTreeMap<String, String>, ProviderError> {
    let mut names = BTreeSet::new();
    for t in &templates {
        scan_secret_names(t, &mut names);
    }
    resolve_secrets(&names, secrets)
}

/// Builds the template context: `input` is the last user message text,
// `messages` is the conversation, plus `vars`, resolved `secrets`, and
/// `trialIndex`.
pub fn template_context(req: &TargetRequest, secrets: &BTreeMap<String, String>) -> Value {
    let input = req
        .messages
        .iter()
        .rev()
        .find(|m| m.role == Role::User)
        .map_or_else(String::new, |m| m.content.clone());
    let messages: Vec<Value> = req
        .messages
        .iter()
        .map(|m| {
            serde_json::to_value(m).unwrap_or_else(
                |_| serde_json::json!({"role": role_name(m.role), "content": m.content}),
            )
        })
        .collect();
    serde_json::json!({
        "input": input,
        "messages": messages,
        "vars": Value::Object(
            req.vars
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<serde_json::Map<String, Value>>()
        ),
        "secrets": Value::Object(
            secrets
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect::<serde_json::Map<String, Value>>()
        ),
        "trialIndex": req.trial_index,
    })
}

pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

/// Collects every template string of a config so secrets can be resolved
/// before the target is built.
pub trait TemplateStrings {
    fn template_strings(&self) -> Vec<String>;
}

impl TemplateStrings for HttpTargetConfig {
    fn template_strings(&self) -> Vec<String> {
        let mut out = vec![self.url.clone()];
        for v in self.headers.values() {
            out.push(v.clone());
        }
        if let Some(body) = &self.body {
            let mut names = BTreeSet::new();
            scan_secret_names_in_value(body, &mut names);
            for n in names {
                out.push(format!("secrets.{n}"));
            }
        }
        out
    }
}

impl TemplateStrings for OpenAiConfig {
    fn template_strings(&self) -> Vec<String> {
        let mut out = vec![self.api_key.clone()];
        if let Some(s) = &self.system_prompt {
            out.push(s.clone());
        }
        if let Some(extra) = &self.extra_body {
            let mut names = BTreeSet::new();
            scan_secret_names_in_value(extra, &mut names);
            for n in names {
                out.push(format!("secrets.{n}"));
            }
        }
        out
    }
}

impl TemplateStrings for AnthropicConfig {
    fn template_strings(&self) -> Vec<String> {
        let mut out = vec![self.api_key.clone()];
        if let Some(s) = &self.system_prompt {
            out.push(s.clone());
        }
        out
    }
}

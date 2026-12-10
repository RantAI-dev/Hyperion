//! Building the judge a handler needs from its stored row.
use std::sync::Arc;

use hyperion_db::models::monitor::Judge;
use hyperion_providers::{
    ChatModel, ChatModelConfig, EgressPolicy, LlmJudge, PriceTable, build_client,
};
use serde_json::Value;

use crate::error::JobError;
use crate::secrets::Resolver;

/// Builds the LLM judge. `config.baseUrl` points at the endpoint; `config.apiKeySecret` names a
/// project secret, and without it the provider's usual environment name is used.
///
/// # Errors
/// A permanent error when the provider is unknown or the key cannot be resolved.
pub fn build(
    row: &Judge,
    secrets: &Resolver,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<Arc<dyn hyperion_providers::Judge>, JobError> {
    let client = build_client(&policy).map_err(JobError::from)?;
    build_with_client(row, secrets, client, policy, prices)
}

/// Same as [`build`], for a caller that already holds a client.
///
/// # Errors
/// A permanent error when the provider is unknown or the key cannot be resolved.
pub fn build_with_client(
    row: &Judge,
    secrets: &Resolver,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<Arc<dyn hyperion_providers::Judge>, JobError> {
    let base_url = row
        .config
        .get("baseUrl")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let api_key = row
        .config
        .get("apiKeySecret")
        .and_then(Value::as_str)
        .map(|name| format!("{{{{ secrets.{name} }}}}"));
    let temperature = row
        .config
        .get("temperature")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let model = ChatModel::new(
        ChatModelConfig {
            provider: row.provider.clone(),
            model: row.model.clone(),
            base_url,
            api_key,
            temperature,
            max_tokens: 1024,
        },
        secrets,
        client,
        policy,
        prices,
    )
    .map_err(JobError::from)?;
    Ok(Arc::new(LlmJudge::new(model)))
}

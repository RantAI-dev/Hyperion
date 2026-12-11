//! Building the judge a handler needs from its stored row.
use std::sync::Arc;

use hyperion_core::JudgeConfig;
use hyperion_db::models::library::Judge;
use hyperion_providers::{
    ChatModel, ChatModelConfig, EgressPolicy, LlmJudge, LlmSimulator, PriceTable, build_client,
};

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
    let model = model_of(row, secrets, client, policy, prices)?;
    Ok(Arc::new(LlmJudge::new(model)))
}

/// The judge, the simulated user and the attacker, all the project's default judge model.
pub fn build_triple_with_client(
    row: &Judge,
    secrets: &Resolver,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<hyperion_eval::JudgeAndSimulatorAttacker, JobError> {
    let model = model_of(row, secrets, client, policy, prices)?;
    let simulator: Arc<dyn hyperion_providers::Simulator> =
        Arc::new(LlmSimulator::new(model.clone()));
    let judge: Arc<dyn hyperion_providers::Judge> = Arc::new(LlmJudge::new(model.clone()));
    let attacker: Arc<dyn hyperion_providers::Attacker> =
        Arc::new(hyperion_providers::LlmAttacker::new(model));
    Ok((Some(judge), Some(simulator), Some(attacker)))
}

fn model_of(
    row: &Judge,
    secrets: &Resolver,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<ChatModel, JobError> {
    let config = JudgeConfig::from_stored(&row.config);
    let base_url = config.base_url;
    let api_key = config
        .api_key_secret
        .map(|name| format!("{{{{ secrets.{name} }}}}"));
    let temperature = config.temperature.unwrap_or(0.0);
    ChatModel::new(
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
    .map_err(JobError::from)
}

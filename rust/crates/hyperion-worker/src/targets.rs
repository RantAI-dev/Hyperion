//! Building the target a handler calls from the stored target and its published version.
use std::sync::Arc;

use hyperion_db::models::target::{Target as DbTarget, TargetVersion};
use hyperion_db::repo::target_versions;
use hyperion_db::repo::targets;
use hyperion_providers::{EgressPolicy, PriceTable, Target, TargetConfig, build_target};
use serde_json::{Map, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::JobError;
use crate::secrets::Resolver;

/// What one run or scan needs to call the agent.
pub struct TargetSpec {
    pub target: DbTarget,
    pub version: Option<TargetVersion>,
}

/// Loads the target and the version the run pinned.
///
/// # Errors
/// `JobError::not_found` when either is not this tenant's.
pub async fn load(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
    version_id: Option<Uuid>,
) -> Result<TargetSpec, JobError> {
    let target = targets::get(&mut *conn, org_id, target_id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    let version = match version_id {
        Some(id) => Some(
            target_versions::get(&mut *conn, org_id, id)
                .await
                .map_err(JobError::from)?
                .ok_or_else(JobError::not_found)?,
        ),
        None => None,
    };
    Ok(TargetSpec { target, version })
}

/// Builds the adapter. The version's `config_override` wins over the target's config, and its
/// model, when set, pins the model for this run.
///
/// # Errors
/// A permanent error when the kind has no adapter or the merged config does not parse.
pub fn build(
    spec: &TargetSpec,
    secrets: &Resolver,
    client: reqwest::Client,
    policy: EgressPolicy,
    prices: Arc<PriceTable>,
) -> Result<Arc<dyn Target>, JobError> {
    let mut merged = match spec.target.config.clone() {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    if let Some(version) = &spec.version {
        if let Value::Object(overrides) = &version.config_override {
            for (key, value) in overrides {
                merged.insert(key.clone(), value.clone());
            }
        }
        // `model` belongs to the OpenAI and Anthropic adapters; a generic HTTP target rejects an
        // unknown field, so the version's model is only injected where the adapter reads it.
        if matches!(spec.target.kind.as_str(), "openai" | "anthropic")
            && let Some(model) = &version.model
        {
            merged.insert("model".to_string(), Value::String(model.clone()));
        }
    }
    let kind = spec.target.kind.as_str();
    if !matches!(kind, "http" | "openai" | "anthropic") {
        return Err(JobError::broken(
            "the target kind has no adapter in this worker",
        ));
    }
    merged.insert("kind".to_string(), Value::String(kind.to_owned()));
    let config: TargetConfig = serde_json::from_value(Value::Object(merged))
        .map_err(|error| JobError::broken(format!("the target config is not valid: {error}")))?;
    build_target(&config, secrets, client, policy, prices).map_err(JobError::from)
}

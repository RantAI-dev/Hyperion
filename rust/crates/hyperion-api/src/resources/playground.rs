//! The playground: one target call against the project's target or an ad-hoc config, and a replay
//! of a production trace. Neither stores anything. Secrets are resolved on the server and an
//! upstream failure never carries the upstream body back to the caller.
use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hyperion_core::{Message, Role, TargetOutput};
use hyperion_db::models::target::Target;
use hyperion_db::repo::{secrets, target_versions, targets, traces};
use hyperion_providers::template::MapSecrets;
use hyperion_providers::{
    EgressPolicy, PriceTable, ProviderError, TargetConfig, TargetRequest, build_client,
    build_target,
};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, PathParams};
use crate::state::AppState;

/// The playground call's own budget; the target adapter enforces it.
const TARGET_TIMEOUT_MS: u64 = 60_000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/playground/run",
            post(run_playground),
        )
        .route(
            "/v1/projects/{projectId}/traces/{traceId}/replay",
            post(replay_trace),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlaygroundRequest {
    #[serde(default)]
    target_id: Option<Uuid>,
    #[serde(default)]
    target_config: Option<Value>,
    #[serde(default)]
    messages: Option<Vec<Message>>,
    #[serde(default)]
    vars: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplayRequest {
    target_version_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TracePath {
    trace_id: String,
}

async fn run_playground(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<PlaygroundRequest>,
) -> ApiResult<Json<TargetOutput>> {
    access.require(Need::Write)?;
    let config = match (request.target_id, request.target_config) {
        (Some(_), Some(_)) => {
            return Err(AppError::field(
                "targetId",
                "Send either targetId or targetConfig, not both.",
            ));
        }
        (None, None) => {
            return Err(AppError::field(
                "targetId",
                "Send targetId or targetConfig.",
            ));
        }
        (Some(id), None) => {
            let mut tx = state.db().tenant(access.org_id).await?;
            let target = targets::get(&mut tx, access.org_id, id)
                .await?
                .filter(|target| target.project_id == access.project_id)
                .ok_or_else(AppError::not_found)?;
            access.require_target(target.id)?;
            let config = config_of(&target)?;
            tx.commit().await?;
            config
        }
        (None, Some(value)) => parse_config(value)?,
    };
    let messages = request.messages.unwrap_or_default();
    let vars = request.vars.unwrap_or_default();
    let output = call_target(&state, &access, config, messages, vars).await?;
    Ok(Json(output))
}

async fn replay_trace(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TracePath>,
    JsonBody(request): JsonBody<ReplayRequest>,
) -> ApiResult<Json<TargetOutput>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let trace =
        traces::input_by_trace_id(&mut tx, access.org_id, access.project_id, &path.trace_id)
            .await?
            .ok_or_else(AppError::not_found)?;
    let version = target_versions::get(&mut tx, access.org_id, request.target_version_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let target = targets::get(&mut tx, access.org_id, version.target_id)
        .await?
        .filter(|target| target.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    access.require_target(target.id)?;
    let config = config_for_version(&target, &version)?;
    tx.commit().await?;

    let messages = trace.input.map_or_else(Vec::new, |input| {
        vec![Message {
            role: Role::User,
            content: input,
        }]
    });
    let output = call_target(&state, &access, config, messages, BTreeMap::new()).await?;
    Ok(Json(output))
}

/// Builds the target, calls it once, and maps a provider failure without exposing its text.
async fn call_target(
    state: &AppState,
    access: &ProjectAccess,
    config: TargetConfig,
    messages: Vec<Message>,
    vars: BTreeMap<String, Value>,
) -> ApiResult<TargetOutput> {
    let policy = EgressPolicy {
        allow_private_networks: state.config().allow_private_networks,
        max_body_bytes: state.config().max_body_bytes,
    };
    let client = build_client(&policy).map_err(|error| {
        tracing::error!(error = %error, "building the playground HTTP client failed");
        AppError::internal()
    })?;
    let secrets = project_secrets(state, access).await?;
    let target = build_target(
        &config,
        &MapSecrets(secrets),
        client,
        policy,
        Arc::new(PriceTable::builtin()),
    )
    .map_err(|error| provider_error(&error))?;
    let request = TargetRequest {
        messages,
        vars,
        trial_index: 0,
        timeout_ms: TARGET_TIMEOUT_MS,
        traceparent: None,
    };
    target
        .call(&request)
        .await
        .map_err(|error| provider_error(&error))
}

/// All decrypted project secrets, so a config's `{{ secrets.NAME }}` references resolve.
async fn project_secrets(
    state: &AppState,
    access: &ProjectAccess,
) -> ApiResult<BTreeMap<String, String>> {
    let mut tx = state.db().tenant(access.org_id).await?;
    let rows = secrets::list(&mut tx, access.org_id, access.project_id).await?;
    let mut values = BTreeMap::new();
    for row in rows {
        let Some(ciphertext) =
            secrets::get_ciphertext(&mut tx, access.org_id, access.project_id, &row.name).await?
        else {
            continue;
        };
        match state.cipher().decrypt(&ciphertext) {
            Ok(bytes) => {
                if let Ok(text) = String::from_utf8(bytes) {
                    values.insert(row.name, text);
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, secret = %row.name, "a project secret could not be decrypted");
            }
        }
    }
    tx.commit().await?;
    Ok(values)
}

fn provider_error(error: &ProviderError) -> AppError {
    match error {
        ProviderError::MissingSecret(_) => AppError::field(
            "targetConfig",
            "A secret this target references is not set in the project.",
        ),
        ProviderError::Config(message) if message.contains("egress blocked") => {
            tracing::debug!(error = %message, "playground target refused by egress policy");
            AppError::new(ErrorCode::InvalidRequest)
                .message("The target address is not one this instance allows.")
        }
        ProviderError::Config(_) => AppError::new(ErrorCode::InvalidRequest)
            .message("The target configuration is not valid."),
        ProviderError::Timeout => AppError::new(ErrorCode::Timeout),
        _ => {
            tracing::error!(error = %error, "playground target call failed");
            AppError::new(ErrorCode::TargetFailed)
        }
    }
}

fn parse_config(value: Value) -> ApiResult<TargetConfig> {
    serde_json::from_value(value).map_err(|_| {
        AppError::field(
            "targetConfig",
            "Send a kind and the config its adapter needs.",
        )
    })
}

fn config_of(target: &Target) -> ApiResult<TargetConfig> {
    let mut value = target.config.clone();
    let Some(map) = value.as_object_mut() else {
        return Err(AppError::field(
            "targetId",
            "This target's config is not a JSON object.",
        ));
    };
    map.insert("kind".to_owned(), Value::String(target.kind.clone()));
    parse_config(value)
}

fn config_for_version(
    target: &Target,
    version: &hyperion_db::models::target::TargetVersion,
) -> ApiResult<TargetConfig> {
    let mut value = target.config.clone();
    let Some(map) = value.as_object_mut() else {
        return Err(AppError::field(
            "targetVersionId",
            "This target's config is not a JSON object.",
        ));
    };
    if let Some(overrides) = version.config_override.as_object() {
        for (key, override_value) in overrides {
            map.insert(key.clone(), override_value.clone());
        }
    }
    if let Some(model) = &version.model {
        map.insert("model".to_owned(), Value::String(model.clone()));
    }
    map.insert("kind".to_owned(), Value::String(target.kind.clone()));
    parse_config(value)
}

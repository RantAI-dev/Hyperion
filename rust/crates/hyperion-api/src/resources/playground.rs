//! The playground: one target call against the project's target or an ad-hoc config, and a replay
//! of a production trace. Neither stores the answer. An ad-hoc config is an admin's tool because it
//! can point anywhere; secrets are resolved on the server, only the ones the config references, and
//! an upstream failure never carries the upstream body back to the caller.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hyperion_core::{Message, Role, TargetOutput};
use hyperion_db::models::target::Target;
use hyperion_db::repo::{secrets, target_versions, targets, traces};
use hyperion_providers::template::scan_secret_names_in_value;
use hyperion_providers::{
    EgressPolicy, MapSecrets, ProviderError, TargetConfig, TargetRequest, build_client,
    build_target,
};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, PathParams};
use crate::resources::common::{self, check_no_secrets};
use crate::state::AppState;

/// The target call's own bound. The server cuts a request at 30 s, so the adapter must give up
/// first: a call cut off by the server would still be running upstream, and still billing.
const TARGET_TIMEOUT_MS: u64 = 25_000;

/// How a playground call names its target in the audit log.
const AD_HOC: &str = "ad hoc";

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

/// A target config plus the secrets it names, ready to build.
#[derive(Debug)]
struct Prepared {
    config: TargetConfig,
    secret_names: BTreeSet<String>,
}

impl Prepared {
    fn url(&self) -> &str {
        self.config.url()
    }
}

async fn run_playground(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<PlaygroundRequest>,
) -> ApiResult<Json<TargetOutput>> {
    access.require(Need::Write)?;
    limit(&state, &access)?;
    let (prepared, target_label) = match (request.target_id, request.target_config) {
        (Some(_), Some(_)) => {
            return Err(AppError::field(
                "/targetId",
                "Send either targetId or targetConfig, not both.",
            ));
        }
        (None, None) => {
            return Err(AppError::field(
                "/targetId",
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
            let prepared = config_of(&target)?;
            tx.commit().await?;
            (prepared, target.id.to_string())
        }
        (None, Some(value)) => {
            // An ad-hoc config can send the project's secrets to any address: an admin's call.
            access.require(Need::Admin)?;
            (prepare(value)?, AD_HOC.to_owned())
        }
    };
    audit_run(
        &state,
        &access,
        "playground.called",
        &target_label,
        prepared.url(),
    )
    .await?;
    let messages = request.messages.unwrap_or_default();
    let vars = request.vars.unwrap_or_default();
    let output = call_target(&state, &access, prepared, messages, vars).await?;
    Ok(Json(output))
}

async fn replay_trace(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TracePath>,
    JsonBody(request): JsonBody<ReplayRequest>,
) -> ApiResult<Json<TargetOutput>> {
    access.require(Need::Write)?;
    limit(&state, &access)?;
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
    let prepared = config_for_version(&target, &version)?;
    tx.commit().await?;

    audit_run(
        &state,
        &access,
        "playground.replayed",
        &target.id.to_string(),
        prepared.url(),
    )
    .await?;
    let messages = trace.input.map_or_else(Vec::new, |input| {
        vec![Message {
            role: Role::User,
            content: input,
            ..Default::default()
        }]
    });
    let output = call_target(&state, &access, prepared, messages, BTreeMap::new()).await?;
    Ok(Json(output))
}

/// The per-project call budget. Refused before any database work, so a loop costs almost nothing.
fn limit(state: &AppState, access: &ProjectAccess) -> ApiResult<()> {
    state
        .playground()
        .check(access.project_id)
        .map_err(rate_limited)
}

fn rate_limited(wait_seconds: u64) -> AppError {
    AppError::new(ErrorCode::RateLimited)
        .retry_after(wait_seconds)
        .message("The playground allows 60 calls per project per minute.")
}

/// One audit line per call: who, which target, and the host. Never the request or the answer.
async fn audit_run(
    state: &AppState,
    access: &ProjectAccess,
    action: &str,
    target: &str,
    url: &str,
) -> ApiResult<()> {
    common::audit(
        state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        action,
        "playground",
        None,
        &serde_json::json!({"target": target, "host": host_of(url)}),
    )
    .await
}

/// Builds the target, calls it once, and maps a provider failure without exposing its text.
async fn call_target(
    state: &AppState,
    access: &ProjectAccess,
    prepared: Prepared,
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
    let secret_values = project_secrets(state, access, &prepared.secret_names).await?;
    let prices = {
        let mut tx = state.db().tenant(access.org_id).await?;
        let table = crate::resources::prices::table(&mut tx).await?;
        tx.commit().await?;
        table
    };
    let target = build_target(
        &prepared.config,
        &MapSecrets(secret_values),
        client,
        policy,
        Arc::new(prices),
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

/// The decrypted values of the secrets this config names, and no others.
async fn project_secrets(
    state: &AppState,
    access: &ProjectAccess,
    names: &BTreeSet<String>,
) -> ApiResult<BTreeMap<String, String>> {
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let mut values = BTreeMap::new();
    for name in names {
        let Some(ciphertext) =
            secrets::get_ciphertext(&mut tx, access.org_id, access.project_id, name).await?
        else {
            // `build_target` reports the missing secret by name, as target creation does.
            continue;
        };
        match state.cipher().decrypt(&ciphertext) {
            Ok(bytes) => {
                if let Ok(text) = String::from_utf8(bytes) {
                    values.insert(name.clone(), text);
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, secret = %name, "a project secret could not be decrypted");
            }
        }
    }
    tx.commit().await?;
    Ok(values)
}

fn provider_error(error: &ProviderError) -> AppError {
    match error {
        ProviderError::MissingSecret(_) => AppError::field(
            "/targetConfig",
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

/// A target config from the request, with the secrets it references collected.
fn prepare(value: Value) -> ApiResult<Prepared> {
    check_no_secrets(&value)?;
    let mut secret_names = BTreeSet::new();
    scan_secret_names_in_value(&value, &mut secret_names);
    let config = serde_json::from_value(value).map_err(|_| {
        AppError::field(
            "/targetConfig",
            "Send a kind and the config its adapter needs.",
        )
    })?;
    Ok(Prepared {
        config,
        secret_names,
    })
}

fn config_of(target: &Target) -> ApiResult<Prepared> {
    let mut value = target.config.clone();
    let Some(map) = value.as_object_mut() else {
        return Err(AppError::field(
            "/targetId",
            "This target's config is not a JSON object.",
        ));
    };
    map.insert("kind".to_owned(), Value::String(target.kind.clone()));
    prepare(value)
}

fn config_for_version(
    target: &Target,
    version: &hyperion_db::models::target::TargetVersion,
) -> ApiResult<Prepared> {
    let mut value = target.config.clone();
    let Some(map) = value.as_object_mut() else {
        return Err(AppError::field(
            "/targetVersionId",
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
    prepare(value)
}

/// The host of a target URL, for the audit line. Never the path or the query.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    match authority.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            host.to_owned()
        }
        _ => authority.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    fn http_config(extra: Value) -> Value {
        let mut config = serde_json::json!({
            "kind": "http",
            "url": "https://example.com/agent",
            "response": {"text": "/output"}
        });
        if let (Some(map), Value::Object(extra)) = (config.as_object_mut(), extra) {
            for (key, value) in extra {
                map.insert(key, value);
            }
        }
        config
    }

    #[test]
    fn only_referenced_secrets_are_collected() {
        let config = http_config(serde_json::json!({
            "headers": {
                "authorization": "Bearer {{ secrets.OPENAI_KEY }}",
                "x-secondary": "{{ secrets.OTHER_KEY }}"
            }
        }));
        let prepared = prepare(config).unwrap();
        assert_eq!(
            prepared.secret_names.iter().cloned().collect::<Vec<_>>(),
            vec!["OPENAI_KEY".to_owned(), "OTHER_KEY".to_owned()]
        );
    }

    #[test]
    fn a_literal_secret_in_an_ad_hoc_config_is_rejected() {
        let config = http_config(serde_json::json!({
            "headers": {"authorization": "Bearer sk-live-plain-text"}
        }));
        let error = prepare(config).unwrap_err().into_api();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
    }

    #[test]
    fn a_timeout_is_504_and_the_adapter_gives_up_inside_the_server_bound() {
        let error = provider_error(&ProviderError::Timeout).into_api();
        assert_eq!(error.code, ErrorCode::Timeout);
        assert_eq!(error.code.status(), 504);
        const {
            assert!(
                TARGET_TIMEOUT_MS < 30_000,
                "the adapter must give up before the server's 30s request bound"
            )
        };
    }

    #[test]
    fn an_audit_host_is_the_host_only() {
        assert_eq!(
            host_of("https://agent.example.com:8443/t"),
            "agent.example.com"
        );
        assert_eq!(host_of("http://127.0.0.1:9000/x?q=1"), "127.0.0.1");
        assert_eq!(host_of("https://[::1]:8080/x"), "[::1]");
        assert_eq!(
            host_of("https://user:pass@agent.example.com/x"),
            "agent.example.com"
        );
    }
}

//! API keys: project credentials for services and CI, and org-level keys for provisioning.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::repo::api_keys;
use serde::Deserialize;
use uuid::Uuid;

use crate::access::{Need, OrgAccess, ProjectAccess};
use crate::crypto::{random_base62, sha256_hex};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::identity::{ApiKeyCreatedView, ApiKeyView};

const SCOPES: [&str; 4] = ["ingest", "read", "write", "admin"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/api-keys",
            get(list_project_keys).post(create_project_key),
        )
        .route(
            "/v1/projects/{projectId}/api-keys/{id}",
            axum::routing::delete(revoke_project_key),
        )
        .route(
            "/v1/orgs/{orgId}/api-keys",
            get(list_org_keys).post(create_org_key),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewKeyRequest {
    name: String,
    scopes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct KeyPath {
    id: Uuid,
}

async fn list_project_keys(
    State(state): State<AppState>,
    access: ProjectAccess,
) -> ApiResult<Json<List<ApiKeyView>>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let keys = api_keys::list(&mut tx, access.org_id, Some(access.project_id)).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: keys.into_iter().map(ApiKeyView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_project_key(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewKeyRequest>,
) -> ApiResult<(StatusCode, Json<ApiKeyCreatedView>)> {
    access.require(Need::Admin)?;
    let (name, scopes) = check_key_request(request)?;
    let created_by = access.caller.user().map(|user| user.user_id);

    let secret = format!("hyp_sk_{}", random_base62(32));
    let prefix = secret.get(..12).unwrap_or(&secret).to_owned();
    let key_hash = sha256_hex(secret.as_bytes());
    let mut tx = state.db().tenant(access.org_id).await?;
    let key = api_keys::create(
        &mut tx,
        &api_keys::NewApiKey {
            org_id: access.org_id,
            project_id: Some(access.project_id),
            name: &name,
            prefix: &prefix,
            key_hash: &key_hash,
            scopes: &scopes,
            created_by,
        },
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "api_key.created",
        "api_key",
        Some(&key.id.to_string()),
        &serde_json::json!({"name": key.name, "scopes": key.scopes}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(ApiKeyCreatedView {
            api_key: ApiKeyView::from(key),
            secret,
        }),
    ))
}

async fn revoke_project_key(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<KeyPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let key = api_keys::get(&mut tx, access.org_id, path.id)
        .await?
        .filter(|key| key.project_id == Some(access.project_id))
        .ok_or_else(AppError::not_found)?;
    api_keys::revoke(&mut tx, access.org_id, key.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "api_key.revoked",
        "api_key",
        Some(&key.id.to_string()),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_org_keys(
    State(state): State<AppState>,
    access: OrgAccess,
) -> ApiResult<Json<List<ApiKeyView>>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let keys = api_keys::list(&mut tx, access.org_id, None).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: keys.into_iter().map(ApiKeyView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_org_key(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<NewKeyRequest>,
) -> ApiResult<(StatusCode, Json<ApiKeyCreatedView>)> {
    access.require(Need::Admin)?;
    let (name, scopes) = check_key_request(request)?;
    let created_by = access.caller.user().map(|user| user.user_id);

    let secret = format!("hyp_sk_{}", random_base62(32));
    let prefix = secret.get(..12).unwrap_or(&secret).to_owned();
    let key_hash = sha256_hex(secret.as_bytes());
    let mut tx = state.db().tenant(access.org_id).await?;
    let key = api_keys::create(
        &mut tx,
        &api_keys::NewApiKey {
            org_id: access.org_id,
            project_id: None,
            name: &name,
            prefix: &prefix,
            key_hash: &key_hash,
            scopes: &scopes,
            created_by,
        },
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "api_key.created",
        "api_key",
        Some(&key.id.to_string()),
        &serde_json::json!({"name": key.name, "scopes": key.scopes}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(ApiKeyCreatedView {
            api_key: ApiKeyView::from(key),
            secret,
        }),
    ))
}

fn check_key_request(request: NewKeyRequest) -> ApiResult<(String, Vec<String>)> {
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 100);
    if request.scopes.is_empty() {
        check.push("/scopes", "Name at least one scope.");
    }
    let mut scopes: Vec<String> = Vec::new();
    for scope in &request.scopes {
        if !SCOPES.contains(&scope.as_str()) {
            check.push("/scopes", &format!("Use only: {}.", SCOPES.join(", ")));
        } else if !scopes.iter().any(|seen| seen == scope) {
            scopes.push(scope.clone());
        }
    }
    check.finish()?;
    Ok((name, scopes))
}

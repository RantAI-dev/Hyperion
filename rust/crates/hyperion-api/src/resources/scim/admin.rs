//! The `/v1/orgs/{orgId}/scim/...` admin endpoints: create, list and revoke the bearer tokens an
//! identity provider uses, list the SCIM groups, and map a group to a Hyperion role.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::models::scim::{ScimGroupSummary, ScimToken};
use hyperion_db::repo::scim;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Need, OrgAccess};
use crate::crypto::{random_base62, sha256_hex};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams, map_page};
use crate::resources::common::{self, Validation};
use crate::state::AppState;

use super::{TOKEN_PREFIX, is_list_role};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/orgs/{orgId}/scim/tokens",
            get(list_tokens).post(create_token),
        )
        .route(
            "/v1/orgs/{orgId}/scim/tokens/{id}",
            axum::routing::delete(revoke_token),
        )
        .route("/v1/orgs/{orgId}/scim/groups", get(list_groups))
        .route(
            "/v1/orgs/{orgId}/scim/groups/{id}",
            axum::routing::put(set_role),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewTokenRequest {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoleMappingRequest {
    role: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IdPath {
    id: Uuid,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimTokenCreatedView {
    scim_token: ScimToken,
    token: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimGroupMappingView {
    id: Uuid,
    external_id: Option<String>,
    display_name: String,
    role: Option<String>,
    member_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    created_at: chrono::DateTime<chrono::Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    updated_at: chrono::DateTime<chrono::Utc>,
}

impl From<ScimGroupSummary> for ScimGroupMappingView {
    fn from(group: ScimGroupSummary) -> Self {
        Self {
            id: group.id,
            external_id: group.external_id,
            display_name: group.display_name,
            role: group.role,
            member_count: group.member_count,
            created_at: group.created_at,
            updated_at: group.updated_at,
        }
    }
}

/// Tokens and role mappings are managed by a person who owns or administers the org.
fn admin(access: &OrgAccess) -> ApiResult<()> {
    access.caller.require_user()?;
    access.require(Need::Admin)
}

async fn list_tokens(
    State(state): State<AppState>,
    access: OrgAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<ScimToken>>> {
    admin(&access)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let tokens = scim::list_tokens(&mut tx, access.org_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List::from(tokens)))
}

async fn create_token(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<NewTokenRequest>,
) -> ApiResult<(StatusCode, Json<ScimTokenCreatedView>)> {
    admin(&access)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 100);
    check.finish()?;

    let secret = format!("{TOKEN_PREFIX}{}", random_base62(32));
    let prefix = secret.get(..14).unwrap_or(&secret).to_owned();
    let token_hash = sha256_hex(secret.as_bytes());
    let created_by = access.caller.user().map(|user| user.user_id);
    let mut tx = state.db().tenant(access.org_id).await?;
    let token = scim::create_token(
        &mut tx,
        &scim::NewScimToken {
            org_id: access.org_id,
            name: &name,
            prefix: &prefix,
            token_hash: &token_hash,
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
        "scim_token.created",
        "scim_token",
        Some(&token.id.to_string()),
        &serde_json::json!({"name": token.name, "prefix": token.prefix}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(ScimTokenCreatedView {
            scim_token: token,
            token: secret,
        }),
    ))
}

async fn revoke_token(
    State(state): State<AppState>,
    access: OrgAccess,
    PathParams(path): PathParams<IdPath>,
) -> ApiResult<StatusCode> {
    admin(&access)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let token = scim::get_token(&mut tx, access.org_id, path.id)
        .await?
        .ok_or_else(AppError::not_found)?;
    scim::revoke_token(&mut tx, access.org_id, token.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "scim_token.revoked",
        "scim_token",
        Some(&token.id.to_string()),
        &serde_json::json!({"name": token.name, "prefix": token.prefix}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_groups(
    State(state): State<AppState>,
    access: OrgAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<ScimGroupMappingView>>> {
    admin(&access)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let groups = scim::group_summaries(&mut tx, access.org_id, &request).await?;
    tx.commit().await?;
    Ok(Json(map_page(groups, ScimGroupMappingView::from)))
}

async fn set_role(
    State(state): State<AppState>,
    access: OrgAccess,
    PathParams(path): PathParams<IdPath>,
    JsonBody(request): JsonBody<RoleMappingRequest>,
) -> ApiResult<Json<ScimGroupMappingView>> {
    admin(&access)?;
    if let Some(role) = &request.role {
        let mut check = Validation::new();
        if !is_list_role(role) {
            check.push("/role", "Use admin, member, viewer or null.");
        }
        check.finish()?;
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::lock_group(&mut tx, access.org_id, path.id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let members = scim::group_user_ids(&mut tx, access.org_id, group.id).await?;
    scim::set_group_role(&mut tx, access.org_id, group.id, request.role.as_deref()).await?;
    for user_id in members {
        scim::recompute_role(&mut tx, access.org_id, user_id).await?;
    }
    let view = scim::get_group_summary(&mut tx, access.org_id, path.id)
        .await?
        .map(ScimGroupMappingView::from)
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "scim_group.role_changed",
        "scim_group",
        Some(&path.id.to_string()),
        &serde_json::json!({"displayName": group.display_name, "role": request.role}),
    )
    .await?;
    Ok(Json(view))
}

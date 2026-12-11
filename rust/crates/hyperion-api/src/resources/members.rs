//! The people in an org and the role each holds.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch};
use axum::{Json, Router};
use hyperion_db::repo::{memberships, scim, users};
use serde::Deserialize;
use uuid::Uuid;

use crate::access::{Need, OrgAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::identity::MemberView;

const ROLES: [&str; 4] = ["owner", "admin", "member", "viewer"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/orgs/{orgId}/members",
            get(list_members).post(add_member),
        )
        .route(
            "/v1/orgs/{orgId}/members/{userId}",
            patch(change_role).delete(remove_member),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddMemberRequest {
    email: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoleRequest {
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberPath {
    user_id: Uuid,
}

async fn list_members(
    State(state): State<AppState>,
    access: OrgAccess,
) -> ApiResult<Json<List<MemberView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let members = memberships::list(&mut tx, access.org_id).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: members.into_iter().map(MemberView::from).collect(),
        next_cursor: None,
    }))
}

async fn add_member(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<AddMemberRequest>,
) -> ApiResult<(StatusCode, Json<MemberView>)> {
    access.require(Need::Admin)?;
    let email = request.email.trim().to_owned();
    let mut check = Validation::new();
    if !email.contains('@') || email.chars().count() > 320 {
        check.push("/email", "Use a valid email address.");
    }
    check.one_of("/role", &request.role, &ROLES);
    check.finish()?;

    let mut tx = state.db().system().await?;
    let user = users::by_email(&mut tx, &email)
        .await?
        .ok_or_else(AppError::not_found)?;
    let membership = memberships::add(&mut tx, access.org_id, user.id, &request.role).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "member.added",
        "member",
        Some(&user.id.to_string()),
        &serde_json::json!({"role": membership.role}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(MemberView {
            user_id: user.id,
            email: user.email,
            name: user.name,
            role: membership.role,
            is_suspended: false,
            is_role_from_groups: false,
            created_at: membership.created_at,
        }),
    ))
}

async fn change_role(
    State(state): State<AppState>,
    access: OrgAccess,
    PathParams(path): PathParams<MemberPath>,
    JsonBody(request): JsonBody<RoleRequest>,
) -> ApiResult<Json<MemberView>> {
    access.require(Need::Admin)?;
    let mut check = Validation::new();
    check.one_of("/role", &request.role, &ROLES);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let membership = memberships::lock(&mut tx, access.org_id, path.user_id).await?;
    if membership.role != memberships::OWNER
        && scim::has_mapped_group(&mut tx, access.org_id, path.user_id).await?
    {
        return Err(AppError::conflict(
            "This person's role comes from their identity-provider groups. Change the group mapping instead.",
        ));
    }
    memberships::update_role(&mut tx, access.org_id, path.user_id, &request.role).await?;
    let members = memberships::list(&mut tx, access.org_id).await?;
    tx.commit().await?;
    let member = members
        .into_iter()
        .find(|member| member.user_id == path.user_id)
        .ok_or_else(AppError::not_found)?;

    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "member.role_changed",
        "member",
        Some(&path.user_id.to_string()),
        &serde_json::json!({"role": member.role}),
    )
    .await?;
    Ok(Json(MemberView::from(member)))
}

async fn remove_member(
    State(state): State<AppState>,
    access: OrgAccess,
    PathParams(path): PathParams<MemberPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().system().await?;
    memberships::remove(&mut tx, access.org_id, path.user_id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "member.removed",
        "member",
        Some(&path.user_id.to_string()),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

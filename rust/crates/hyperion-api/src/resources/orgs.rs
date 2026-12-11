//! Orgs (the tenant), their projects and their audit log.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::models::ops::AuditEvent;
use hyperion_db::repo::{audit, memberships, orgs, projects};
use serde::Deserialize;

use crate::access::{Need, OrgAccess};
use crate::auth::{Caller, CallerKind};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, QueryParams, map_page};
use crate::resources::common::{self, Validation, slugify, unique_org_slug};
use crate::state::AppState;
use crate::views::identity::{OrgView, ProjectView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/orgs", get(list_orgs).post(create_org))
        .route("/v1/orgs/{orgId}", get(get_org).patch(patch_org))
        .route(
            "/v1/orgs/{orgId}/projects",
            get(list_projects).post(create_project),
        )
        .route("/v1/orgs/{orgId}/audit-events", get(list_audit_events))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrgRequest {
    name: String,
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrgRenameRequest {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectRequest {
    name: String,
    #[serde(default)]
    slug: Option<String>,
}

async fn list_orgs(
    State(state): State<AppState>,
    caller: Caller,
) -> ApiResult<Json<List<OrgView>>> {
    match &caller.kind {
        CallerKind::User(user) => {
            let mut tx = state.db().system().await?;
            let rows = orgs::list_for_user(&mut tx, user.user_id).await?;
            tx.commit().await?;
            Ok(Json(List {
                data: rows
                    .into_iter()
                    .map(|row| OrgView {
                        id: row.id,
                        slug: row.slug,
                        name: row.name,
                        external_id: row.external_id,
                        created_at: row.created_at,
                        updated_at: row.updated_at,
                    })
                    .collect(),
                next_cursor: None,
            }))
        }
        CallerKind::ApiKey(key) => {
            if key.project_id.is_some() {
                return Err(AppError::forbidden()
                    .message("A project key cannot list organisations. Use an org-level key."));
            }
            let mut tx = state.db().system().await?;
            let org = orgs::by_id(&mut tx, key.org_id).await?;
            tx.commit().await?;
            match org {
                Some(org) => Ok(Json(List::single(OrgView::from(org)))),
                None => Ok(Json(List::empty())),
            }
        }
        CallerKind::Embed(_) => {
            Err(AppError::forbidden().message("An embed token does not list organisations."))
        }
    }
}

async fn create_org(
    State(state): State<AppState>,
    caller: Caller,
    JsonBody(request): JsonBody<OrgRequest>,
) -> ApiResult<(StatusCode, Json<OrgView>)> {
    let user = caller.require_user()?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    if let Some(slug) = &request.slug {
        check_slug(&mut check, slug);
    }
    check.finish()?;

    let mut tx = state.db().system().await?;
    let base = request
        .slug
        .as_deref()
        .map_or_else(|| slugify(&name), str::to_owned);
    let slug = unique_org_slug(&mut tx, &base).await?;
    let org = orgs::create(&mut tx, &slug, &name, None).await?;
    memberships::add(&mut tx, org.id, user.user_id, memberships::OWNER).await?;
    tx.commit().await?;

    common::audit(
        &state,
        org.id,
        None,
        &caller,
        "org.created",
        "org",
        Some(&org.id.to_string()),
        &serde_json::json!({"slug": org.slug}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(OrgView::from(org))))
}

async fn get_org(State(state): State<AppState>, access: OrgAccess) -> ApiResult<Json<OrgView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().system().await?;
    let org = orgs::by_id(&mut tx, access.org_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(OrgView::from(org)))
}

async fn patch_org(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<OrgRenameRequest>,
) -> ApiResult<Json<OrgView>> {
    access.require(Need::Admin)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    check.finish()?;

    let mut tx = state.db().system().await?;
    let org = orgs::rename(&mut tx, access.org_id, &name).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "org.updated",
        "org",
        Some(&org.id.to_string()),
        &serde_json::json!({"name": org.name}),
    )
    .await?;
    Ok(Json(OrgView::from(org)))
}

async fn list_projects(
    State(state): State<AppState>,
    access: OrgAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<ProjectView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let rows = projects::list(&mut tx, access.org_id, &request).await?;
    tx.commit().await?;
    Ok(Json(map_page(rows, ProjectView::from)))
}

async fn create_project(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<ProjectRequest>,
) -> ApiResult<(StatusCode, Json<ProjectView>)> {
    access.require(Need::Write)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    if let Some(slug) = &request.slug {
        check_slug(&mut check, slug);
    }
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let base = request
        .slug
        .as_deref()
        .map_or_else(|| slugify(&name), str::to_owned);
    let mut slug = base.clone();
    let mut suffix = 1_u32;
    while projects::by_slug(&mut tx, access.org_id, &slug)
        .await?
        .is_some()
    {
        suffix += 1;
        slug = format!("{base}-{suffix}");
    }
    let project = projects::create(
        &mut tx,
        access.org_id,
        &slug,
        &name,
        None,
        &serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(project.id),
        &access.caller,
        "project.created",
        "project",
        Some(&project.id.to_string()),
        &serde_json::json!({"slug": project.slug}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(ProjectView::from(project))))
}

async fn list_audit_events(
    State(state): State<AppState>,
    access: OrgAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<AuditEvent>>> {
    access.require(Need::Admin)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let rows = audit::list(&mut tx, access.org_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List::from(rows)))
}

fn check_slug(check: &mut Validation, slug: &str) {
    let valid = !slug.is_empty()
        && slug.len() <= 60
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !valid {
        check.push("/slug", "Use lower-case letters, digits and single dashes.");
    }
}

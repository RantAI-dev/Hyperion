//! Provisioning for host platforms: an instance admin or an org-level admin key creates and
//! updates an org and its projects by the host's own ids.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::put;
use axum::{Json, Router};
use hyperion_db::repo::{orgs, projects};
use serde::Deserialize;

use crate::auth::{Caller, CallerKind};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, PathParams};
use crate::resources::common::{self, Validation, created_status, slugify};
use crate::state::AppState;
use crate::views::identity::{OrgView, ProjectView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/provisioning/orgs/{externalId}", put(upsert_org))
        .route(
            "/v1/provisioning/orgs/{externalId}/projects/{projectExternalId}",
            put(upsert_project),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProvisionOrgRequest {
    name: String,
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProvisionProjectRequest {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgExternalPath {
    external_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectExternalPath {
    external_id: String,
    project_external_id: String,
}

async fn upsert_org(
    State(state): State<AppState>,
    caller: Caller,
    PathParams(path): PathParams<OrgExternalPath>,
    JsonBody(request): JsonBody<ProvisionOrgRequest>,
) -> ApiResult<(StatusCode, Json<OrgView>)> {
    require_provisioner(&caller)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("name", &name, 200);
    external_id(&mut check, "externalId", &path.external_id);
    check.finish()?;

    let slug = request.slug.unwrap_or_else(|| slugify(&name));
    let mut tx = state.db().system().await?;
    let (org, created) =
        orgs::upsert_by_external_id(&mut tx, &path.external_id, &name, &slug).await?;
    tx.commit().await?;

    common::audit(
        &state,
        org.id,
        None,
        &caller,
        "org.provisioned",
        "org",
        Some(&org.id.to_string()),
        &serde_json::json!({"externalId": path.external_id}),
    )
    .await?;
    Ok((created_status(created), Json(OrgView::from(org))))
}

async fn upsert_project(
    State(state): State<AppState>,
    caller: Caller,
    PathParams(path): PathParams<ProjectExternalPath>,
    JsonBody(request): JsonBody<ProvisionProjectRequest>,
) -> ApiResult<(StatusCode, Json<ProjectView>)> {
    require_provisioner(&caller)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("name", &name, 200);
    external_id(&mut check, "externalId", &path.external_id);
    external_id(&mut check, "projectExternalId", &path.project_external_id);
    check.finish()?;

    let mut tx = state.db().system().await?;
    let org = orgs::find_by_external_id(&mut tx, &path.external_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;

    let mut tx = state.db().tenant(org.id).await?;
    let (project, created) = projects::upsert_by_external_id(
        &mut tx,
        org.id,
        &path.project_external_id,
        &name,
        &slugify(&name),
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        org.id,
        Some(project.id),
        &caller,
        "project.provisioned",
        "project",
        Some(&project.id.to_string()),
        &serde_json::json!({"externalId": path.project_external_id}),
    )
    .await?;
    Ok((created_status(created), Json(ProjectView::from(project))))
}

fn require_provisioner(caller: &Caller) -> ApiResult<()> {
    let allowed = match &caller.kind {
        CallerKind::User(user) => user.is_instance_admin,
        CallerKind::ApiKey(key) => {
            key.project_id.is_none() && key.scopes.iter().any(|scope| scope == "admin")
        }
        CallerKind::Embed(_) => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(AppError::forbidden()
            .message("Provisioning needs an instance admin or an org-level admin key."))
    }
}

fn external_id(check: &mut Validation, field: &str, value: &str) {
    if value.trim().is_empty() || value.chars().count() > 200 || value.contains(char::is_control) {
        check.push(field, "Use 1 to 200 characters with no control characters.");
    }
}

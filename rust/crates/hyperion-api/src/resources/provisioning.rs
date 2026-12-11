//! Provisioning for host platforms: an instance admin or a host's org-level admin key creates and
//! updates the orgs that host provisions and their projects, by the host's own ids.
//!
//! An org belongs to the host that made it (`orgs.provisioned_by_org_id`). A host key reaches only
//! orgs it provisioned, and another host's `externalId` is `404`, exactly like an id that does not
//! exist. An instance-admin session provisions the orgs no host owns; see the handoff for what
//! "instance admin" means in this code.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::put;
use axum::{Json, Router};
use hyperion_db::repo::{orgs, projects};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::{Caller, CallerKind};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, PathParams};
use crate::resources::common::{self, Validation, created_status, slugify, unique_org_slug};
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

/// Who is provisioning, and therefore which orgs it can see.
#[derive(Debug, Clone, Copy)]
enum Provisioner {
    /// A session of an instance admin: reaches the orgs no host owns.
    InstanceAdmin,
    /// An org-level admin key of a host: reaches only the orgs that host provisioned.
    Host(Uuid),
}

impl Provisioner {
    /// The `provisioned_by_org_id` this caller's orgs carry; `None` is the instance-admin scope.
    const fn scope(self) -> Option<Uuid> {
        match self {
            Self::InstanceAdmin => None,
            Self::Host(org_id) => Some(org_id),
        }
    }
}

async fn upsert_org(
    State(state): State<AppState>,
    caller: Caller,
    PathParams(path): PathParams<OrgExternalPath>,
    JsonBody(request): JsonBody<ProvisionOrgRequest>,
) -> ApiResult<(StatusCode, Json<OrgView>)> {
    let provisioner = require_provisioner(&caller)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    external_id(&mut check, "externalId", &path.external_id);
    check.finish()?;

    let base = request.slug.unwrap_or_else(|| slugify(&name));
    let owner = provisioner.scope();
    let mut tx = state.db().system().await?;
    // A rename keeps the slug it had, so a host that renames a customer does not break links; a
    // new org gets a slug no other org holds, even when two hosts name their customer the same.
    let slug = match orgs::find_by_external_id(&mut tx, owner, &path.external_id).await? {
        Some(org) => org.slug,
        None => unique_org_slug(&mut tx, &base).await?,
    };
    let (org, created) =
        orgs::upsert_by_external_id(&mut tx, owner, &path.external_id, &name, &slug).await?;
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
    let provisioner = require_provisioner(&caller)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    external_id(&mut check, "externalId", &path.external_id);
    external_id(&mut check, "projectExternalId", &path.project_external_id);
    check.finish()?;

    let mut tx = state.db().system().await?;
    let org = orgs::find_by_external_id(&mut tx, provisioner.scope(), &path.external_id)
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

fn require_provisioner(caller: &Caller) -> ApiResult<Provisioner> {
    match &caller.kind {
        CallerKind::User(user) if user.is_instance_admin => Ok(Provisioner::InstanceAdmin),
        CallerKind::ApiKey(key)
            if key.project_id.is_none() && key.scopes.iter().any(|scope| scope == "admin") =>
        {
            Ok(Provisioner::Host(key.org_id))
        }
        _ => Err(AppError::forbidden()
            .message("Provisioning needs an instance admin or an org-level admin key.")),
    }
}

fn external_id(check: &mut Validation, field: &str, value: &str) {
    if value.trim().is_empty() || value.chars().count() > 200 || value.contains(char::is_control) {
        check.push(field, "Use 1 to 200 characters with no control characters.");
    }
}

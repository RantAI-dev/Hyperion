//! One project: read it and change its settings.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::repo::projects;
use serde::Deserialize;
use serde_json::Value;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::JsonBody;
use crate::resources::common::{self, Validation};
use crate::resources::redaction;
use crate::state::AppState;
use crate::views::identity::ProjectView;

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/v1/projects/{projectId}",
        get(get_project).patch(patch_project),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectPatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    settings: Option<Value>,
}

async fn get_project(
    State(state): State<AppState>,
    access: ProjectAccess,
) -> ApiResult<Json<ProjectView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let project = projects::get(&mut tx, access.org_id, access.project_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(ProjectView::from(project)))
}

async fn patch_project(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<ProjectPatch>,
) -> ApiResult<Json<ProjectView>> {
    access.require(Need::Admin)?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let current = projects::get(&mut tx, access.org_id, access.project_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let name = request.name.unwrap_or_else(|| current.name.clone());
    let name = name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    check.finish()?;
    let settings = request.settings.unwrap_or(current.settings);
    let settings = check_settings(&settings)?;

    let project =
        projects::update(&mut tx, access.org_id, access.project_id, &name, &settings).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "project.updated",
        "project",
        Some(&access.project_id.to_string()),
        &serde_json::json!({"name": project.name}),
    )
    .await?;
    Ok(Json(ProjectView::from(project)))
}

/// Checks a project's settings and returns them with `redaction.kinds` de-duplicated, which is
/// what gets stored: a repeated kind would redact the same text twice for no gain.
fn check_settings(settings: &Value) -> ApiResult<Value> {
    let mut errors = Validation::new();
    let Some(object) = settings.as_object() else {
        return Err(AppError::field("/settings", "Settings must be an object."));
    };
    for key in object.keys() {
        match key.as_str() {
            "retentionDays" | "redaction" | "budgetMicroUsdPerMonth" => {}
            _ => errors.push(
                &format!("/settings/{key}"),
                "This setting is not one the project accepts.",
            ),
        }
    }
    if let Some(retention) = object.get("retentionDays")
        && !retention.is_null()
        && retention.as_u64().is_none()
    {
        errors.push(
            "/settings/retentionDays",
            "Use a whole number of days, or null.",
        );
    }
    if let Some(budget) = object.get("budgetMicroUsdPerMonth")
        && !budget.is_null()
        && budget.as_u64().is_none()
    {
        errors.push(
            "/settings/budgetMicroUsdPerMonth",
            "Use a whole number of micro-USD, or null.",
        );
    }
    let mut kinds: Option<Vec<String>> = None;
    if let Some(redaction) = object.get("redaction") {
        match redaction.as_object() {
            None => errors.push("/settings/redaction", "Redaction must be an object."),
            Some(redaction) => {
                for key in redaction.keys() {
                    if key != "kinds" {
                        errors.push(
                            &format!("/settings/redaction/{key}"),
                            "This setting is not one redaction accepts.",
                        );
                    }
                }
                if let Some(value) = redaction.get("kinds") {
                    match value.as_array() {
                        None => errors.push(
                            "/settings/redaction/kinds",
                            "Use a list of redaction kind names.",
                        ),
                        // The guard policy validator applies the same rule: an unknown name would
                        // be saved and then silently redact nothing.
                        Some(items) => {
                            kinds = Some(redaction::checked_kinds(
                                &mut errors,
                                "/settings/redaction/kinds",
                                items
                                    .iter()
                                    .enumerate()
                                    .map(|(index, item)| (index, item.as_str())),
                            ));
                        }
                    }
                }
            }
        }
    }
    errors.finish()?;
    let mut normalised = settings.clone();
    if let Some(kinds) = kinds
        && let Some(redaction) = normalised
            .get_mut("redaction")
            .and_then(Value::as_object_mut)
    {
        redaction.insert("kinds".to_owned(), serde_json::json!(kinds));
    }
    Ok(normalised)
}

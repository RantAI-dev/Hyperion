//! The cases inside a suite, and a child suite opting out of an inherited one.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hyperion_core::{CasePolicy, CaseSpec};
use hyperion_db::repo::{cases, suites};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation};
use crate::resources::suites::{own_suite, visible_suite};

/// The suite a caller may write a case into. `POST …/suites/{id}/cases` and `to-suite` both use
/// this function, so an org-level suite admits exactly the same callers through either door.
///
/// # Errors
/// `404 not_found` for a suite another tenant or another project owns, and an embed token pinned to
/// another target.
pub(crate) async fn writable_case_suite(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<hyperion_db::models::suite::Suite> {
    let suite = own_suite(conn, access, id).await?;
    if let Some(target_id) = suite.target_id {
        access.require_target(target_id)?;
    }
    Ok(suite)
}
use crate::state::AppState;
use crate::views::suite::CaseView;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}/cases",
            get(list_cases).post(create_case),
        )
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}/opt-outs",
            post(add_opt_out),
        )
        .route(
            "/v1/projects/{projectId}/cases/{caseId}",
            axum::routing::patch(patch_case),
        )
        .route(
            "/v1/projects/{projectId}/cases/{caseId}/archive",
            post(archive_case),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuitePath {
    suite_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CasePath {
    case_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewCaseRequest {
    spec: CaseSpec,
    #[serde(default)]
    policy: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CasePatch {
    #[serde(default)]
    spec: Option<CaseSpec>,
    #[serde(default)]
    policy: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OptOutRequest {
    case_id: Uuid,
    reason: String,
}

async fn list_cases(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
) -> ApiResult<Json<List<CaseView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = visible_suite(&mut tx, &access, path.suite_id).await?;
    if let Some(target_id) = suite.target_id {
        access.require_target(target_id)?;
    }
    let rows = cases::list(&mut tx, access.org_id, suite.id, false).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(CaseView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_case(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
    JsonBody(request): JsonBody<NewCaseRequest>,
) -> ApiResult<(StatusCode, Json<CaseView>)> {
    access.require(Need::Write)?;
    let mut spec = request.spec;
    if let Some(policy) = request.policy.as_deref() {
        spec.policy = parse_policy(policy)?;
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = writable_case_suite(&mut tx, &access, path.suite_id).await?;
    let defaults = suites::to_spec(&mut tx, access.org_id, suite.id)
        .await?
        .defaults;
    let mut check = Validation::new();
    if !hyperion_core::suite::is_kebab_key(&spec.key) {
        check.push(
            "/spec/key",
            "Use lower-case letters, digits and single dashes.",
        );
    }
    common::check_case(&mut check, "/spec", &spec, &defaults);
    common::check_assertions_for_server(
        &mut check,
        "/spec/assert",
        &spec.assert,
        state.config().allow_private_networks,
    );
    check.finish()?;
    let existing = cases::list(&mut tx, access.org_id, suite.id, true).await?;
    let position = existing
        .iter()
        .map(|case| case.position)
        .max()
        .map_or(0, |position| position.saturating_add(1));
    let case = cases::create(&mut tx, Some(access.org_id), suite.id, &spec, position).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "case.created",
        "case",
        Some(&case.id.to_string()),
        &serde_json::json!({"suiteId": suite.id, "key": case.key}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(CaseView::from(case))))
}

async fn patch_case(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<CasePath>,
    JsonBody(request): JsonBody<CasePatch>,
) -> ApiResult<Json<CaseView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let case = own_case(&mut tx, &access, path.case_id).await?;
    let mut spec = match request.spec {
        Some(spec) => spec,
        None => case.spec.0.clone(),
    };
    if spec.key != case.key {
        return Err(AppError::field(
            "/spec/key",
            "A case keeps its key once created.",
        ));
    }
    if let Some(policy) = request.policy.as_deref() {
        spec.policy = parse_policy(policy)?;
    }
    let defaults = suites::to_spec(&mut tx, access.org_id, case.suite_id)
        .await?
        .defaults;
    let mut check = Validation::new();
    common::check_case(&mut check, "/spec", &spec, &defaults);
    common::check_assertions_for_server(
        &mut check,
        "/spec/assert",
        &spec.assert,
        state.config().allow_private_networks,
    );
    check.finish()?;
    let updated = cases::update(&mut tx, access.org_id, case.id, &spec).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "case.updated",
        "case",
        Some(&updated.id.to_string()),
        &serde_json::json!({"key": updated.key}),
    )
    .await?;
    Ok(Json(CaseView::from(updated)))
}

async fn archive_case(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<CasePath>,
) -> ApiResult<Json<CaseView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let case = own_case(&mut tx, &access, path.case_id).await?;
    let archived = cases::archive(&mut tx, access.org_id, case.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "case.archived",
        "case",
        Some(&archived.id.to_string()),
        &serde_json::json!({"key": archived.key}),
    )
    .await?;
    Ok(Json(CaseView::from(archived)))
}

async fn add_opt_out(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
    JsonBody(request): JsonBody<OptOutRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    access.require(Need::Write)?;
    let reason = request.reason.trim().to_owned();
    let mut check = Validation::new();
    check.name("/reason", &reason, 500);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = own_suite(&mut tx, &access, path.suite_id).await?;
    let case = cases::get(&mut tx, access.org_id, request.case_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    if case.suite_id == suite.id {
        return Err(AppError::field(
            "/caseId",
            "A suite cannot opt out of its own case.",
        ));
    }
    let ancestors = suites::ancestors(&mut tx, access.org_id, suite.id).await?;
    if !ancestors.iter().any(|parent| parent.id == case.suite_id) {
        return Err(AppError::not_found());
    }
    if case.policy == "required" {
        return Err(AppError::conflict(
            "A required case cannot be opted out of. Change its policy in the parent suite first.",
        ));
    }
    let user_id = access.caller.user().map(|user| user.user_id);
    cases::opt_out(&mut tx, access.org_id, suite.id, case.id, &reason, user_id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "case.opted_out",
        "case",
        Some(&case.id.to_string()),
        &serde_json::json!({"suiteId": suite.id, "reason": reason}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"caseId": case.id, "reason": reason})),
    ))
}

/// A case the tenant owns and its suite belongs to this project.
async fn own_case(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<hyperion_db::models::suite::CaseRecord> {
    let case = cases::get(conn, access.org_id, id)
        .await?
        .filter(|case| case.org_id == Some(access.org_id))
        .ok_or_else(AppError::not_found)?;
    let suite = visible_suite(conn, access, case.suite_id).await?;
    if suite.org_id != Some(access.org_id) {
        return Err(AppError::not_found());
    }
    Ok(case)
}

fn parse_policy(text: &str) -> ApiResult<CasePolicy> {
    match text {
        "default" => Ok(CasePolicy::Default),
        "required" => Ok(CasePolicy::Required),
        _ => Err(AppError::field("/policy", "Use default or required.")),
    }
}

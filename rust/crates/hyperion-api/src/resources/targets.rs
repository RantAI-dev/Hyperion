//! Targets (the agents under test): list, create, read, update, and the version-quality chart.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Extension, Json, Router};
use hyperion_db::models::target::Target;
use hyperion_db::repo::{runs, suites, target_versions, targets};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{EmbedRoute, Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation, check_no_secrets};
use crate::state::AppState;
use crate::views::target::{TargetView, VersionQualityView, VersionRunQualityView};

/// Every `…/targets/{targetRef}` route accepts the target's id or its key.
pub(crate) const TARGET_PARAM: &str = "{targetRef}";

const KINDS: [&str; 4] = ["http", "openai", "anthropic", "callback"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/targets",
            // The write beside the read is still refused for a token: `require(Need::Write)` is a
            // session or API-key rule, while the declaration only opens the GET.
            get(list_targets)
                .post(create_target)
                .layer(Extension(EmbedRoute("agent_quality"))),
        )
        .route(
            &format!("/v1/projects/{{projectId}}/targets/{TARGET_PARAM}"),
            get(get_target)
                .patch(patch_target)
                .layer(Extension(EmbedRoute("agent_quality"))),
        )
        .route(
            &format!("/v1/projects/{{projectId}}/targets/{TARGET_PARAM}/quality"),
            get(quality).layer(Extension(EmbedRoute("agent_quality"))),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewTargetRequest {
    key: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    kind: String,
    config: Value,
    #[serde(default)]
    is_redteam_allowed: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TargetPatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    config: Option<Value>,
    #[serde(default)]
    is_redteam_allowed: Option<bool>,
    #[serde(default)]
    is_archived: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TargetFilter {
    #[serde(default)]
    include_archived: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TargetPath {
    pub target_ref: String,
}

#[derive(Debug, Deserialize)]
struct QualityQuery {
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, serde::Serialize)]
struct QualityList {
    data: Vec<VersionQualityView>,
}

async fn list_targets(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(filter): QueryParams<TargetFilter>,
) -> ApiResult<Json<List<TargetView>>> {
    access.require(Need::Read)?;
    let include_archived = filter.include_archived.unwrap_or(false);
    let mut tx = state.db().tenant(access.org_id).await?;

    if let Some(pinned) = access.pinned_target() {
        let found = targets::get(&mut tx, access.org_id, pinned)
            .await?
            .filter(|target| target.project_id == access.project_id)
            .filter(|target| include_archived || !target.is_archived);
        let response = match found {
            Some(target) => {
                let latest = target_versions::latest(&mut tx, access.org_id, target.id).await?;
                List::single(TargetView::new(target, latest))
            }
            None => List::empty(),
        };
        tx.commit().await?;
        return Ok(Json(response));
    }

    let request = page.request()?;
    let page = targets::list(
        &mut tx,
        access.org_id,
        access.project_id,
        include_archived,
        &request,
    )
    .await?;
    let mut data = Vec::with_capacity(page.data.len());
    for target in page.data {
        let latest = target_versions::latest(&mut tx, access.org_id, target.id).await?;
        data.push(TargetView::new(target, latest));
    }
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn create_target(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewTargetRequest>,
) -> ApiResult<(StatusCode, Json<TargetView>)> {
    access.require(Need::Write)?;
    let key = request.key.trim().to_owned();
    let name = request.name.trim().to_owned();
    let description = request.description.unwrap_or_default().trim().to_owned();
    let mut check = Validation::new();
    check_target_key(&mut check, &key);
    check.name("/name", &name, 200);
    check.one_of("/kind", &request.kind, &KINDS);
    if !request.config.is_object() {
        check.push("/config", "Config must be a JSON object.");
    }
    check.finish()?;
    check_no_secrets(&request.config)?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let target = targets::create(
        &mut tx,
        &targets::NewTarget {
            org_id: access.org_id,
            project_id: access.project_id,
            key: &key,
            name: &name,
            description: &description,
            kind: &request.kind,
            config: &request.config,
            is_redteam_allowed: request.is_redteam_allowed.unwrap_or(false),
        },
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "target.created",
        "target",
        Some(&target.id.to_string()),
        &serde_json::json!({"key": target.key}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(TargetView::new(target, None))))
}

async fn get_target(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TargetPath>,
) -> ApiResult<Json<TargetView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let target = resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    access.require_target(target.id)?;
    let latest = target_versions::latest(&mut tx, access.org_id, target.id).await?;
    tx.commit().await?;
    Ok(Json(TargetView::new(target, latest)))
}

async fn patch_target(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TargetPath>,
    JsonBody(request): JsonBody<TargetPatch>,
) -> ApiResult<Json<TargetView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let target = resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    access.require_target(target.id)?;

    let name = request.name.unwrap_or_else(|| target.name.clone());
    let name = name.trim().to_owned();
    let description = request
        .description
        .unwrap_or_else(|| target.description.clone())
        .trim()
        .to_owned();
    let config = request.config.unwrap_or_else(|| target.config.clone());
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    if !config.is_object() {
        check.push("/config", "Config must be a JSON object.");
    }
    check.finish()?;
    check_no_secrets(&config)?;

    let updated = targets::update(
        &mut tx,
        access.org_id,
        target.id,
        &targets::TargetUpdate {
            name: &name,
            description: &description,
            config: &config,
            is_redteam_allowed: request
                .is_redteam_allowed
                .unwrap_or(target.is_redteam_allowed),
            is_archived: request.is_archived.unwrap_or(target.is_archived),
        },
    )
    .await?;
    let latest = target_versions::latest(&mut tx, access.org_id, updated.id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "target.updated",
        "target",
        Some(&updated.id.to_string()),
        &serde_json::json!({"isArchived": updated.is_archived}),
    )
    .await?;
    Ok(Json(TargetView::new(updated, latest)))
}

async fn quality(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TargetPath>,
    QueryParams(query): QueryParams<QualityQuery>,
) -> ApiResult<Json<QualityList>> {
    access.require(Need::Read)?;
    let limit = query.limit.unwrap_or(20);

    let mut tx = state.db().tenant(access.org_id).await?;
    let target = resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    access.require_target(target.id)?;
    let page = target_versions::list(
        &mut tx,
        access.org_id,
        target.id,
        &hyperion_db::PageRequest::clamped(Some(limit), None)?,
    )
    .await?;

    let mut versions = Vec::with_capacity(page.data.len());
    for version in page.data {
        let rows =
            runs::list_for_version(&mut tx, access.org_id, access.project_id, version.id, 50)
                .await?;
        let mut points = Vec::with_capacity(rows.len());
        for run in rows {
            let suite_key = suites::get(&mut tx, access.org_id, run.suite_id)
                .await?
                .map_or_else(String::new, |suite| suite.key);
            points.push(VersionRunQualityView {
                run_id: run.id,
                suite_id: run.suite_id,
                suite_key,
                status: run.status,
                pass_rate: run.summary.as_ref().map(|summary| summary.pass_rate),
                ci_low: run.summary.as_ref().map(|summary| summary.ci_low),
                ci_high: run.summary.as_ref().map(|summary| summary.ci_high),
                cost_micro_usd: run.cost_micro_usd,
                is_cost_partial: run.is_cost_partial,
                latency_p95_ms: run.summary.as_ref().map(|summary| summary.latency_p95_ms),
                regressed: count(&run.comparison, "regressed"),
                improved: count(&run.comparison, "improved"),
                gate_is_passed: run
                    .gate_result
                    .as_ref()
                    .and_then(|gate| gate.get("isPassed"))
                    .and_then(Value::as_bool),
            });
        }
        versions.push(VersionQualityView {
            version: version.into(),
            runs: points,
        });
    }
    tx.commit().await?;
    Ok(Json(QualityList { data: versions }))
}

fn count(comparison: &Option<Value>, field: &str) -> u32 {
    comparison
        .as_ref()
        .and_then(|comparison| comparison.get(field))
        .and_then(Value::as_u64)
        .map_or(0, |value| u32::try_from(value).unwrap_or(u32::MAX))
}

/// The target a URL segment names, by id or by key, inside this project.
///
/// # Errors
/// `404 not_found` when no such target exists in this project.
pub(crate) async fn resolve(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    reference: &str,
) -> ApiResult<Target> {
    let target = match Uuid::parse_str(reference) {
        Ok(id) => targets::get(conn, org_id, id).await?,
        Err(_) => targets::by_key(conn, org_id, project_id, reference).await?,
    };
    target
        .filter(|target| target.project_id == project_id)
        .ok_or_else(AppError::not_found)
}

fn check_target_key(check: &mut Validation, key: &str) {
    let valid = !key.is_empty()
        && key.chars().count() <= 100
        && !key.contains(char::is_whitespace)
        && !key.contains('/');
    if !valid {
        check.push("/key", "Use 1 to 100 characters with no spaces or slashes.");
    }
}

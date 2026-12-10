//! Service-level objectives and the alerts they fire. An SLO's indicator decides what objective
//! range is meaningful, and its target must be one of the project's own.
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch};
use axum::{Json, Router};
use hyperion_db::models::monitor::Slo;
use hyperion_db::repo::{slos, targets};
use serde::Deserialize;
use serde::de::Deserializer;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::Validation;
use crate::state::AppState;
use crate::views::monitor::{AlertView, SloView};

const COMPARATORS: [&str; 2] = ["gte", "lte"];
const ALERT_STATES: [&str; 2] = ["firing", "resolved"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/slos",
            get(list_slos).post(create_slo),
        )
        .route(
            "/v1/projects/{projectId}/slos/{sloId}",
            patch(patch_slo).delete(delete_slo),
        )
        .route("/v1/projects/{projectId}/alerts", get(list_alerts))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewSloRequest {
    name: String,
    #[serde(default)]
    target_id: Option<Uuid>,
    indicator: String,
    comparator: String,
    objective: f64,
    window_minutes: i32,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SloPatch {
    #[serde(default)]
    name: Option<String>,
    /// Missing keeps the target, `null` clears it, an id sets it.
    #[serde(default, deserialize_with = "double_option")]
    target_id: Option<Option<Uuid>>,
    #[serde(default)]
    indicator: Option<String>,
    #[serde(default)]
    comparator: Option<String>,
    #[serde(default)]
    objective: Option<f64>,
    #[serde(default)]
    window_minutes: Option<i32>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SloPath {
    slo_id: Uuid,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlertQuery {
    #[serde(default)]
    state: Option<String>,
}

async fn list_slos(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<SloView>>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = slos::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page.data.into_iter().map(SloView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn create_slo(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewSloRequest>,
) -> ApiResult<(StatusCode, Json<SloView>)> {
    access.require(Need::Write)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("name", &name, 200);
    check_slo(
        &mut check,
        &request.indicator,
        &request.comparator,
        request.objective,
        request.window_minutes,
    );
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let target_id = resolve_target(&mut tx, &access, request.target_id).await?;
    let slo = slos::create(
        &mut tx,
        &slos::NewSlo {
            org_id: access.org_id,
            project_id: access.project_id,
            target_id,
            name: &name,
            indicator: &request.indicator,
            comparator: &request.comparator,
            objective: request.objective,
            window_minutes: request.window_minutes,
            is_enabled: request.is_enabled.unwrap_or(true),
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(SloView::from(slo))))
}

async fn patch_slo(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SloPath>,
    JsonBody(request): JsonBody<SloPatch>,
) -> ApiResult<Json<SloView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let slo = resolve(&mut tx, &access, path.slo_id).await?;
    let name = request
        .name
        .unwrap_or_else(|| slo.name.clone())
        .trim()
        .to_owned();
    let indicator = request.indicator.unwrap_or_else(|| slo.indicator.clone());
    let comparator = request.comparator.unwrap_or_else(|| slo.comparator.clone());
    let objective = request.objective.unwrap_or(slo.objective);
    let window_minutes = request.window_minutes.unwrap_or(slo.window_minutes);
    let mut check = Validation::new();
    check.name("name", &name, 200);
    check_slo(
        &mut check,
        &indicator,
        &comparator,
        objective,
        window_minutes,
    );
    check.finish()?;
    let target_id =
        resolve_target(&mut tx, &access, request.target_id.unwrap_or(slo.target_id)).await?;
    let updated = slos::update(
        &mut tx,
        access.org_id,
        slo.id,
        &slos::SloUpdate {
            target_id,
            name: &name,
            indicator: &indicator,
            comparator: &comparator,
            objective,
            window_minutes,
            is_enabled: request.is_enabled.unwrap_or(slo.is_enabled),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(SloView::from(updated)))
}

async fn delete_slo(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SloPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let slo = resolve(&mut tx, &access, path.slo_id).await?;
    slos::delete(&mut tx, access.org_id, slo.id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_alerts(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(query): QueryParams<AlertQuery>,
) -> ApiResult<Json<List<AlertView>>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    let request = page.request()?;
    if let Some(state) = query.state.as_deref()
        && !ALERT_STATES.contains(&state)
    {
        return Err(AppError::field("state", "Use firing or resolved."));
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = slos::alerts(
        &mut tx,
        access.org_id,
        access.project_id,
        query.state.as_deref(),
        &request,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page.data.into_iter().map(AlertView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// The SLO a session may change: its project must be the one in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve(conn: &mut PgConnection, access: &ProjectAccess, id: Uuid) -> ApiResult<Slo> {
    slos::get(conn, access.org_id, id)
        .await?
        .filter(|slo| slo.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

async fn resolve_target(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    target_id: Option<Uuid>,
) -> ApiResult<Option<Uuid>> {
    let Some(target_id) = target_id else {
        return Ok(None);
    };
    let target = targets::get(conn, access.org_id, target_id)
        .await?
        .filter(|target| target.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    access.require_target(target.id)?;
    Ok(Some(target.id))
}

/// The allowed objective range for an indicator; `None` when the indicator is unknown.
fn objective_range(indicator: &str) -> Option<(f64, f64)> {
    match indicator {
        "error_rate" | "negative_feedback_rate" | "online_pass_rate" => Some((0.0, 1.0)),
        "latency_p95_ms" => Some((0.0, 86_400_000.0)),
        "cost_per_trace_micro_usd" => Some((0.0, 1_000_000_000.0)),
        other => {
            let metric = other.strip_prefix("online_metric:")?;
            if !valid_metric_name(metric) {
                return None;
            }
            Some((0.0, 1.0))
        }
    }
}

/// Tells a missing field (`None`) from an explicit `null` (`Some(None)`): serde's plain
/// `Option<Option<T>>` collapses both to `None`, so a PATCH could never clear a target.
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `^[a-z0-9][a-z0-9_.:-]{0,63}$`: a metric name the score table can carry.
fn valid_metric_name(metric: &str) -> bool {
    let bytes = metric.as_bytes();
    bytes.len() <= 64
        && bytes
            .first()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes.iter().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'_' | b'.' | b':' | b'-')
        })
}

fn check_slo(
    check: &mut Validation,
    indicator: &str,
    comparator: &str,
    objective: f64,
    window_minutes: i32,
) {
    match objective_range(indicator) {
        Some((low, high)) => {
            if !objective.is_finite() || objective < low || objective > high {
                check.push(
                    "objective",
                    &format!("For {indicator}, use an objective between {low} and {high}."),
                );
            }
        }
        None => check.push(
            "indicator",
            "Use error_rate, negative_feedback_rate, latency_p95_ms, cost_per_trace_micro_usd, \
             online_pass_rate or online_metric:<metric>.",
        ),
    }
    check.one_of("comparator", comparator, &COMPARATORS);
    if !(5..=43_200).contains(&window_minutes) {
        check.push("windowMinutes", "Use 5 to 43200 minutes.");
    }
}

#[cfg(test)]
mod tests {
    use super::valid_metric_name;

    #[test]
    fn metric_names_follow_the_score_table_shape() {
        for valid in ["helpfulness", "a", "gpt4.pass_rate", "a:b", "a-b", "9lives"] {
            assert!(valid_metric_name(valid), "{valid}");
        }
        for invalid in [
            "",
            "Uppercase",
            "-leading",
            "_leading",
            ".leading",
            "with space",
            "emoji✓",
        ] {
            assert!(!valid_metric_name(invalid), "{invalid}");
        }
        assert!(valid_metric_name(&"a".repeat(64)));
        assert!(!valid_metric_name(&"a".repeat(65)));
    }
}

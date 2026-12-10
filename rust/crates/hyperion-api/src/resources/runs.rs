//! Runs: queue one evaluation, list and read them, cancel, read trials, compare with a baseline.
//!
//! A run's real work happens in the worker (`eval_run` job). The API only validates, estimates,
//! stores the queued run and its job in one transaction, and reads the result back.

use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hyperion_core::{CasePolicy, SuiteSpec};
use hyperion_db::repo::idempotency::{self, Begin};
use hyperion_db::repo::{cases, jobs, overview, runs, suites, target_versions, trials};
use hyperion_eval::{RunPlan, estimate};
use hyperion_providers::PriceTable;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

use crate::access::{EmbedRoute, Need, ProjectAccess};
use crate::crypto::sha256_hex;
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation, idempotency_key};
use crate::resources::run_data;
use crate::resources::suites::visible_suite;
use crate::resources::targets::{self as target_resource};
use crate::state::AppState;
use crate::views::run::{ComparisonView, RunNames, RunView, ScoreView, TrialView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/runs",
            get(list_runs).post(create_run),
        )
        .route(
            "/v1/projects/{projectId}/runs/{runId}",
            get(get_run).layer(Extension(EmbedRoute("run_diff"))),
        )
        .route(
            "/v1/projects/{projectId}/runs/{runId}/cancel",
            post(cancel_run),
        )
        .route(
            "/v1/projects/{projectId}/runs/{runId}/trials",
            get(list_trials),
        )
        .route(
            "/v1/projects/{projectId}/runs/{runId}/compare",
            get(compare_runs),
        )
}

// The run-diff element reads one run, so that route opts in to its view; every other run route
// stays closed to embed tokens.

const RUN_STATUSES: [&str; 5] = ["queued", "running", "succeeded", "failed", "cancelled"];
/// Who may ask for a run. `publish` is written only by the version route itself.
const RUN_TRIGGERS: &[&str] = &["api", "ci"];

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewRunRequest {
    suite_id: Uuid,
    target_id: Uuid,
    #[serde(default)]
    target_version_id: Option<Uuid>,
    #[serde(default)]
    trials: Option<u32>,
    #[serde(default)]
    budget_micro_usd: Option<i64>,
    #[serde(default)]
    is_dry_run: Option<bool>,
    /// Who asked for the run: `api` for a person or an agent, `ci` for a pipeline. Absent is `api`.
    #[serde(default)]
    trigger: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunPath {
    run_id: Uuid,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunFilter {
    #[serde(default)]
    suite_id: Option<Uuid>,
    #[serde(default)]
    target_id: Option<Uuid>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompareQuery {
    #[serde(default)]
    base_run_id: Option<Uuid>,
}

async fn create_run(
    State(state): State<AppState>,
    access: ProjectAccess,
    headers: HeaderMap,
    JsonBody(request): JsonBody<NewRunRequest>,
) -> ApiResult<Response> {
    access.require(Need::Write)?;
    let mut check = Validation::new();
    if request
        .trials
        .is_some_and(|trials| !(1..=100).contains(&trials))
    {
        check.push("trials", "Use between 1 and 100 trials per case.");
    }
    if request.budget_micro_usd.is_some_and(|budget| budget < 0) {
        check.push("budgetMicroUsd", "Use zero or more micro-USD.");
    }
    let trigger = request.trigger.as_deref().unwrap_or("api");
    check.one_of("trigger", trigger, RUN_TRIGGERS);
    check.finish()?;

    let key = idempotency_key(&headers)?;
    // The hash covers every field, so the same key with another body is a conflict.
    let request_hash = sha256_hex(&serde_json::to_vec(&request).unwrap_or_default());
    let created_by = access.caller.user().map(|user| user.user_id);

    let mut tx = state.db().tenant(access.org_id).await?;
    if let Some(key) = key {
        match idempotency::begin(
            &mut tx,
            access.org_id,
            Some(access.project_id),
            access.caller.actor_id().as_deref(),
            key,
            &request_hash,
        )
        .await?
        {
            Begin::Replay { status, body } => {
                tx.commit().await?;
                let status = StatusCode::from_u16(u16::try_from(status).unwrap_or(200))
                    .unwrap_or(StatusCode::OK);
                return Ok((status, Json(body)).into_response());
            }
            Begin::Conflict | Begin::InProgress => {
                return Err(AppError::conflict(
                    "This Idempotency-Key was used for another request or is still running.",
                ));
            }
            Begin::Reserved => {}
        }
    }

    let suite = visible_suite(&mut tx, &access, request.suite_id).await?;
    let target = target_resource::resolve(
        &mut tx,
        access.org_id,
        access.project_id,
        &request.target_id.to_string(),
    )
    .await?;
    if suite
        .target_id
        .is_some_and(|attached| attached != target.id)
    {
        return Err(AppError::not_found());
    }
    let version = match request.target_version_id {
        Some(id) => Some(
            target_versions::get(&mut tx, access.org_id, id)
                .await?
                .filter(|version| version.target_id == target.id)
                .ok_or_else(AppError::not_found)?,
        ),
        None => target_versions::latest(&mut tx, access.org_id, target.id).await?,
    };
    let spec = resolve_spec(&mut tx, access.org_id, suite.id).await?;
    let plan = RunPlan {
        suite: spec,
        required_case_keys: required_keys_of(&mut tx, access.org_id, suite.id).await?,
        trials: request.trials,
        budget_micro_usd: request.budget_micro_usd,
        concurrency: None,
    };
    let mut prices = PriceTable::builtin();
    let quotes = hyperion_db::repo::model_prices::list(&mut tx).await?;
    if !quotes.is_empty() {
        prices = PriceTable::new(
            quotes
                .into_iter()
                .map(|row| hyperion_providers::ModelPrice {
                    provider: row.provider,
                    model_prefix: row.model_prefix,
                    input_micro_usd_per_mtok: row.input_micro_usd_per_mtok,
                    output_micro_usd_per_mtok: row.output_micro_usd_per_mtok,
                })
                .collect(),
        );
    }
    let estimated = estimate(
        &plan,
        &prices,
        version.as_ref().and_then(|v| v.model.as_deref()),
    );

    if request.is_dry_run.unwrap_or(false) {
        if let Some(key) = key {
            let body = serde_json::to_value(estimated).map_err(|error| {
                tracing::error!(error = %error, "serialising an estimate failed");
                AppError::internal()
            })?;
            idempotency::complete(
                &mut tx,
                access.org_id,
                Some(access.project_id),
                access.caller.actor_id().as_deref(),
                key,
                200,
                &body,
            )
            .await?;
        }
        tx.commit().await?;
        return Ok((StatusCode::OK, Json(estimated)).into_response());
    }

    if let Some(budget) = request.budget_micro_usd
        && budget < estimated.estimated_cost_micro_usd.0
    {
        return Err(
            AppError::new(ErrorCode::BudgetExceeded).details(serde_json::json!({
                "estimatedCostMicroUsd": estimated.estimated_cost_micro_usd.0,
            })),
        );
    }

    let baseline = runs::baseline_candidate(
        &mut tx,
        access.org_id,
        suite.id,
        target.id,
        version.as_ref().map(|version| version.id),
    )
    .await?;
    let resolved = serde_json::to_value(&plan.suite).map_err(|error| {
        tracing::error!(error = %error, "serialising a resolved suite failed");
        AppError::internal()
    })?;
    let run = runs::create(
        &mut tx,
        &runs::NewRun {
            org_id: access.org_id,
            project_id: access.project_id,
            suite_id: suite.id,
            target_id: target.id,
            target_version_id: version.as_ref().map(|version| version.id),
            trigger,
            resolved_suite: &resolved,
            baseline_run_id: baseline.as_ref().map(|base| base.id),
            estimated_cost_micro_usd: Some(estimated.estimated_cost_micro_usd.0),
            budget_micro_usd: request.budget_micro_usd,
            trials_per_case: request.trials.and_then(|trials| i32::try_from(trials).ok()),
            is_redteam: false,
            created_by,
        },
    )
    .await?;
    let dedupe = format!("eval_run:{}", run.id);
    jobs::enqueue(
        &mut tx,
        &jobs::NewJob {
            org_id: access.org_id,
            project_id: Some(access.project_id),
            kind: "eval_run",
            payload: &serde_json::json!({"runId": run.id}),
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;

    let view = RunView::new(
        run,
        RunNames {
            suite_key: suite.key,
            suite_name: suite.name,
            target_key: target.key,
            target_name: target.name,
            target_version: version.map(|version| (version.version, version.label)),
        },
    );
    if let Some(key) = key {
        let body = serde_json::to_value(&view).map_err(|error| {
            tracing::error!(error = %error, "serialising a run failed");
            AppError::internal()
        })?;
        idempotency::complete(
            &mut tx,
            access.org_id,
            Some(access.project_id),
            access.caller.actor_id().as_deref(),
            key,
            202,
            &body,
        )
        .await?;
    }
    let run_id = view.id;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "run.queued",
        "run",
        Some(&run_id.to_string()),
        &serde_json::json!({"suiteId": view.suite_id, "targetId": view.target_id}),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(view)).into_response())
}

async fn list_runs(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(filter): QueryParams<RunFilter>,
) -> ApiResult<Json<List<RunView>>> {
    access.require(Need::Read)?;
    if let Some(status) = filter.status.as_deref() {
        let mut check = Validation::new();
        check.one_of("status", status, &RUN_STATUSES);
        check.finish()?;
    }
    let request = page.request()?;
    if let (Some(pinned), Some(requested)) = (access.pinned_target(), filter.target_id)
        && pinned != requested
    {
        return Err(AppError::not_found());
    }
    let target_id = access.pinned_target().or(filter.target_id);
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = runs::list(
        &mut tx,
        access.org_id,
        access.project_id,
        &hyperion_db::models::run::RunFilters {
            suite_id: filter.suite_id,
            target_id,
            status: filter.status.as_deref(),
        },
        &request,
    )
    .await?;
    let data = views_for(&mut tx, access.org_id, access.project_id, page.data).await?;
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn get_run(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
) -> ApiResult<Json<RunView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let run = find_run(&mut tx, &access, path.run_id).await?;
    let view = view_for(&mut tx, access.org_id, access.project_id, run).await?;
    tx.commit().await?;
    Ok(Json(view))
}

async fn cancel_run(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
) -> ApiResult<Json<RunView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let run = find_run(&mut tx, &access, path.run_id).await?;
    let cancelled = runs::cancel(&mut tx, access.org_id, run.id).await?;
    jobs::cancel_for_run(&mut tx, access.org_id, run.id).await?;
    let view = view_for(&mut tx, access.org_id, access.project_id, cancelled).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "run.cancelled",
        "run",
        Some(&view.id.to_string()),
        &serde_json::json!({}),
    )
    .await?;
    Ok(Json(view))
}

async fn list_trials(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
) -> ApiResult<Json<List<TrialView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let run = find_run(&mut tx, &access, path.run_id).await?;
    let rows = trials::list(&mut tx, access.org_id, run.id).await?;
    let scores = hyperion_db::repo::scores::list_for_run(&mut tx, access.org_id, run.id).await?;
    let data = rows
        .into_iter()
        .map(|trial| {
            let own = scores
                .iter()
                .filter(|score| score.trial_id == Some(trial.id))
                .cloned()
                .map(ScoreView::from)
                .collect();
            TrialView::new(trial, own)
        })
        .collect();
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: None,
    }))
}

async fn compare_runs(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
    QueryParams(query): QueryParams<CompareQuery>,
) -> ApiResult<Json<ComparisonView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let head = find_run(&mut tx, &access, path.run_id).await?;
    let base = match query.base_run_id {
        Some(id) => Some(
            runs::get(&mut tx, access.org_id, id)
                .await?
                .filter(|run| run.project_id == access.project_id)
                .ok_or_else(AppError::not_found)?,
        ),
        None => match head.baseline_run_id {
            Some(id) => runs::get(&mut tx, access.org_id, id).await?,
            None => runs::baseline_for(&mut tx, access.org_id, head.id).await?,
        },
    }
    .ok_or_else(AppError::not_found)?;
    if base.suite_id != head.suite_id {
        return Err(AppError::field(
            "baseRunId",
            "A baseline run must be of the same suite.",
        ));
    }
    // A side that has not finished cannot be compared yet; a side that failed or was cancelled
    // has no summary to compare, which is an answer (with a reason), not an error.
    for side in [&base, &head] {
        if matches!(side.status.as_str(), "queued" | "running") {
            return Err(AppError::new(ErrorCode::RunNotFinished)
                .details(serde_json::json!({"runId": side.id})));
        }
    }
    let reason = if base.summary.is_none() {
        Some(format!(
            "The base run {} before it finished, so there is nothing to compare.",
            base.status
        ))
    } else if head.summary.is_none() {
        Some(format!(
            "The head run {} before it finished, so there is nothing to compare.",
            head.status
        ))
    } else {
        None
    };
    let comparison = match &reason {
        Some(_) => None,
        None => Some(run_data::comparison(&mut tx, access.org_id, &base, &head).await?),
    };
    tx.commit().await?;
    Ok(Json(ComparisonView {
        comparison,
        reason,
        base_run_id: base.id,
        head_run_id: head.id,
    }))
}

/// The run a URL names, inside this project; an embed token pinned to another target sees `404`.
///
/// # Errors
/// `404 not_found` when the run is not this project's.
pub(crate) async fn find_run(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<hyperion_db::models::run::Run> {
    let run = runs::get(conn, access.org_id, id)
        .await?
        .filter(|run| run.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    access.require_target(run.target_id)?;
    Ok(run)
}

/// A run with the three names a screen needs.
pub(crate) async fn view_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    run: hyperion_db::models::run::Run,
) -> ApiResult<RunView> {
    views_for(conn, org_id, project_id, vec![run])
        .await?
        .into_iter()
        .next()
        .ok_or_else(AppError::internal)
}

/// Builds a page of run views with one names query, so the number of queries does not grow with
/// the page size.
pub(crate) async fn views_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    runs: Vec<hyperion_db::models::run::Run>,
) -> ApiResult<Vec<RunView>> {
    let ids: Vec<Uuid> = runs.iter().map(|run| run.id).collect();
    let names: HashMap<Uuid, overview::RunNameRow> =
        overview::run_names(conn, org_id, project_id, &ids)
            .await?
            .into_iter()
            .map(|row| (row.run_id, row))
            .collect();
    Ok(runs
        .into_iter()
        .map(|run| {
            let row = names.get(&run.id);
            RunView::new(
                run,
                RunNames {
                    suite_key: row
                        .and_then(|row| row.suite_key.clone())
                        .unwrap_or_default(),
                    suite_name: row
                        .and_then(|row| row.suite_name.clone())
                        .unwrap_or_default(),
                    target_key: row
                        .and_then(|row| row.target_key.clone())
                        .unwrap_or_default(),
                    target_name: row
                        .and_then(|row| row.target_name.clone())
                        .unwrap_or_default(),
                    target_version: row.and_then(|row| {
                        row.version
                            .map(|version| (version, row.label.clone().unwrap_or_default()))
                    }),
                },
            )
        })
        .collect())
}

/// The suite with inheritance applied, exactly as a run stores it.
async fn resolve_spec(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> ApiResult<SuiteSpec> {
    let value = crate::resources::target_versions::resolve_suite(conn, org_id, suite_id).await?;
    serde_json::from_value(value).map_err(|error| {
        tracing::error!(error = %error, "a resolved suite did not deserialise");
        AppError::internal()
    })
}

/// The required case keys of the whole chain, so a gate cannot pass by dropping one.
async fn required_keys_of(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> ApiResult<std::collections::BTreeSet<String>> {
    let mut chain = suites::ancestors(conn, org_id, suite_id).await?;
    let leaf = suites::get(conn, org_id, suite_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    chain.push(leaf);
    let mut keys = std::collections::BTreeSet::new();
    for suite in chain {
        for case in cases::list(conn, org_id, suite.id, false).await? {
            if case.policy == policy_name(CasePolicy::Required) {
                keys.insert(case.key);
            }
        }
    }
    Ok(keys)
}

const fn policy_name(policy: CasePolicy) -> &'static str {
    match policy {
        CasePolicy::Default => "default",
        CasePolicy::Required => "required",
    }
}

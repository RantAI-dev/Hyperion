//! Production scores: code that runs in the host application posts what its own checks found on a
//! trace, so the trace explorer and the SLOs see them beside the online evaluators' scores.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hyperion_core::ScoreSource;
use hyperion_db::repo::{idempotency, projects, scores};
use serde::{Deserialize, Serialize};

use crate::access::{Need, ProjectAccess};
use crate::crypto::sha256_hex;
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List};
use crate::resources::common::{self, Validation, idempotency_key};
use crate::state::AppState;
use crate::views::run::ScoreView;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/projects/{projectId}/scores", post(create_scores))
}

/// One posted score. `value` is its number in `0.0..=1.0`; `isPassed` defaults to a `0.5`
/// threshold, the same default a code scorer applies.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewScoreRequest {
    trace_id: String,
    #[serde(default)]
    span_id: Option<String>,
    metric: String,
    value: f64,
    #[serde(default)]
    is_passed: Option<bool>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewScoresRequest {
    scores: Vec<NewScoreRequest>,
}

async fn create_scores(
    State(state): State<AppState>,
    access: ProjectAccess,
    headers: HeaderMap,
    JsonBody(request): JsonBody<NewScoresRequest>,
) -> ApiResult<Response> {
    access.require(Need::Ingest)?;
    let mut check = Validation::new();
    if request.scores.is_empty() || request.scores.len() > 100 {
        check.push("/scores", "Use between 1 and 100 scores.");
    }
    for (index, score) in request.scores.iter().enumerate() {
        let base = format!("/scores/{index}");
        if score.trace_id.trim().is_empty() {
            check.push(
                &format!("{base}/traceId"),
                "Name the trace this score is for.",
            );
        }
        if let Some(span_id) = score.span_id.as_deref()
            && span_id.is_empty()
        {
            check.push(&format!("{base}/spanId"), "Use a span id or leave it out.");
        }
        check.name(&format!("{base}/metric"), &score.metric, 200);
        if !(0.0..=1.0).contains(&score.value) || !score.value.is_finite() {
            check.push(&format!("{base}/value"), "Use between 0 and 1.");
        }
        if let Some(reason) = score.reason.as_deref()
            && reason.len() > 4_096
        {
            check.push(&format!("{base}/reason"), "Use at most 4 KiB.");
        }
    }
    check.finish()?;

    let key = idempotency_key(&headers)?;
    // The hash covers every field, so the same key with another body is a conflict.
    let request_hash = sha256_hex(&serde_json::to_vec(&request).unwrap_or_default());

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
            idempotency::Begin::Replay { status, body } => {
                tx.commit().await?;
                let status = StatusCode::from_u16(u16::try_from(status).unwrap_or(200))
                    .unwrap_or(StatusCode::OK);
                return Ok((status, Json(body)).into_response());
            }
            idempotency::Begin::Conflict | idempotency::Begin::InProgress => {
                return Err(AppError::conflict(
                    "This Idempotency-Key was used for another request or is still running.",
                ));
            }
            idempotency::Begin::Reserved => {}
        }
    }

    projects::get(&mut tx, access.org_id, access.project_id)
        .await?
        .ok_or_else(AppError::not_found)?;

    // A trace not ingested yet is stored anyway: spans and scores race, and the score
    // joins its trace when the trace arrives.
    let mut created = Vec::with_capacity(request.scores.len());
    for score in &request.scores {
        let stored = scores::insert(
            &mut tx,
            &scores::NewScore {
                org_id: access.org_id,
                project_id: access.project_id,
                run_id: None,
                trial_id: None,
                trace_id: Some(&score.trace_id),
                session_id: None,
                span_id: score.span_id.as_deref(),
                metric: &score.metric,
                value: score.value,
                is_passed: score.is_passed.unwrap_or(score.value >= 0.5),
                source: ScoreSource::Code,
                reason: score.reason.as_deref(),
                judge_id: None,
                user_id: access.caller.user().map(|user| user.user_id),
                online_evaluator_id: None,
                cost_micro_usd: Some(0),
                assertion: None,
            },
        )
        .await?;
        created.push(ScoreView::from(stored));
    }

    if let Some(key) = key {
        let body = serde_json::to_value(&List {
            data: created.clone(),
            next_cursor: None,
        })
        .map_err(|error| {
            tracing::error!(error = %error, "serialising posted scores failed");
            AppError::internal()
        })?;
        idempotency::complete(
            &mut tx,
            access.org_id,
            Some(access.project_id),
            access.caller.actor_id().as_deref(),
            key,
            201,
            &body,
        )
        .await?;
    }
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "score.created",
        "score",
        None,
        &serde_json::json!({"count": created.len()}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(List {
            data: created,
            next_cursor: None,
        }),
    )
        .into_response())
}

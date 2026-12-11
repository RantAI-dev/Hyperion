//! The CI gate: evaluate a finished run against its suite's thresholds, or an explicit override.
//!
//! `waitSeconds` polls the run row once a second. A client that disconnects drops the handler
//! future, which drops the sleep, so the poll stops with it.

use std::time::Duration;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hyperion_core::{
    ComparisonReport, GateReason, GateReasonCode, GateResult, GateSpec, evaluate_gate,
};
use hyperion_db::models::run::Run;
use hyperion_db::repo::{runs, suites, target_versions};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::JsonBody;
use crate::resources::run_data;
use crate::resources::runs::find_run;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/projects/{projectId}/gate", post(gate))
}

/// The reason a suite with no gate cannot pass, worded so a CI log says what to do.
const NO_GATE: &str = "This suite has no gate. Set one in the suite or pass `gate` in the request.";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GateRequest {
    #[serde(default)]
    run_id: Option<Uuid>,
    #[serde(default)]
    suite_id: Option<Uuid>,
    #[serde(default)]
    target_id: Option<Uuid>,
    #[serde(default)]
    target_version_id: Option<Uuid>,
    #[serde(default)]
    wait_seconds: Option<u32>,
    #[serde(default)]
    gate: Option<GateSpec>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct GateResponse {
    is_passed: bool,
    reasons: Vec<hyperion_core::GateReason>,
    run_id: Uuid,
    comparison: Option<ComparisonReport>,
}

async fn gate(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<GateRequest>,
) -> ApiResult<Json<GateResponse>> {
    access.require(Need::Write)?;
    let wait_seconds = request.wait_seconds.unwrap_or(0);
    // The server kills a request after 30 s; 25 leaves room to answer before that.
    if wait_seconds > 25 {
        return Err(AppError::field("/waitSeconds", "Use at most 25 seconds."));
    }
    let named_run = request.run_id.is_some();
    let suite_form = request.suite_id.is_some() || request.target_id.is_some();
    if named_run && suite_form {
        return Err(AppError::field(
            "/runId",
            "Name either a run or a suite and target, not both.",
        ));
    }

    let run_id = match request.run_id {
        Some(id) => id,
        None => {
            let (Some(suite_id), Some(target_id)) = (request.suite_id, request.target_id) else {
                return Err(AppError::field(
                    "/runId",
                    "Name a run, or a suite and a target.",
                ));
            };
            let mut tx = state.db().tenant(access.org_id).await?;
            let suite = crate::resources::suites::visible_suite(&mut tx, &access, suite_id).await?;
            if suite
                .target_id
                .is_some_and(|attached| attached != target_id)
            {
                return Err(AppError::not_found());
            }
            if let Some(version_id) = request.target_version_id
                && target_versions::get(&mut tx, access.org_id, version_id)
                    .await?
                    .is_none_or(|version| version.target_id != target_id)
            {
                return Err(AppError::not_found());
            }
            let run = runs::latest_for_suite_target(
                &mut tx,
                access.org_id,
                access.project_id,
                suite_id,
                target_id,
                request.target_version_id,
            )
            .await?
            .ok_or_else(AppError::not_found)?;
            tx.commit().await?;
            run.id
        }
    };

    let run = wait_for_run(&state, &access, run_id, wait_seconds).await?;
    if !is_terminal(&run) {
        return Err(
            AppError::new(ErrorCode::RunNotFinished).details(serde_json::json!({"runId": run.id}))
        );
    }
    // The gate reads the run's status and its summary, never a summary alone: a run that failed or
    // was cancelled has none, and a succeeded run that somehow has none cannot pass either. Both
    // answer 200 with a reason, so CI fails cleanly instead of on a 500.
    if run.status.as_str() != "succeeded" {
        return Ok(Json(not_gated(
            run.id,
            format!(
                "The run {} before it finished, so the gate cannot pass.",
                run.status
            ),
        )));
    }
    let Some(summary) = run.summary.as_ref().map(|summary| summary.0.clone()) else {
        return Ok(Json(not_gated(
            run.id,
            "The run finished without a summary, so the gate cannot pass.".to_owned(),
        )));
    };

    let spec = run_data::spec_of(&run)?;
    let outcomes = {
        let mut tx = state.db().tenant(access.org_id).await?;
        let outcomes = run_data::outcomes(&mut tx, access.org_id, &run).await?;
        tx.commit().await?;
        outcomes
    };
    let required = run_data::required_keys(&spec);
    let comparison = match &run.comparison {
        Some(value) => Some(
            serde_json::from_value::<ComparisonReport>(value.clone()).map_err(|error| {
                tracing::error!(run_id = %run.id, error = %error, "stored comparison is not valid");
                AppError::internal()
            })?,
        ),
        None => None,
    };
    let gate_spec = match request.gate {
        Some(gate) => gate,
        None => {
            // An empty object is no gate: the worker stores `null` as the run's gate result for
            // such a suite, so evaluating the default `GateSpec` here would let a suite that never
            // asked to be gated pass CI.
            let stored = stored_gate(&state, &access, &run).await?;
            let Some(configured) = configured_gate(&stored) else {
                return Ok(Json(cannot_pass(
                    run.id,
                    GateReasonCode::NoGate,
                    NO_GATE.to_owned(),
                )));
            };
            serde_json::from_value::<GateSpec>(configured.clone()).map_err(|error| {
                tracing::error!(run_id = %run.id, error = %error, "stored gate is not valid");
                AppError::internal()
            })?
        }
    };
    let result: GateResult = evaluate_gate(
        &gate_spec,
        &summary,
        &outcomes,
        &required,
        comparison.as_ref(),
    );
    Ok(Json(GateResponse {
        is_passed: result.is_passed,
        reasons: result.reasons,
        run_id: run.id,
        comparison,
    }))
}

/// A gate that cannot pass, with one reason naming why.
fn not_gated(run_id: Uuid, message: String) -> GateResponse {
    cannot_pass(run_id, GateReasonCode::RunNotSuccessful, message)
}

/// A gate that cannot pass, with the reason code that explains which precondition failed.
fn cannot_pass(run_id: Uuid, code: GateReasonCode, message: String) -> GateResponse {
    GateResponse {
        is_passed: false,
        reasons: vec![GateReason { code, message }],
        run_id,
        comparison: None,
    }
}

/// The suite's configured gate, or `None` when it never set one: an absent, `null` or empty object
/// gate is not a set of thresholds to evaluate.
fn configured_gate(gate: &Value) -> Option<&Value> {
    gate.as_object()
        .filter(|object| !object.is_empty())
        .map(|_| gate)
}

/// The suite's stored gate; `{}` when it never set one.
async fn stored_gate(
    state: &AppState,
    access: &ProjectAccess,
    run: &Run,
) -> ApiResult<serde_json::Value> {
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = suites::get(&mut tx, access.org_id, run.suite_id)
        .await?
        .ok_or_else(AppError::internal)?;
    tx.commit().await?;
    Ok(suite.gate)
}

/// The run once it has finished, or the last state seen when the wait ran out.
async fn wait_for_run(
    state: &AppState,
    access: &ProjectAccess,
    run_id: Uuid,
    wait_seconds: u32,
) -> ApiResult<Run> {
    let mut waited = 0_u32;
    loop {
        let run = {
            let mut tx = state.db().tenant(access.org_id).await?;
            let run = find_run(&mut tx, access, run_id).await?;
            tx.commit().await?;
            run
        };
        if is_terminal(&run) || waited >= wait_seconds {
            return Ok(run);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        waited += 1;
    }
}

fn is_terminal(run: &Run) -> bool {
    matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
}

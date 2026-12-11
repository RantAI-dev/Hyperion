//! Reading a stored run back into the shapes `hyperion_eval` and `hyperion_core` work with.
//!
//! The worker stores trials, a summary, a comparison and the gate result, not the per-case
//! outcomes. Reports, comparisons and the gate therefore rebuild the outcomes from the trials and
//! the suite the run was queued with, and compare against the stored summary.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use hyperion_core::{
    CaseOutcome, CasePolicy, ComparisonReport, GateResult, RunStatus, RunSummary, Score,
    ScoreSource, SuiteSpec, TrialResult, case_outcome, compare,
};
use hyperion_db::models::run::{Run, ScoreRecord, Trial};
use hyperion_db::repo::{scores, trials};
use hyperion_eval::RunReport;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::{ApiResult, AppError};

/// The suite with inheritance already applied, as the run stored it.
///
/// # Errors
/// `500 internal` when the stored suite is not a suite.
pub fn spec_of(run: &Run) -> ApiResult<SuiteSpec> {
    serde_json::from_value(run.resolved_suite.clone()).map_err(|error| {
        tracing::error!(run_id = %run.id, error = %error, "stored suite is not a suite spec");
        AppError::internal()
    })
}

/// The run's stored summary, when it has one.
///
/// # Errors
/// `500 internal` when the run has no summary (an unfinished run reached a comparison).
pub fn summary_of(run: &Run) -> ApiResult<RunSummary> {
    run.summary
        .as_ref()
        .map(|summary| summary.0.clone())
        .ok_or_else(|| {
            tracing::error!(run_id = %run.id, "a finished run has no summary");
            AppError::internal()
        })
}

/// The run's status as `hyperion_core` names it.
#[must_use]
pub fn status_of(run: &Run) -> RunStatus {
    match run.status.as_str() {
        "queued" => RunStatus::Queued,
        "running" => RunStatus::Running,
        "succeeded" => RunStatus::Succeeded,
        "cancelled" => RunStatus::Cancelled,
        _ => RunStatus::Failed,
    }
}

/// Every trial of the run with its scores, ordered by case key and index.
///
/// # Errors
/// A database failure.
pub async fn trial_results(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> ApiResult<Vec<TrialResult>> {
    let rows = trials::list(conn, org_id, run_id).await?;
    let scores = scores::list_for_run(conn, org_id, run_id).await?;
    Ok(rows
        .into_iter()
        .map(|trial| {
            let own: Vec<Score> = scores
                .iter()
                .filter(|score| score.trial_id == Some(trial.id))
                .map(score_of)
                .collect();
            trial_result(trial, own)
        })
        .collect())
}

fn trial_result(trial: Trial, scores: Vec<Score>) -> TrialResult {
    TrialResult {
        case_key: trial.case_key,
        index: u32::try_from(trial.index).unwrap_or(0),
        output: trial.output.map(|output| output.0),
        scores,
        is_passed: trial.is_passed,
        error: trial.error,
        judge_cost_micro_usd: trial.judge_cost_micro_usd.map(hyperion_core::MicroUsd),
    }
}

fn score_of(score: &ScoreRecord) -> Score {
    Score {
        metric: score.metric.clone(),
        value: score.value,
        is_passed: score.is_passed,
        source: match score.source.as_str() {
            "judge" => ScoreSource::Judge,
            "human" => ScoreSource::Human,
            "feedback" => ScoreSource::Feedback,
            "code" => ScoreSource::Code,
            _ => ScoreSource::Rule,
        },
        reason: score.reason.clone(),
        cost_micro_usd: score.cost_micro_usd.map(hyperion_core::MicroUsd),
        assertion: score.assertion.clone().unwrap_or(serde_json::Value::Null),
    }
}

/// The per-case outcomes a report or gate needs, rebuilt from the trials.
///
/// # Errors
/// A database failure, or a stored suite that is not a suite.
pub async fn outcomes(
    conn: &mut PgConnection,
    org_id: Uuid,
    run: &Run,
) -> ApiResult<Vec<CaseOutcome>> {
    let spec = spec_of(run)?;
    let results = trial_results(conn, org_id, run.id).await?;
    Ok(outcomes_for(&spec, &results))
}

fn outcomes_for(spec: &SuiteSpec, results: &[TrialResult]) -> Vec<CaseOutcome> {
    spec.cases
        .iter()
        .map(|case| {
            let own: Vec<TrialResult> = results
                .iter()
                .filter(|trial| trial.case_key == case.key)
                .cloned()
                .collect();
            case_outcome(
                &case.key,
                &own,
                spec.defaults.case_pass_rate,
                case.policy == CasePolicy::Required,
            )
        })
        .collect()
}

/// The keys an explicit gate must hold onto: the suite's required cases.
#[must_use]
pub fn required_keys(spec: &SuiteSpec) -> BTreeSet<String> {
    spec.cases
        .iter()
        .filter(|case| case.policy == CasePolicy::Required)
        .map(|case| case.key.clone())
        .collect()
}

/// The comparison of two finished runs, computed by `hyperion_core` from both runs' trials.
///
/// # Errors
/// A database failure, or a stored suite or summary that is not valid.
pub async fn comparison(
    conn: &mut PgConnection,
    org_id: Uuid,
    base: &Run,
    head: &Run,
) -> ApiResult<ComparisonReport> {
    let base_outcomes = outcomes(conn, org_id, base).await?;
    let head_outcomes = outcomes(conn, org_id, head).await?;
    let base_summary = summary_of(base)?;
    let head_summary = summary_of(head)?;
    Ok(compare(
        &base_summary,
        &base_outcomes,
        &head_summary,
        &head_outcomes,
    ))
}

/// Everything `hyperion_eval::report` renders, from the stored run. A failed or cancelled run
/// stopped before it was summarized, so its summary is absent and the report says so.
///
/// # Errors
/// A database failure, or a stored suite, comparison or gate that is not valid.
pub async fn report(conn: &mut PgConnection, org_id: Uuid, run: &Run) -> ApiResult<RunReport> {
    let spec = spec_of(run)?;
    let results = trial_results(conn, org_id, run.id).await?;
    let outcomes = outcomes_for(&spec, &results);
    let summary = run.summary.as_ref().map(|summary| summary.0.clone());
    let comparison = match &run.comparison {
        Some(value) => Some(
            serde_json::from_value::<ComparisonReport>(value.clone()).map_err(|error| {
                tracing::error!(run_id = %run.id, error = %error, "stored comparison is not valid");
                AppError::internal()
            })?,
        ),
        None => None,
    };
    let gate = match &run.gate_result {
        Some(value) => Some(
            serde_json::from_value::<GateResult>(value.clone()).map_err(|error| {
                tracing::error!(run_id = %run.id, error = %error, "stored gate result is not valid");
                AppError::internal()
            })?,
        ),
        None => None,
    };
    let error = run.error.as_ref().and_then(|value| {
        value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    });
    let started_at: DateTime<Utc> = run.started_at.unwrap_or(run.created_at);
    let finished_at: DateTime<Utc> = run.finished_at.unwrap_or(run.created_at);
    Ok(RunReport {
        suite_key: spec.key.clone(),
        status: status_of(run),
        trials: results,
        outcomes,
        summary,
        comparison,
        gate,
        started_at,
        finished_at,
        error,
        skipped_required: Vec::new(),
    })
}

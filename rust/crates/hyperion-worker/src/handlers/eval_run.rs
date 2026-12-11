//! `eval_run`: run a queued run's suite against its target, persisting trials as they finish.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hyperion_core::{
    Assertion, CasePolicy, GateSpec, RunStatus, Score, ScoreSource, SuiteSpec, TrialResult,
    resolve, summarize,
};
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::run::{Run, ScoreRecord, Trial};
use hyperion_db::repo::{jobs, judges, runs, scores, suites, trials};
use hyperion_eval::{RunPlan, RunReport, Runner, finish};
use hyperion_providers::HttpCodeScorer;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::JobError;
use crate::observer::DbObserver;
use crate::payloads;
use crate::secrets::Resolver;
use crate::worker::Worker;

/// The message the registry gives each code a failed run stores.
fn registry_message(code: &str) -> &'static str {
    match code {
        "budget_exceeded" => "The run would exceed its budget. Raise the budget or reduce trials.",
        _ => "Something went wrong on our side.",
    }
}

pub(crate) fn error_value(code: &str) -> Value {
    json!({ "code": code, "message": registry_message(code) })
}

fn status_from_str(status: &str) -> RunStatus {
    match status {
        "queued" => RunStatus::Queued,
        "running" => RunStatus::Running,
        "succeeded" => RunStatus::Succeeded,
        "cancelled" => RunStatus::Cancelled,
        _ => RunStatus::Failed,
    }
}

fn is_terminal(run: &Run) -> bool {
    matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
}

/// The suite the run was queued with, or the stored suite resolved through inheritance when the
/// queued copy is unusable.
async fn suite_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    run: &Run,
) -> Result<SuiteSpec, JobError> {
    if let Ok(spec) = serde_json::from_value::<SuiteSpec>(run.resolved_suite.clone())
        && !spec.key.is_empty()
    {
        return Ok(spec);
    }
    let leaf = suites::to_spec(&mut *conn, org_id, run.suite_id)
        .await
        .map_err(JobError::from)?;
    let mut chain = Vec::new();
    for ancestor in suites::ancestors(&mut *conn, org_id, run.suite_id)
        .await
        .map_err(JobError::from)?
    {
        chain.push(
            suites::to_spec(&mut *conn, org_id, ancestor.id)
                .await
                .map_err(JobError::from)?,
        );
    }
    chain.push(leaf);
    let resolved = resolve(&chain)
        .map_err(|error| JobError::broken(format!("the suite cannot be resolved: {error}")))?;
    Ok(resolved.spec)
}

fn required_keys(suite: &SuiteSpec) -> BTreeSet<String> {
    suite
        .cases
        .iter()
        .filter(|case| case.policy == CasePolicy::Required)
        .map(|case| case.key.clone())
        .collect()
}

/// Rebuilds a finished run from its stored trials and scores, as a report, without running it
/// again: a retried scan whose run already finished reads its result back instead of re-attacking.
pub(super) async fn stored_report(
    conn: &mut PgConnection,
    org_id: Uuid,
    run: &Run,
) -> Result<RunReport, JobError> {
    let suite = suite_for(&mut *conn, org_id, run).await?;
    let plan = RunPlan {
        suite,
        required_case_keys: BTreeSet::new(),
        trials: None,
        budget_micro_usd: None,
        concurrency: None,
    };
    let rows = trials::list(&mut *conn, org_id, run.id)
        .await
        .map_err(JobError::from)?;
    let all_scores = scores::list_for_run(&mut *conn, org_id, run.id)
        .await
        .map_err(JobError::from)?;
    let mut by_trial: BTreeMap<Uuid, Vec<ScoreRecord>> = BTreeMap::new();
    for score in all_scores {
        if let Some(trial_id) = score.trial_id {
            by_trial.entry(trial_id).or_default().push(score);
        }
    }
    let trials: Vec<TrialResult> = rows
        .iter()
        .map(|trial| trial_result(trial, by_trial.remove(&trial.id).unwrap_or_default()))
        .collect();
    let mut report = RunReport {
        suite_key: plan.suite.key.clone(),
        status: status_from_str(&run.status),
        trials,
        outcomes: Vec::new(),
        summary: Some(summarize(&[], &[])),
        comparison: None,
        gate: None,
        started_at: run.started_at.unwrap_or(run.created_at),
        finished_at: run.finished_at.unwrap_or(run.updated_at),
        error: None,
        skipped_required: Vec::new(),
    };
    finish(&mut report, &plan, None, None);
    Ok(report)
}

/// Rebuilds the baseline run from its stored trials and scores so [`finish`] can compare.
async fn baseline_report(
    conn: &mut PgConnection,
    org_id: Uuid,
    baseline: &Run,
) -> Result<Option<RunReport>, JobError> {
    if baseline.summary.is_none() {
        return Ok(None);
    }
    stored_report(conn, org_id, baseline).await.map(Some)
}

fn trial_result(trial: &Trial, scores: Vec<ScoreRecord>) -> TrialResult {
    TrialResult {
        case_key: trial.case_key.clone(),
        index: u32::try_from(trial.index).unwrap_or_default(),
        output: trial.output.as_ref().map(|output| output.0.clone()),
        scores: scores
            .into_iter()
            .map(|score| Score {
                metric: score.metric,
                value: score.value,
                is_passed: score.is_passed,
                source: score_source(&score.source),
                reason: score.reason,
                cost_micro_usd: score.cost_micro_usd.map(hyperion_core::MicroUsd),
                assertion: score.assertion.unwrap_or(serde_json::Value::Null),
            })
            .collect(),
        is_passed: trial.is_passed,
        error: trial.error.clone(),
        judge_cost_micro_usd: trial.judge_cost_micro_usd.map(hyperion_core::MicroUsd),
    }
}

fn score_source(source: &str) -> ScoreSource {
    match source {
        "judge" => ScoreSource::Judge,
        "human" => ScoreSource::Human,
        "feedback" => ScoreSource::Feedback,
        "code" => ScoreSource::Code,
        _ => ScoreSource::Rule,
    }
}

/// The suite's gate, or `None` when the owner configured none. An empty object is no gate: it
/// must not be evaluated as a passing `GateSpec`, which would store "Gate passed" for a suite that
/// never asked to be gated.
fn gate_spec(gate: &Value) -> Result<Option<GateSpec>, JobError> {
    let is_configured = gate.as_object().is_some_and(|object| !object.is_empty());
    if !is_configured {
        return Ok(None);
    }
    serde_json::from_value(gate.clone())
        .map(Some)
        .map_err(|error| JobError::broken(format!("the suite gate is not valid: {error}")))
}

/// Marks the run failed before its handler gives up, so it never stays `running` forever.
async fn fail_run(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
    code: &str,
) -> Result<(), JobError> {
    runs::finish(
        &mut *conn,
        org_id,
        run_id,
        RunStatus::Failed,
        None,
        None,
        None,
        Some(&error_value(code)),
    )
    .await
    .map_err(JobError::from)?;
    Ok(())
}

/// Marks the run failed in a short transaction, then hands the original error back.
async fn fail_with(worker: &Worker, org_id: Uuid, run_id: Uuid, error: JobError) -> JobError {
    // Another worker owns the job now: this attempt must not mark the run failed under it.
    if error.retryable || error.lease_lost {
        return error;
    }
    if let Ok(mut tx) = worker.db.tenant(org_id).await
        && fail_run(&mut tx, org_id, run_id, "internal").await.is_ok()
    {
        let _ = tx.commit().await;
    }
    error
}

fn event_data(run: &Run, report: &RunReport) -> Value {
    json!({
        "runId": run.id,
        "suiteId": run.suite_id,
        "suiteKey": report.suite_key,
        "targetId": run.target_id,
        "targetVersionId": run.target_version_id,
        "status": report.status.as_str(),
        "summary": report.summary,
        "gateResult": report.gate,
        "comparison": report.comparison,
    })
}

/// Handles one `eval_run` job.
///
/// # Errors
/// A permanent error when the run or its configuration cannot be used; a transient one when the
/// observer could not write and another attempt may succeed.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::eval_run(&job.payload)?;
    let org_id = job.org_id;

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let run = runs::get(&mut tx, org_id, payload.run_id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    tx.commit().await.map_err(JobError::from)?;
    if is_terminal(&run) {
        return Ok(());
    }
    execute(worker, job, &run).await.map(|_report| ())
}

/// Runs one stored run against its target, whatever queued it: `eval_run`, or a red-team scan.
/// Persists the trials, the summary, the gate and the comparison, and emits `run.completed`.
/// The caller checks that the run has not finished already.
///
/// # Errors
/// A permanent error when the run or its configuration cannot be used; a transient one when the
/// observer could not write and another attempt may succeed.
pub(super) async fn execute(
    worker: &Worker,
    job: &ClaimedJob,
    run: &Run,
) -> Result<RunReport, JobError> {
    let org_id = job.org_id;

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let suite_row = suites::get(&mut tx, org_id, run.suite_id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    let suite = match suite_for(&mut tx, org_id, run).await {
        Ok(suite) => suite,
        Err(error) => {
            drop(tx);
            return Err(fail_with(worker, org_id, run.id, error).await);
        }
    };
    let gate = match gate_spec(&suite_row.gate) {
        Ok(gate) => gate,
        Err(error) => {
            drop(tx);
            return Err(fail_with(worker, org_id, run.id, error).await);
        }
    };
    let target_spec =
        match crate::targets::load(&mut tx, org_id, run.target_id, run.target_version_id).await {
            Ok(spec) => spec,
            Err(error) => {
                drop(tx);
                return Err(fail_with(worker, org_id, run.id, error).await);
            }
        };
    let secrets = match load_secrets(worker, &mut tx, org_id, run.project_id).await {
        Ok(secrets) => secrets,
        Err(error) => {
            drop(tx);
            return Err(fail_with(worker, org_id, run.id, error).await);
        }
    };
    let judge_row = judges::default_for_project(&mut tx, org_id, run.project_id)
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;

    // One read per run: every trial of a run is priced by the same table.
    let prices = worker.prices().await?;
    let target = match crate::targets::build(
        &target_spec,
        &secrets,
        worker.client.clone(),
        worker.config.egress.clone(),
        Arc::clone(&prices),
    ) {
        Ok(target) => target,
        Err(error) => {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            fail_run(&mut tx, org_id, run.id, "internal").await?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error);
        }
    };
    let (judge, simulator) = match &judge_row {
        Some(row) => match crate::judges::build_pair_with_client(
            row,
            &secrets,
            worker.client.clone(),
            worker.config.egress.clone(),
            Arc::clone(&prices),
        ) {
            Ok(pair) => pair,
            Err(error) => {
                let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
                fail_run(&mut tx, org_id, run.id, "internal").await?;
                tx.commit().await.map_err(JobError::from)?;
                return Err(error);
            }
        },
        None => (None, None),
    };
    // Only an HTTP scorer runs here: a script assertion smuggled past the API is refused as a
    // trial error by the runner, because no scorer in this list supports it.
    let assertions: Vec<Assertion> = suite
        .defaults
        .assert
        .iter()
        .chain(suite.cases.iter().flat_map(|case| case.assert.iter()))
        .cloned()
        .collect();
    let code_scorer = match HttpCodeScorer::new(
        worker.client.clone(),
        worker.config.egress.clone(),
        &secrets,
        &assertions,
    ) {
        Ok(scorer) => Arc::new(scorer),
        Err(error) => {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            fail_run(&mut tx, org_id, run.id, "internal").await?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error.into());
        }
    };

    let plan = RunPlan {
        suite,
        required_case_keys: BTreeSet::new(),
        trials: run
            .trials_per_case
            .and_then(|trials| u32::try_from(trials).ok()),
        budget_micro_usd: run.budget_micro_usd,
        concurrency: None,
    };
    let plan = RunPlan {
        required_case_keys: required_keys(&plan.suite),
        ..plan
    };
    let total = i32::try_from(plan.total_trials()).unwrap_or(i32::MAX);
    {
        let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
        runs::set_running(&mut tx, org_id, run.id)
            .await
            .map_err(JobError::from)?;
        runs::set_progress(&mut tx, org_id, run.id, 0, total)
            .await
            .map_err(JobError::from)?;
        tx.commit().await.map_err(JobError::from)?;
    }

    let cancelled = Arc::new(AtomicBool::new(false));
    let observer = DbObserver::new(
        worker.db.clone(),
        org_id,
        run.project_id,
        run.id,
        judge_row.as_ref().map(|row| row.id),
        Arc::clone(&cancelled),
    );
    let watcher = observer.watch_cancellation();
    let runner = match simulator {
        Some(simulator) => Runner::new(target, judge, Arc::clone(&prices))
            .with_code_scorers(vec![code_scorer])
            .with_simulator(simulator),
        None => {
            Runner::new(target, judge, Arc::clone(&prices)).with_code_scorers(vec![code_scorer])
        }
    };
    let result = runner.run(&plan, &observer).await;
    watcher.abort();
    let mut report = match result {
        Ok(report) => report,
        Err(error) => {
            let retryable = matches!(error, hyperion_eval::EvalError::Observer(_));
            if !retryable {
                let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
                fail_run(&mut tx, org_id, run.id, "internal").await?;
                tx.commit().await.map_err(JobError::from)?;
            }
            return Err(JobError::from(error));
        }
    };

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    // The queue may have requeued this job as stale while the runner was working, and another
    // worker may own the run now: this worker's result must not land on top of it.
    check_lease(&mut tx, job, worker).await?;
    let baseline = match run.baseline_run_id {
        Some(id) => runs::get(&mut tx, org_id, id)
            .await
            .map_err(JobError::from)?,
        None => runs::baseline_for(&mut tx, org_id, run.id)
            .await
            .map_err(JobError::from)?,
    };
    let baseline_report = match &baseline {
        Some(base) => baseline_report(&mut tx, org_id, base).await?,
        None => None,
    };
    finish(&mut report, &plan, baseline_report.as_ref(), gate.as_ref());

    let error = report.error.as_deref().map(error_value);
    let gate_value = report
        .gate
        .as_ref()
        .map(|gate| serde_json::to_value(gate).unwrap_or_default());
    let comparison = report
        .comparison
        .as_ref()
        .map(|comparison| serde_json::to_value(comparison).unwrap_or_default());
    runs::finish(
        &mut tx,
        org_id,
        run.id,
        report.status,
        report.summary.as_ref(),
        gate_value.as_ref(),
        comparison.as_ref(),
        error.as_ref(),
    )
    .await
    .map_err(JobError::from)?;

    let completed = event_data(run, &report);
    crate::events::emit(
        &mut tx,
        org_id,
        Some(run.project_id),
        "run.completed",
        &completed,
    )
    .await?;
    if regressed(&report, baseline.as_ref()) {
        crate::events::emit(
            &mut tx,
            org_id,
            Some(run.project_id),
            "run.regressed",
            &completed,
        )
        .await?;
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok(report)
}

/// Fails with a lease-lost outcome when the queue no longer has this worker on the job.
pub(super) async fn check_lease(
    conn: &mut PgConnection,
    job: &ClaimedJob,
    worker: &Worker,
) -> Result<(), JobError> {
    if jobs::holds_lease(&mut *conn, job.id, &worker.config.worker_id)
        .await
        .map_err(JobError::from)?
    {
        return Ok(());
    }
    Err(JobError::lease_lost())
}

fn regressed(report: &RunReport, baseline: Option<&Run>) -> bool {
    let Some(result) = report.gate.as_ref() else {
        return false;
    };
    if result.is_passed {
        return false;
    }
    let Some(baseline) = baseline else {
        return false;
    };
    baseline
        .gate_result
        .as_ref()
        .and_then(|value| value.get("isPassed"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

async fn load_secrets(
    worker: &Worker,
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Resolver, JobError> {
    secrets_for(worker, conn, org_id, project_id).await
}

/// Decrypts the project's secrets once for a handler.
pub(super) async fn secrets_for(
    worker: &Worker,
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Resolver, JobError> {
    let cipher = worker.cipher().ok();
    crate::secrets::load(&mut *conn, cipher.as_ref(), org_id, project_id).await
}

/// A scan pins no version, so it uses the target's latest published one.
pub(super) async fn target_for_scan(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
) -> Result<crate::targets::TargetSpec, JobError> {
    let version = hyperion_db::repo::target_versions::latest(&mut *conn, org_id, target_id)
        .await
        .map_err(JobError::from)?;
    crate::targets::load(
        &mut *conn,
        org_id,
        target_id,
        version.map(|version| version.id),
    )
    .await
}

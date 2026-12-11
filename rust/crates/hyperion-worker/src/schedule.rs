//! The scheduled work a worker does beside its queue: stale-job requeue every minute, SLO
//! evaluation every minute, trace retention hourly.
//!
//! Every step is safe with many workers: requeue is a single guarded statement, each SLO takes a
//! transaction-scoped advisory lock, and retention deletes in batches a row at a time.
use std::future::Future;
use std::time::Duration;

use chrono::{SecondsFormat, TimeDelta, Utc};
use hyperion_db::Db;
use hyperion_db::models::export::TraceExportDestination;
use hyperion_db::models::monitor::Slo;
use hyperion_db::repo::{
    jobs, monitors, online_evaluators, online_session_evals, orgs, projects, trace_exports, traces,
};
use serde_json::json;
use uuid::Uuid;

use crate::config::WorkerConfig;
use crate::error::JobError;
use crate::events;
use crate::give_up;

/// How old a last evaluation may be before the ticker evaluates an SLO again.
const SLO_DUE_SECONDS: i32 = 30;
/// Rows deleted per statement by the retention sweep.
const RETENTION_BATCH: i64 = 5_000;
/// Sessions one project may queue in one tick; a backlog drains over several ticks.
pub const DUE_SESSION_BATCH: i64 = 500;

/// The ticker, until `shutdown` resolves.
pub async fn run_ticker(
    db: Db,
    config: WorkerConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let mut minute = tokio::time::interval(Duration::from_secs(60));
    let mut hour = tokio::time::interval(Duration::from_secs(3_600));
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            _ = minute.tick() => {
                if let Err(error) = requeue_and_evaluate(&db, &config).await {
                    tracing::warn!(error = %error, "scheduled monitor tick failed");
                }
                if let Err(error) = enqueue_due_trace_exports(&db).await {
                    tracing::warn!(error = %error, "trace export scheduling failed");
                }
            }
            _ = hour.tick() => {
                if let Err(error) = retention(&db, &config).await {
                    tracing::warn!(error = %error, "retention sweep failed");
                }
            }
        }
    }
}

/// Requeues stale jobs and evaluates every enabled SLO that is due. Returns how many SLOs were
/// evaluated.
///
/// A job the requeue gives up on no longer has a handler, so what it was working on is closed here,
/// with the same give-up hook the job loop uses. Its own transaction already committed, so each
/// close is a transaction of its own.
///
/// # Errors
/// A driver error from the queue or the monitor tables.
pub async fn requeue_and_evaluate(db: &Db, config: &WorkerConfig) -> Result<usize, JobError> {
    for job in jobs::requeue_stale(db, config.stale_seconds).await? {
        if let Err(error) = give_up::on_give_up_alone(db, &job, "job_stale").await {
            tracing::error!(job_id = %job.id, kind = %job.kind, error = %error, "could not close a job the requeue gave up on");
        }
    }
    if let Err(error) = enqueue_due_sessions(db, DUE_SESSION_BATCH).await {
        // A session that cannot be queued this minute is still due next minute; the monitor tick
        // below must not be held back by it.
        tracing::warn!(error = %error, "could not queue due sessions");
    }
    evaluate_slos(db, config).await
}

/// Queues one `online_eval` job for every session a session evaluator is due on, at most `cap` per
/// project. The dedupe key keeps a session that is still queued or running from being queued twice.
/// One project that cannot be read is logged and skipped, so it cannot starve the others.
///
/// # Errors
/// A driver error from the evaluator list or the job queue of the last project it tried.
pub async fn enqueue_due_sessions(db: &Db, cap: i64) -> Result<usize, JobError> {
    let mut system = db.system().await?;
    let project_list = online_evaluators::projects_with_session_evaluators(&mut system).await?;
    system.commit().await?;

    let mut queued = 0;
    for (org_id, project_id) in project_list {
        match enqueue_project(db, org_id, project_id, cap).await {
            Ok(count) => queued += count,
            Err(error) => {
                tracing::warn!(
                    project_id = %project_id,
                    error = %error,
                    "could not queue due sessions for project"
                );
            }
        }
    }
    Ok(queued)
}

async fn enqueue_project(
    db: &Db,
    org_id: Uuid,
    project_id: Uuid,
    cap: i64,
) -> Result<usize, JobError> {
    let mut tx = db.tenant(org_id).await?;
    let sessions = online_session_evals::due_sessions(&mut tx, org_id, project_id, cap).await?;
    tx.commit().await?;

    let mut queued = 0;
    for session_id in &sessions {
        match enqueue_one(db, org_id, project_id, session_id).await {
            Ok(true) => queued += 1,
            Ok(false) => {}
            Err(error) => {
                // One session that cannot be queued must not roll back the project's batch or
                // starve the sessions after it.
                tracing::warn!(
                    project_id = %project_id,
                    session_id = %session_id,
                    error = %error,
                    "could not queue a due session"
                );
            }
        }
    }
    Ok(queued)
}

/// One session in its own transaction, so a failure there leaves the other sessions untouched.
/// True means a new job row was inserted; a deduplicated active job is false.
async fn enqueue_one(
    db: &Db,
    org_id: Uuid,
    project_id: Uuid,
    session_id: &str,
) -> Result<bool, JobError> {
    let mut tx = db.tenant(org_id).await?;
    let dedupe = format!("online_eval:session:{project_id}:{session_id}");
    let (_, inserted) = jobs::enqueue_counted(
        &mut tx,
        &jobs::NewJob {
            org_id,
            project_id: Some(project_id),
            kind: "online_eval",
            payload: &json!({"sessionId": session_id}),
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(inserted)
}

/// Evaluates every enabled SLO whose last evaluation is older than the due interval.
///
/// # Errors
/// A driver error from the table that lists the projects.
pub async fn evaluate_slos(db: &Db, _config: &WorkerConfig) -> Result<usize, JobError> {
    let mut system = db.system().await?;
    let project_list = traces::projects_with_slos(&mut system).await?;
    system.commit().await?;

    let mut evaluated = 0;
    for (org_id, project_id) in project_list {
        let due = {
            let mut tx = db.tenant(org_id).await?;
            let due = monitors::due_slos(&mut tx, org_id, project_id, SLO_DUE_SECONDS).await?;
            tx.commit().await?;
            due
        };
        for slo in due {
            // One SLO that cannot be read or written must not stop the others: its transaction
            // rolls back, nothing is recorded for it, and the next tick tries it again.
            match evaluate_one(db, org_id, project_id, &slo).await {
                Ok(true) => evaluated += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(slo_id = %slo.id, error = %error, "could not evaluate an SLO");
                }
            }
        }
    }
    Ok(evaluated)
}

/// One SLO in its own transaction, under its advisory lock. False means another worker holds it.
async fn evaluate_one(
    db: &Db,
    org_id: uuid::Uuid,
    project_id: uuid::Uuid,
    slo: &Slo,
) -> Result<bool, JobError> {
    let mut tx = db.tenant(org_id).await?;
    if !monitors::try_lock(&mut tx, slo.id).await? {
        tx.commit().await?;
        return Ok(false);
    }
    let indicator = traces::indicator(
        &mut tx,
        org_id,
        project_id,
        slo.target_id,
        slo.window_minutes,
        &slo.indicator,
    )
    .await?;
    let value = indicator.value;
    let state = state_for(&slo.comparator, slo.objective, value);
    monitors::set_state(&mut tx, org_id, slo.id, state, value, indicator.is_partial).await?;
    match state {
        "breached" => {
            if let Some(alert) = monitors::open_alert(
                &mut tx,
                org_id,
                project_id,
                slo.id,
                value,
                indicator.is_partial,
            )
            .await?
            {
                events::emit(
                    &mut tx,
                    org_id,
                    Some(project_id),
                    "slo.breached",
                    &slo_event(slo, value, indicator.is_partial, alert.id),
                )
                .await?;
            }
        }
        "ok" => {
            if let Some(alert) = monitors::resolve_open_alert(&mut tx, org_id, slo.id).await? {
                events::emit(
                    &mut tx,
                    org_id,
                    Some(project_id),
                    "slo.recovered",
                    &slo_event(slo, value, indicator.is_partial, alert.id),
                )
                .await?;
            }
        }
        _ => {}
    }
    tx.commit().await?;
    Ok(true)
}

fn state_for(comparator: &str, objective: f64, value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no_data";
    };
    let breached = match comparator {
        "lte" => value > objective,
        _ => value < objective,
    };
    if breached { "breached" } else { "ok" }
}

fn slo_event(
    slo: &Slo,
    value: Option<f64>,
    is_value_partial: bool,
    alert_id: uuid::Uuid,
) -> serde_json::Value {
    json!({
        "sloId": slo.id,
        "alertId": alert_id,
        "name": slo.name,
        "indicator": slo.indicator,
        "comparator": slo.comparator,
        "objective": slo.objective,
        "value": value,
        "isValuePartial": is_value_partial,
        "windowMinutes": slo.window_minutes,
    })
}

/// Queues one `trace_export` job for every destination whose next window has fully elapsed.
///
/// There is one fixed dedupe key per destination, so a slow window is not queued again and two
/// workers ticking together do not enqueue two windows for the same destination. The next window is
/// queued after the previous one commits its watermark, which is what makes a backlog catch up in
/// order rather than race.
///
/// # Errors
/// A driver error from the projects lookup; a per-project failure is logged and skipped.
pub async fn enqueue_due_trace_exports(db: &Db) -> Result<usize, JobError> {
    let mut system = db.system().await?;
    let project_list = trace_exports::projects_with_destinations(&mut system).await?;
    system.commit().await?;

    let mut queued = 0;
    for (org_id, project_id) in project_list {
        match enqueue_exports_for_project(db, org_id, project_id).await {
            Ok(count) => queued += count,
            Err(error) => {
                tracing::warn!(
                    project_id = %project_id,
                    error = %error,
                    "could not queue due trace exports for project"
                );
            }
        }
    }
    Ok(queued)
}

async fn enqueue_exports_for_project(
    db: &Db,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<usize, JobError> {
    let destinations = {
        let mut tx = db.tenant(org_id).await?;
        let destinations = trace_exports::enabled(&mut tx, org_id, project_id).await?;
        tx.commit().await?;
        destinations
    };
    let now = Utc::now();
    let mut queued = 0;
    for destination in destinations {
        let Some((start, end)) = due_window(&destination, now) else {
            continue;
        };
        match enqueue_window(db, org_id, project_id, &destination, start, end).await {
            Ok(true) => queued += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(
                    destination_id = %destination.id,
                    error = %error,
                    "could not queue a trace export window"
                );
            }
        }
    }
    Ok(queued)
}

async fn enqueue_window(
    db: &Db,
    org_id: Uuid,
    project_id: Uuid,
    destination: &TraceExportDestination,
    start: chrono::DateTime<Utc>,
    end: chrono::DateTime<Utc>,
) -> Result<bool, JobError> {
    let dedupe = format!("trace_export:{}", destination.id);
    // Microseconds: the stored precision of `timestamptz`. The worker compares the parsed start
    // with `watermark` in SQL, so a rounded value would not match.
    let payload = json!({
        "destinationId": destination.id,
        "windowStart": start.to_rfc3339_opts(SecondsFormat::Micros, true),
        "windowEnd": end.to_rfc3339_opts(SecondsFormat::Micros, true),
    });
    let mut tx = db.tenant(org_id).await?;
    let (_, inserted) = jobs::enqueue_counted(
        &mut tx,
        &jobs::NewJob {
            org_id,
            project_id: Some(project_id),
            kind: "trace_export",
            payload: &payload,
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(inserted)
}

/// The window that is due now: `[watermark, watermark + one interval)`, once that interval has
/// fully elapsed. A destination whose schedule changed keeps its watermark, so the next window uses
/// the new length without a gap.
fn due_window(
    destination: &TraceExportDestination,
    now: chrono::DateTime<Utc>,
) -> Option<(chrono::DateTime<Utc>, chrono::DateTime<Utc>)> {
    let hours = if destination.schedule == "daily" {
        24
    } else {
        1
    };
    let end = destination
        .watermark
        .checked_add_signed(TimeDelta::try_hours(hours)?)?;
    (now >= end).then_some((destination.watermark, end))
}

/// Deletes traces and spans older than the retention of each project. A project may set its own
/// `settings.retentionDays`; the config value is the fallback, and 0 keeps everything.
///
/// # Errors
/// A driver error.
pub async fn retention(db: &Db, config: &WorkerConfig) -> Result<u64, JobError> {
    let mut system = db.system().await?;
    let org_ids = orgs::all_ids(&mut system).await?;
    system.commit().await?;

    let mut deleted = 0;
    for org_id in org_ids {
        let mut tx = db.tenant(org_id).await?;
        let project_list = projects::all(&mut tx, org_id).await?;
        tx.commit().await?;
        for project in project_list {
            let days = project
                .settings
                .get("retentionDays")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(config.retention_days);
            if days == 0 {
                continue;
            }
            let cutoff = Utc::now()
                - chrono::TimeDelta::try_days(i64::try_from(days).unwrap_or(i64::MAX))
                    .unwrap_or_else(|| chrono::TimeDelta::try_hours(1).unwrap_or_default());
            loop {
                let mut tx = db.tenant(org_id).await?;
                let rows =
                    traces::delete_older_than(&mut tx, org_id, project.id, cutoff, RETENTION_BATCH)
                        .await?;
                tx.commit().await?;
                deleted += rows;
                if rows == 0 {
                    break;
                }
            }
        }
    }
    Ok(deleted)
}

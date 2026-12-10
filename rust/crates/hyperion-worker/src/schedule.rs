//! The scheduled work a worker does beside its queue: stale-job requeue every minute, SLO
//! evaluation every minute, trace retention hourly.
//!
//! Every step is safe with many workers: requeue is a single guarded statement, each SLO takes a
//! transaction-scoped advisory lock, and retention deletes in batches a row at a time.
use std::future::Future;
use std::time::Duration;

use chrono::Utc;
use hyperion_db::Db;
use hyperion_db::models::monitor::Slo;
use hyperion_db::repo::{jobs, monitors, orgs, projects, traces};
use serde_json::json;

use crate::config::WorkerConfig;
use crate::error::JobError;
use crate::events;

/// How old a last evaluation may be before the ticker evaluates an SLO again.
const SLO_DUE_SECONDS: i32 = 30;
/// Rows deleted per statement by the retention sweep.
const RETENTION_BATCH: i64 = 5_000;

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
/// # Errors
/// A driver error from the queue or the monitor tables.
pub async fn requeue_and_evaluate(db: &Db, config: &WorkerConfig) -> Result<usize, JobError> {
    jobs::requeue_stale(db, config.stale_seconds).await?;
    evaluate_slos(db, config).await
}

/// Evaluates every enabled SLO whose last evaluation is older than the due interval.
///
/// # Errors
/// A driver error or an event that could not be queued.
pub async fn evaluate_slos(db: &Db, _config: &WorkerConfig) -> Result<usize, JobError> {
    let mut system = db.system().await?;
    let project_list = traces::projects_with_slos(&mut system).await?;
    system.commit().await?;

    let mut evaluated = 0;
    for (org_id, project_id) in project_list {
        let mut tx = db.tenant(org_id).await?;
        let due = monitors::due_slos(&mut tx, org_id, project_id, SLO_DUE_SECONDS).await?;
        for slo in due {
            if !monitors::try_lock(&mut tx, slo.id).await? {
                continue;
            }
            let value = traces::indicator(
                &mut tx,
                org_id,
                project_id,
                slo.target_id,
                slo.window_minutes,
                &slo.indicator,
            )
            .await?;
            let state = state_for(&slo.comparator, slo.objective, value);
            monitors::set_state(&mut tx, org_id, slo.id, state, value).await?;
            match state {
                "breached" => {
                    if let Some(alert) =
                        monitors::open_alert(&mut tx, org_id, project_id, slo.id, value).await?
                    {
                        events::emit(
                            &mut tx,
                            org_id,
                            Some(project_id),
                            "slo.breached",
                            &slo_event(&slo, value, alert.id),
                        )
                        .await?;
                    }
                }
                "ok" => {
                    if let Some(alert) =
                        monitors::resolve_open_alert(&mut tx, org_id, slo.id).await?
                    {
                        events::emit(
                            &mut tx,
                            org_id,
                            Some(project_id),
                            "slo.recovered",
                            &slo_event(&slo, value, alert.id),
                        )
                        .await?;
                    }
                }
                _ => {}
            }
            evaluated += 1;
        }
        tx.commit().await?;
    }
    Ok(evaluated)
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

fn slo_event(slo: &Slo, value: Option<f64>, alert_id: uuid::Uuid) -> serde_json::Value {
    json!({
        "sloId": slo.id,
        "alertId": alert_id,
        "name": slo.name,
        "indicator": slo.indicator,
        "comparator": slo.comparator,
        "objective": slo.objective,
        "value": value,
        "windowMinutes": slo.window_minutes,
    })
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

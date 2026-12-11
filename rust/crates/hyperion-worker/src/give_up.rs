//! What a job leaves behind when the queue stops trying it.
//!
//! A handler marks its own row failed when it can see that another attempt cannot help. When the
//! attempts simply run out — the last retryable failure, or the stale requeue giving up — the
//! handler never gets that chance, so the loop closes the row the job was working on. Each kind
//! says here what "closed" means; a kind with no row of its own has nothing to do.
use hyperion_core::RunStatus;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::{redteam, runs, trace_exports};
use serde_json::json;
use sqlx::PgConnection;

use crate::error::JobError;
use crate::handlers::eval_run::error_value;
use crate::payloads;

/// A run or scan is finished only once; the one a handler already closed keeps that outcome.
fn is_open(status: &str) -> bool {
    matches!(status, "queued" | "running")
}

/// Closes what the job was working on, in the caller's transaction, and emits the event a client
/// expects for that state.
///
/// # Errors
/// A driver error from the row or the event insert.
pub async fn on_give_up(
    conn: &mut PgConnection,
    job: &ClaimedJob,
    code: &str,
) -> Result<(), JobError> {
    match job.kind.as_str() {
        "eval_run" => run_gave_up(&mut *conn, job, code).await,
        "redteam_scan" => scan_gave_up(&mut *conn, job).await,
        "trace_export" => export_gave_up(&mut *conn, job, code).await,
        _ => Ok(()),
    }
}

/// The same, in a transaction of its own; the stale requeue gives up outside the job loop.
///
/// # Errors
/// A driver error from opening the transaction or closing the row.
pub async fn on_give_up_alone(
    db: &hyperion_db::Db,
    job: &ClaimedJob,
    code: &str,
) -> Result<(), JobError> {
    let mut tx = db.tenant(job.org_id).await.map_err(JobError::from)?;
    on_give_up(&mut tx, job, code).await?;
    tx.commit().await.map_err(JobError::from)
}

async fn run_gave_up(
    conn: &mut PgConnection,
    job: &ClaimedJob,
    code: &str,
) -> Result<(), JobError> {
    let payload = payloads::eval_run(&job.payload)?;
    let Some(run) = runs::get(&mut *conn, job.org_id, payload.run_id)
        .await
        .map_err(JobError::from)?
    else {
        return Ok(());
    };
    if !is_open(&run.status) {
        return Ok(());
    }
    runs::finish(
        &mut *conn,
        job.org_id,
        run.id,
        RunStatus::Failed,
        None,
        None,
        None,
        Some(&error_value(code)),
    )
    .await
    .map_err(JobError::from)?;
    crate::events::emit(
        &mut *conn,
        job.org_id,
        Some(run.project_id),
        "run.completed",
        &json!({
            "runId": run.id,
            "suiteId": run.suite_id,
            "targetId": run.target_id,
            "status": RunStatus::Failed.as_str(),
            "summary": null,
            "gateResult": null,
            "comparison": null,
        }),
    )
    .await?;
    Ok(())
}

/// The destination keeps its watermark, so the window is tried again; the UI gets a fixed sentence
/// saying what kind of failure it was, never an upstream body, SQL or credential.
async fn export_gave_up(
    conn: &mut PgConnection,
    job: &ClaimedJob,
    code: &str,
) -> Result<(), JobError> {
    let payload = payloads::trace_export(&job.payload)?;
    trace_exports::record_error(
        conn,
        job.org_id,
        payload.destination_id,
        export_error_text(code),
    )
    .await
    .map_err(JobError::from)?;
    Ok(())
}

fn export_error_text(code: &str) -> &'static str {
    match code {
        "timeout" => "The export timed out. The window will be tried again.",
        "permission_denied" => "The storage address is blocked by the egress rules.",
        "upstream_failed" => {
            "The storage provider returned an error. Check its status and credentials."
        }
        _ => "The export failed. The window will be tried again.",
    }
}

async fn scan_gave_up(conn: &mut PgConnection, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::redteam_scan(&job.payload)?;
    let Some(scan) = redteam::get(&mut *conn, job.org_id, payload.scan_id)
        .await
        .map_err(JobError::from)?
    else {
        return Ok(());
    };
    if !is_open(&scan.status) {
        return Ok(());
    }
    redteam::set_status(&mut *conn, job.org_id, scan.id, "failed")
        .await
        .map_err(JobError::from)
}

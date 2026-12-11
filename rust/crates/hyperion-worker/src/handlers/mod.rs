//! One function per job kind.
pub mod alert_delivery;
pub mod eval_run;
pub mod judge_calibrate;
pub mod online_eval;
pub mod redteam_scan;
pub mod session_eval;
pub mod trace_export;
pub mod webhook;

use hyperion_db::models::ops::ClaimedJob;

use crate::error::JobError;
use crate::worker::Worker;

/// Dispatches a claimed job.
///
/// # Errors
/// Whatever the handler refused.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    match job.kind.as_str() {
        "eval_run" => eval_run::handle(worker, job).await,
        "redteam_scan" => redteam_scan::handle(worker, job).await,
        "online_eval" => online_eval::handle(worker, job).await,
        "webhook" => webhook::handle(worker, job).await,
        "alert_delivery" => alert_delivery::handle(worker, job).await,
        "judge_calibrate" => judge_calibrate::handle(worker, job).await,
        "trace_export" => trace_export::handle(worker, job).await,
        _ => Err(JobError::unknown_kind()),
    }
}

//! The job queue: one `jobs` table, claimed with `FOR UPDATE SKIP LOCKED` in a security-definer
//! function so a worker can find work across tenants before it knows the tenant.
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Db;
use crate::error::DbError;
use crate::models::ops::{ClaimedJob, Job};

/// What a new job needs.
pub struct NewJob<'a> {
    pub org_id: Uuid,
    pub project_id: Option<Uuid>,
    pub kind: &'a str,
    pub payload: &'a Value,
    /// An active job with the same key is returned instead of a second one.
    pub dedupe_key: Option<&'a str>,
    /// When the job may run; `None` means now.
    pub run_after: Option<DateTime<Utc>>,
}

/// Queues a job. A duplicate active `dedupe_key` returns the existing job's id, not an error.
///
/// # Errors
/// `DbError::Conflict` when the insert was suppressed without an existing row to return.
pub async fn enqueue(conn: &mut PgConnection, new: &NewJob<'_>) -> Result<Uuid, DbError> {
    enqueue_counted(conn, new).await.map(|(id, _)| id)
}

/// Queues a job and says whether it inserted a new row (false for a deduplicated active job).
///
/// # Errors
/// `DbError::Conflict` when the insert was suppressed without an existing row to return.
pub async fn enqueue_counted(
    conn: &mut PgConnection,
    new: &NewJob<'_>,
) -> Result<(Uuid, bool), DbError> {
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "insert into jobs (id, org_id, project_id, kind, payload, dedupe_key, run_after)
         values ($1, $2, $3, $4, $5, $6, coalesce($7::timestamptz, now()))
         on conflict (dedupe_key) where dedupe_key is not null and status in ('queued', 'running')
         do nothing
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.kind)
    .bind(new.payload)
    .bind(new.dedupe_key)
    .bind(new.run_after)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = inserted {
        return Ok((id, true));
    }
    let dedupe_key = new.dedupe_key.ok_or(DbError::NotFound)?;
    let existing = sqlx::query_scalar::<_, Uuid>(
        "select id from jobs
         where org_id = $1 and dedupe_key = $2 and status in ('queued', 'running')",
    )
    .bind(new.org_id)
    .bind(dedupe_key)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok((existing, false))
}

/// Claims the next due job of any tenant and commits before returning it, so the worker can run
/// it in its own tenant transaction.
///
/// # Errors
/// A driver error.
pub async fn claim(db: &Db, worker: &str, kinds: &[String]) -> Result<Option<ClaimedJob>, DbError> {
    let mut tx = db.system().await?;
    let job = sqlx::query_as::<_, ClaimedJob>(
        "select id, org_id, project_id, kind, payload, attempts
         from hyperion_claim_job($1, $2)",
    )
    .bind(worker)
    .bind(kinds)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(job)
}

/// Finds a job of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Option<Job>, DbError> {
    let job = sqlx::query_as::<_, Job>("select * from jobs where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(job)
}

/// Marks a job done, in its tenant's transaction. Only the worker that holds the running lease may
/// finish it; false means the lease was lost (requeued or cancelled) and the row did not change.
///
/// # Errors
/// A driver error.
pub async fn succeed(db: &Db, org_id: Uuid, id: Uuid, worker: &str) -> Result<bool, DbError> {
    let mut tx = db.tenant(org_id).await?;
    let result = sqlx::query(
        "update jobs set status = 'succeeded', locked_at = null, locked_by = null
         where org_id = $1 and id = $2 and status = 'running' and locked_by = $3",
    )
    .bind(org_id)
    .bind(id)
    .bind(worker)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.rows_affected() > 0)
}

/// Marks a job failed, or returns it to the queue with exponential back-off while it has attempts
/// left. Runs in the job's tenant transaction under the same lease guard as [`succeed`]; false
/// means the lease was lost and the row did not change.
///
/// # Errors
/// A driver error.
pub async fn fail(
    db: &Db,
    org_id: Uuid,
    id: Uuid,
    worker: &str,
    error: &str,
    retry: bool,
) -> Result<bool, DbError> {
    let mut tx = db.tenant(org_id).await?;
    let status = fail_in(&mut tx, org_id, id, worker, error, retry, None).await?;
    tx.commit().await?;
    Ok(status.is_some())
}

/// [`fail`] in a transaction the caller already holds, so the caller can write what the terminal
/// failure means (a run, a scan) and commit both together. Returns the job's status after the
/// write: `Some("failed")` when it is out of attempts, `Some("queued")` when it will be retried,
/// and `None` when the lease was lost and nothing changed.
///
/// `retry_after_seconds` delays the retry instead of the exponential back-off: a `Retry-After` a
/// provider answered with, clamped by the caller. It is ignored when the job will not run again.
///
/// # Errors
/// A driver error.
pub async fn fail_in(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    worker: &str,
    error: &str,
    retry: bool,
    retry_after_seconds: Option<f64>,
) -> Result<Option<String>, DbError> {
    let status = sqlx::query_scalar::<_, String>(
        "update jobs set
           status = case when $4 and attempts < max_attempts then 'queued' else 'failed' end,
           run_after = case when $4 and attempts < max_attempts
                            then now() + make_interval(
                              secs => coalesce($6::double precision,
                                (10 * power(2, greatest(attempts - 1, 0)))::double precision
                                * (0.8 + random() * 0.4)))
                            else run_after end,
           locked_at = null, locked_by = null, last_error = $5
         where org_id = $1 and id = $2 and status = 'running' and locked_by = $3
         returning status",
    )
    .bind(org_id)
    .bind(id)
    .bind(worker)
    .bind(retry)
    .bind(error)
    .bind(retry_after_seconds)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(status)
}

/// True when `worker` still holds the running lease on the job, checked in the caller's
/// transaction and holding the job row until that transaction ends. A handler calls it in its final
/// transaction: the queue may have requeued the job as stale and another worker may have claimed
/// it, in which case this worker's writes must not land.
///
/// # Errors
/// A driver error.
pub async fn holds_lease(conn: &mut PgConnection, id: Uuid, worker: &str) -> Result<bool, DbError> {
    let held = sqlx::query_scalar::<_, i32>(
        "select 1 from jobs
         where id = $1 and locked_by = $2 and status = 'running'
         for update",
    )
    .bind(id)
    .bind(worker)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(held.is_some())
}

/// Extends the lease of a running job. Call it more often than the `stale_seconds` passed to
/// [`requeue_stale`], or another worker will be allowed to take the job. False means the lease is
/// no longer this worker's.
///
/// # Errors
/// A driver error.
pub async fn heartbeat(db: &Db, org_id: Uuid, id: Uuid, worker: &str) -> Result<bool, DbError> {
    let mut tx = db.tenant(org_id).await?;
    let result = sqlx::query(
        "update jobs set locked_at = now()
         where org_id = $1 and id = $2 and status = 'running' and locked_by = $3",
    )
    .bind(org_id)
    .bind(id)
    .bind(worker)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.rows_affected() > 0)
}

/// Cancels every queued or running job that belongs to a run.
///
/// # Errors
/// A driver error.
pub async fn cancel_for_run(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> Result<u64, DbError> {
    let result = sqlx::query(
        "update jobs set status = 'cancelled'
         where org_id = $1 and status in ('queued', 'running')
           and (payload->>'runId' = $2::text or dedupe_key = concat('eval_run:', $2::text))",
    )
    .bind(org_id)
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected())
}

/// Returns a running job to the queue without counting it as a failure. A worker uses it on
/// shutdown after it could not finish the handler in time. False means the lease was already lost.
///
/// # Errors
/// A driver error.
pub async fn release(db: &Db, org_id: Uuid, id: Uuid, worker: &str) -> Result<bool, DbError> {
    let mut tx = db.tenant(org_id).await?;
    let result = sqlx::query(
        "update jobs set status = 'queued', locked_at = null, locked_by = null, run_after = now()
         where org_id = $1 and id = $2 and status = 'running' and locked_by = $3",
    )
    .bind(org_id)
    .bind(id)
    .bind(worker)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.rows_affected() > 0)
}

/// Returns jobs whose worker stopped responding to the queue to the queue, and gives up on the ones
/// that are out of attempts. The returned jobs are the ones it gave up on, so the caller can close
/// the run or scan they belong to; their `last_error` is the `job_stale` code.
///
/// # Errors
/// A driver error.
pub async fn requeue_stale(db: &Db, stale_seconds: i32) -> Result<Vec<ClaimedJob>, DbError> {
    let mut tx = db.system().await?;
    let given_up = sqlx::query_as::<_, ClaimedJob>(
        "select id, org_id, project_id, kind, payload, attempts
         from hyperion_requeue_stale_jobs($1)",
    )
    .bind(stale_seconds)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(given_up)
}

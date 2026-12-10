//! Runs: one evaluation of a suite against a target version.
use chrono::{DateTime, Utc};
use hyperion_core::{RunStatus, RunSummary};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::run::{Run, RunFilters};
use crate::page::{Cursor, Page, PageRequest, build};

/// Every column a queued run starts with.
pub struct NewRun<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub suite_id: Uuid,
    pub target_id: Uuid,
    pub target_version_id: Option<Uuid>,
    pub trigger: &'a str,
    /// The suite with inheritance already applied.
    pub resolved_suite: &'a Value,
    pub baseline_run_id: Option<Uuid>,
    pub estimated_cost_micro_usd: Option<i64>,
    pub budget_micro_usd: Option<i64>,
    /// Trials per case for this run; `None` keeps the suite's default.
    pub trials_per_case: Option<i32>,
    pub is_redteam: bool,
    pub created_by: Option<Uuid>,
}

/// Queues a run.
///
/// # Errors
/// `DbError::NotFound` when the suite or target is in another tenant.
pub async fn create(conn: &mut PgConnection, new: &NewRun<'_>) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "insert into runs
           (id, org_id, project_id, suite_id, target_id, target_version_id, status, trigger,
            resolved_suite, baseline_run_id, estimated_cost_micro_usd, budget_micro_usd,
            trials_per_case, is_redteam, created_by)
         values ($1, $2, $3, $4, $5, $6, 'queued', $7, $8, $9, $10, $11, $12, $13, $14)
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.suite_id)
    .bind(new.target_id)
    .bind(new.target_version_id)
    .bind(new.trigger)
    .bind(new.resolved_suite)
    .bind(new.baseline_run_id)
    .bind(new.estimated_cost_micro_usd)
    .bind(new.budget_micro_usd)
    .bind(new.trials_per_case)
    .bind(new.is_redteam)
    .bind(new.created_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(run)
}

/// Finds one run of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Option<Run>, DbError> {
    let run = sqlx::query_as::<_, Run>("select * from runs where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(run)
}

/// One page of a project's runs, newest first, optionally narrowed by suite, target or status.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    filters: &RunFilters<'_>,
    request: &PageRequest,
) -> Result<Page<Run>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Run>(
        "select * from runs
         where org_id = $1 and project_id = $2
           and ($3::uuid is null or suite_id = $3)
           and ($4::uuid is null or target_id = $4)
           and ($5::text is null or status = $5)
           and ($6::timestamptz is null or (created_at, id) < ($6, $7::uuid))
         order by created_at desc, id desc
         limit $8",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(filters.suite_id)
    .bind(filters.target_id)
    .bind(filters.status)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |run| Cursor {
        created_at: run.created_at,
        id: run.id,
    }))
}

/// Moves a queued run to running.
///
/// # Errors
/// `DbError::NotFound` when the run does not exist in this tenant.
pub async fn set_running(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "update runs set status = 'running', started_at = coalesce(started_at, now())
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(run)
}

/// Records how far the run has got.
///
/// # Errors
/// `DbError::NotFound` when the run does not exist in this tenant.
pub async fn set_progress(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    done: i32,
    total: i32,
) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "update runs set progress_done = $3, progress_total = $4
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(done)
    .bind(total)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(run)
}

/// Adds a chunk of spend to the run's total. `None` means the trial's cost is unknown: the total
/// is left as it is and the run is marked partial, so it is never read as the whole cost.
///
/// # Errors
/// `DbError::NotFound` when the run does not exist in this tenant.
pub async fn add_cost(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    micro_usd: Option<i64>,
) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "update runs set
           cost_micro_usd = case
             when $3::bigint is null then cost_micro_usd
             else coalesce(cost_micro_usd, 0) + $3
           end,
           is_cost_partial = is_cost_partial or $3::bigint is null,
           updated_at = now()
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(micro_usd)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(run)
}

/// Deletes a run that never started, for an attempt that lost the race to claim it.
///
/// # Errors
/// A driver error.
pub async fn discard_queued(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<(), DbError> {
    sqlx::query("delete from runs where org_id = $1 and id = $2 and status = 'queued'")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Sets the terminal state, the summary and whatever the gate and comparison produced.
///
/// # Errors
/// `DbError::NotFound` when the run does not exist in this tenant.
#[allow(
    clippy::too_many_arguments,
    reason = "one parameter per run column being set"
)]
pub async fn finish(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    status: RunStatus,
    summary: Option<&RunSummary>,
    gate_result: Option<&Value>,
    comparison: Option<&Value>,
    error: Option<&Value>,
) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "update runs set status = $3, summary = $4, gate_result = $5, comparison = $6,
                         error = $7, finished_at = now()
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(status.as_str())
    .bind(summary.map(Json))
    .bind(gate_result)
    .bind(comparison)
    .bind(error)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(run)
}

/// Cancels a queued or running run.
///
/// # Errors
/// `DbError::Conflict("run_not_cancellable")` when it already finished; `NotFound` when it is not
/// this tenant's.
pub async fn cancel(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Run, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "update runs set status = 'cancelled', finished_at = now()
         where org_id = $1 and id = $2 and status in ('queued', 'running') returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(run) = run {
        return Ok(run);
    }
    if get(&mut *conn, org_id, id).await?.is_some() {
        return Err(DbError::Conflict("run_not_cancellable".to_owned()));
    }
    Err(DbError::NotFound)
}

/// The run this one is compared against: the latest success on the same suite and target with an
/// older target version, or, when versions are not in play, an older creation time.
///
/// # Errors
/// `DbError::NotFound` when the run does not exist in this tenant.
pub async fn baseline_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> Result<Option<Run>, DbError> {
    let run = get(&mut *conn, org_id, run_id)
        .await?
        .ok_or(DbError::NotFound)?;
    let (created_at, version_id): (DateTime<Utc>, Option<Uuid>) =
        (run.created_at, run.target_version_id);
    let baseline = sqlx::query_as::<_, Run>(
        "select * from runs r
         where r.org_id = $1 and r.suite_id = $2 and r.target_id = $3
           and r.status = 'succeeded' and r.id <> $4
           and r.project_id = (select project_id from runs where org_id = $1 and id = $4)
           and case
             when $5::uuid is null then
               (r.created_at < $6 or (r.created_at = $6 and r.id < $4))
             else
               (select version from target_versions where id = r.target_version_id)
                 < (select version from target_versions where id = $5)
           end
         order by r.created_at desc, r.id desc
         limit 1",
    )
    .bind(org_id)
    .bind(run.suite_id)
    .bind(run.target_id)
    .bind(run_id)
    .bind(version_id)
    .bind(created_at)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(baseline)
}

/// The run a new one is compared against, chosen before the run exists: the latest success on the
/// same suite and target whose target version is below `version_id`, or, when the new run names no
/// version, the latest success on that suite and target.
///
/// # Errors
/// A driver error.
pub async fn baseline_candidate(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
    target_id: Uuid,
    version_id: Option<Uuid>,
) -> Result<Option<Run>, DbError> {
    let baseline = sqlx::query_as::<_, Run>(
        "select * from runs r
         where r.org_id = $1 and r.suite_id = $2 and r.target_id = $3 and r.status = 'succeeded'
           and case
             when $4::uuid is null then true
             else
               (select version from target_versions where id = r.target_version_id)
                 < (select version from target_versions where id = $4)
           end
         order by r.created_at desc, r.id desc
         limit 1",
    )
    .bind(org_id)
    .bind(suite_id)
    .bind(target_id)
    .bind(version_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(baseline)
}

/// The newest run of one suite on one target, whatever its state; an optional version narrows it.
///
/// # Errors
/// A driver error.
pub async fn latest_for_suite_target(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    suite_id: Uuid,
    target_id: Uuid,
    version_id: Option<Uuid>,
) -> Result<Option<Run>, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "select * from runs
         where org_id = $1 and project_id = $2 and suite_id = $3 and target_id = $4
           and ($5::uuid is null or target_version_id = $5)
         order by created_at desc, id desc
         limit 1",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(suite_id)
    .bind(target_id)
    .bind(version_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(run)
}

/// The most recent run of a target, whatever its state.
///
/// # Errors
/// A driver error.
pub async fn latest_for_target(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
) -> Result<Option<Run>, DbError> {
    let run = sqlx::query_as::<_, Run>(
        "select * from runs where org_id = $1 and target_id = $2
         order by created_at desc, id desc limit 1",
    )
    .bind(org_id)
    .bind(target_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(run)
}

/// The runs of one target version, newest first: one point per suite on the version chart.
///
/// # Errors
/// A driver error.
pub async fn list_for_version(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    target_version_id: Uuid,
    limit: i64,
) -> Result<Vec<Run>, DbError> {
    let runs = sqlx::query_as::<_, Run>(
        "select * from runs
         where org_id = $1 and project_id = $2 and target_version_id = $3
         order by created_at desc, id desc limit $4",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(target_version_id)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(runs)
}

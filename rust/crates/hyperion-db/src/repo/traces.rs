//! Production traces: lookup, the SLO indicators computed over a window, retention, and the read
//! a library or playground replay needs.
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::trace::Trace;

/// The window and target filter every indicator shares. `$3` is the target id (optional), `$4` the
/// window in minutes.
const PRODUCTION: &str = "select t.* from traces t
     where t.org_id = $1 and t.project_id = $2 and t.run_id is null
       and t.started_at >= now() - make_interval(mins => $4)
       and ($3::uuid is null
            or t.target_key = (select key from targets where org_id = $1 and id = $3))";

/// Finds one trace of the tenant by its row id.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Trace>, DbError> {
    let trace = sqlx::query_as::<_, Trace>("select * from traces where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(trace)
}

/// The indicator a monitor watches, over production traces (`run_id IS NULL`) that started within
/// the last `window_minutes`. `None` when the window holds no data.
///
/// `indicator` is one of `error_rate`, `negative_feedback_rate`, `latency_p95_ms`,
/// `cost_per_trace_micro_usd`, `online_pass_rate`, or `online_metric:<metric>`; an unknown name is
/// `DbError::Invalid`.
///
/// # Errors
/// `DbError::Invalid` for an unknown indicator; a driver error otherwise.
pub async fn indicator(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    target_id: Option<Uuid>,
    window_minutes: i32,
    indicator: &str,
) -> Result<Option<f64>, DbError> {
    if let Some(metric) = indicator.strip_prefix("online_metric:") {
        if metric.is_empty() {
            return Err(DbError::Invalid("online metric needs a metric name"));
        }
        return score_metric(conn, org_id, project_id, window_minutes, metric).await;
    }
    let query = match indicator {
        "error_rate" => format!(
            "with t as ({PRODUCTION})
             select (count(*) filter (where t.status = 'error'))::float8 / nullif(count(*), 0) from t"
        ),
        "negative_feedback_rate" => format!(
            "with t as ({PRODUCTION})
             select count(f.id)::float8 / nullif(count(t.id), 0)
             from t left join feedback f
               on f.org_id = t.org_id and f.project_id = t.project_id
              and f.trace_id = t.trace_id and f.value = -1"
        ),
        "latency_p95_ms" => format!(
            "with t as ({PRODUCTION})
             select percentile_cont(0.95) within group (order by t.duration_ms)::float8
             from t where t.duration_ms is not null"
        ),
        "cost_per_trace_micro_usd" => format!(
            "with t as ({PRODUCTION})
             select avg(t.cost_micro_usd)::float8 from t"
        ),
        "online_pass_rate" => {
            let value = sqlx::query_scalar::<_, Option<f64>>(
                "select (count(*) filter (where is_passed))::float8 / nullif(count(*), 0)
                 from scores
                 where org_id = $1 and project_id = $2 and online_evaluator_id is not null
                   and created_at >= now() - make_interval(mins => $3)",
            )
            .bind(org_id)
            .bind(project_id)
            .bind(window_minutes)
            .fetch_one(&mut *conn)
            .await?;
            return Ok(value);
        }
        "" => return Err(DbError::Invalid("empty indicator")),
        _ => return Err(DbError::Invalid("unknown indicator")),
    };
    // The query is one of the fixed strings above: no caller data is interpolated into it.
    let value = sqlx::query_scalar::<_, Option<f64>>(sqlx::AssertSqlSafe(query))
        .bind(org_id)
        .bind(project_id)
        .bind(target_id)
        .bind(window_minutes)
        .fetch_one(&mut *conn)
        .await?;
    Ok(value)
}

async fn score_metric(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    window_minutes: i32,
    metric: &str,
) -> Result<Option<f64>, DbError> {
    let value = sqlx::query_scalar::<_, Option<f64>>(
        "select avg(value)::float8 from scores
         where org_id = $1 and project_id = $2 and metric = $3
           and online_evaluator_id is not null
           and created_at >= now() - make_interval(mins => $4)",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(metric)
    .bind(window_minutes)
    .fetch_one(&mut *conn)
    .await?;
    Ok(value)
}

/// Deletes up to `batch` spans and traces in the project that started before `cutoff`, returning
/// how many rows went. Call it in a loop until it returns zero.
///
/// # Errors
/// A driver error.
pub async fn delete_older_than(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    cutoff: DateTime<Utc>,
    batch: i64,
) -> Result<u64, DbError> {
    let spans = sqlx::query(
        "delete from spans where id in (
           select id from spans
           where org_id = $1 and project_id = $2 and started_at < $3
           limit $4
         )",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(cutoff)
    .bind(batch)
    .execute(&mut *conn)
    .await?;
    let traces = sqlx::query(
        "delete from traces where id in (
           select id from traces
           where org_id = $1 and project_id = $2 and started_at < $3
           limit $4
         )",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(cutoff)
    .bind(batch)
    .execute(&mut *conn)
    .await?;
    Ok(spans.rows_affected() + traces.rows_affected())
}

/// The orgs and projects with at least one enabled monitor, across tenants, for the scheduler.
///
/// # Errors
/// A driver error.
pub async fn projects_with_slos(conn: &mut PgConnection) -> Result<Vec<(Uuid, Uuid)>, DbError> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        "select org_id, project_id from hyperion_projects_with_slos()",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The part of a trace a replay needs.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TraceInput {
    pub id: Uuid,
    pub input: Option<String>,
}

/// Finds a trace by its wire id within a project.
///
/// # Errors
/// A driver error.
pub async fn input_by_trace_id(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
) -> Result<Option<TraceInput>, DbError> {
    let trace = sqlx::query_as::<_, TraceInput>(
        "select id, input from traces
         where org_id = $1 and project_id = $2 and trace_id = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(trace)
}

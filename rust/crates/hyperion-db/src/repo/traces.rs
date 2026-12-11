//! Production traces: lookup, the SLO indicators computed over a window, retention, and the read
//! a library or playground replay needs.
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::trace::{Span, Trace, TraceSession};
use crate::page::{Cursor, Page, PageRequest, build};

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

/// One indicator over a window.
///
/// `is_partial` marks a value that is a lower bound: `cost_per_trace_micro_usd` is the mean of the
/// priced traces only, so a single trace whose model has no price row means the real mean is at
/// least this. Other indicators always read every row they measure, so they are never partial.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Indicator {
    pub value: Option<f64>,
    pub is_partial: bool,
}

/// The indicator a monitor watches, over production traces (`run_id IS NULL`) that started within
/// the last `window_minutes`. `value` is `None` when the window holds no data.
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
) -> Result<Indicator, DbError> {
    if let Some(metric) = indicator.strip_prefix("online_metric:") {
        if metric.is_empty() {
            return Err(DbError::Invalid("online metric needs a metric name"));
        }
        let value = score_metric(conn, org_id, project_id, window_minutes, metric).await?;
        return Ok(Indicator {
            value,
            is_partial: false,
        });
    }
    if indicator == "cost_per_trace_micro_usd" {
        let query = format!(
            "with t as ({PRODUCTION})
             select avg(t.cost_micro_usd)::float8,
                    count(*) filter (where t.cost_micro_usd is null) > 0
             from t"
        );
        let (value, is_partial) =
            sqlx::query_as::<_, (Option<f64>, bool)>(sqlx::AssertSqlSafe(query))
                .bind(org_id)
                .bind(project_id)
                .bind(target_id)
                .bind(window_minutes)
                .fetch_one(&mut *conn)
                .await?;
        return Ok(Indicator { value, is_partial });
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
        "online_pass_rate" => {
            let value = sqlx::query_scalar::<_, Option<f64>>(
                "select (count(*) filter (where is_passed))::float8 / nullif(count(*), 0)
                 from scores
                 where org_id = $1 and project_id = $2
                   and (online_evaluator_id is not null or (source = 'code' and trace_id is not null))
                   and created_at >= now() - make_interval(mins => $3)",
            )
            .bind(org_id)
            .bind(project_id)
            .bind(window_minutes)
            .fetch_one(&mut *conn)
            .await?;
            return Ok(Indicator {
                value,
                is_partial: false,
            });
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
    Ok(Indicator {
        value,
        is_partial: false,
    })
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
           and (online_evaluator_id is not null or (source = 'code' and trace_id is not null))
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

/// The totals a trace carries, recomputed by the caller from its stored spans.
#[derive(Debug, Clone, Default)]
pub struct TraceTotals {
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// Sum of the priced spans; `None` when none could be priced.
    pub cost_micro_usd: Option<i64>,
    /// True when a span carried tokens but no price, so the sum is a lower bound.
    pub is_cost_partial: bool,
    pub span_count: i32,
    /// The model of the span that carried the most tokens; `None` when no span names one.
    pub model: Option<String>,
}

/// What a trace list may narrow on; each is optional and combines with AND.
#[derive(Debug, Clone, Default)]
pub struct TraceFilters<'a> {
    pub session_id: Option<&'a str>,
    pub target_key: Option<&'a str>,
    pub status: Option<&'a str>,
    /// Already escaped for `ILIKE` and wrapped in `%…%`, or `None`.
    pub search: Option<&'a str>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub has_feedback: bool,
    /// Keeps traces with at least one span that used this prompt; the version narrows it further.
    pub prompt_key: Option<&'a str>,
    pub prompt_version: Option<i32>,
    /// The external user id the app sent, exactly.
    pub external_user_id: Option<&'a str>,
}

/// One page of the project's traces, newest start first. The cursor carries `started_at`, because
/// that is the column the index and the screen sort on.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    filters: &TraceFilters<'_>,
    request: &PageRequest,
) -> Result<Page<Trace>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Trace>(
        "select * from traces t
         where t.org_id = $1 and t.project_id = $2
           and ($3::text is null or t.session_id = $3)
           and ($4::text is null or t.target_key = $4)
           and ($5::text is null or t.status = $5)
           and ($6::text is null or t.name ilike $6 escape '\\'
                or t.input ilike $6 escape '\\' or t.output ilike $6 escape '\\')
           and ($7::timestamptz is null or t.started_at >= $7)
           and ($8::timestamptz is null or t.started_at <= $8)
           and (not $9 or exists (
                 select 1 from feedback f
                 where f.org_id = t.org_id and f.project_id = t.project_id
                   and f.trace_id = t.trace_id))
           and ($10::timestamptz is null or (t.started_at, t.id) < ($10, $11::uuid))
           and ($13::text is null or exists (
                 select 1 from spans s
                 where s.org_id = t.org_id and s.project_id = t.project_id
                   and s.trace_id = t.trace_id and s.prompt_key = $13
                   and ($14::integer is null or s.prompt_version = $14)))
           and ($15::text is null or t.external_user_id = $15)
         order by t.started_at desc, t.id desc
         limit $12",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(filters.session_id)
    .bind(filters.target_key)
    .bind(filters.status)
    .bind(filters.search)
    .bind(filters.from)
    .bind(filters.to)
    .bind(filters.has_feedback)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .bind(filters.prompt_key)
    .bind(filters.prompt_version)
    .bind(filters.external_user_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |trace| Cursor {
        created_at: trace.started_at,
        id: trace.id,
    }))
}

/// Finds one trace by its W3C trace id inside a project.
///
/// # Errors
/// A driver error.
pub async fn by_trace_id(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
) -> Result<Option<Trace>, DbError> {
    let trace = sqlx::query_as::<_, Trace>(
        "select * from traces where org_id = $1 and project_id = $2 and trace_id = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(trace)
}

/// Takes the trace row's lock for the rest of the transaction. An ingest locks the row before it
/// writes spans or recomputes totals, so two exports of one trace serialize and neither computes
/// totals from a read that misses the other's spans.
///
/// # Errors
/// `DbError::NotFound` when the trace is gone.
pub async fn lock(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
) -> Result<Uuid, DbError> {
    let id = sqlx::query_scalar::<_, Uuid>(
        "select id from traces
         where org_id = $1 and project_id = $2 and trace_id = $3
         for update",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(id)
}

/// The spans of a trace, flat and in start order.
///
/// # Errors
/// A driver error.
pub async fn spans(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
) -> Result<Vec<Span>, DbError> {
    let spans = sqlx::query_as::<_, Span>(
        "select * from spans where org_id = $1 and project_id = $2 and trace_id = $3
         order by started_at, span_id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(spans)
}

/// One span to store, already normalised. The database crate does not depend on the OTLP decoder,
/// so the API maps a decoded span into these columns.
pub struct NewSpan<'a> {
    pub trace_id: &'a str,
    pub span_id: &'a str,
    pub parent_span_id: Option<&'a str>,
    pub name: &'a str,
    pub kind: &'a str,
    pub operation: Option<&'a str>,
    pub model: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub prompt_key: Option<&'a str>,
    pub prompt_version: Option<i32>,
    pub status: &'a str,
    pub status_message: Option<&'a str>,
    pub input: Option<&'a str>,
    pub output: Option<&'a str>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// `None` when the span's model has no price row.
    pub cost_micro_usd: Option<i64>,
    pub attributes: &'a serde_json::Value,
    pub events: &'a serde_json::Value,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
}

/// Upserts one span by `(project, traceId, spanId)`; the second value is true when it was new.
///
/// # Errors
/// A driver error.
pub async fn upsert_span(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    row: &NewSpan<'_>,
) -> Result<bool, DbError> {
    let inserted = sqlx::query_scalar::<_, bool>(
        "insert into spans
           (id, org_id, project_id, trace_id, span_id, parent_span_id, name, kind, operation,
            model, provider, status, status_message, input, output, tokens_input, tokens_output,
            cost_micro_usd, attributes, events, started_at, ended_at, duration_ms, prompt_key,
            prompt_version)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                 $17, $18, $19, $20, $21, $22, $23, $24, $25)
         on conflict (project_id, trace_id, span_id) do update set
           parent_span_id = excluded.parent_span_id,
           name = excluded.name,
           kind = excluded.kind,
           operation = excluded.operation,
           model = excluded.model,
           provider = excluded.provider,
           status = excluded.status,
           status_message = excluded.status_message,
           input = excluded.input,
           output = excluded.output,
           tokens_input = excluded.tokens_input,
           tokens_output = excluded.tokens_output,
           cost_micro_usd = excluded.cost_micro_usd,
           attributes = excluded.attributes,
           events = excluded.events,
           started_at = excluded.started_at,
           ended_at = excluded.ended_at,
           duration_ms = excluded.duration_ms,
           prompt_key = excluded.prompt_key,
           prompt_version = excluded.prompt_version,
           updated_at = now()
         returning (xmax = 0)",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(row.trace_id)
    .bind(row.span_id)
    .bind(row.parent_span_id)
    .bind(row.name)
    .bind(row.kind)
    .bind(row.operation)
    .bind(row.model)
    .bind(row.provider)
    .bind(row.status)
    .bind(row.status_message)
    .bind(row.input)
    .bind(row.output)
    .bind(row.tokens_input)
    .bind(row.tokens_output)
    .bind(row.cost_micro_usd)
    .bind(row.attributes)
    .bind(row.events)
    .bind(row.started_at)
    .bind(row.ended_at)
    .bind(row.duration_ms)
    .bind(row.prompt_key)
    .bind(row.prompt_version)
    .fetch_one(&mut *conn)
    .await?;
    Ok(inserted)
}

/// The change one export makes to a trace row. The API maps a decoded delta onto it; the same
/// merge rule applies: explicit root text wins and is final; derived text keeps the earliest
/// candidate start for input and the latest candidate end for output across batches; earlier start
/// and later end, and context fields never cleared.
pub struct NewTraceDelta<'a> {
    pub trace_id: &'a str,
    pub has_root_span: bool,
    pub has_error: bool,
    pub name: Option<&'a str>,
    pub input: Option<&'a str>,
    /// The candidate span's start when `input` was derived; `None` with an input means explicit.
    pub input_derived_at: Option<DateTime<Utc>>,
    pub output: Option<&'a str>,
    /// The candidate span's end when `output` was derived; `None` with an output means explicit.
    pub output_derived_at: Option<DateTime<Utc>>,
    pub model: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub external_user_id: Option<&'a str>,
    pub target_key: Option<&'a str>,
    pub target_version: Option<i32>,
    pub environment: Option<&'a str>,
    pub tags: &'a [String],
    pub run_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// Merges one delta into the trace row, following the merge rule on [`NewTraceDelta`]. Explicit
/// text overwrites derived text; a derived input replaces the stored one only when its candidate
/// started earlier, and a derived output only when its candidate ended later. The second value is
/// true when the row was created by this call, which is what a "new finished trace" means for
/// online evaluation.
///
/// # Errors
/// A driver error.
pub async fn upsert_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    delta: &NewTraceDelta<'_>,
) -> Result<(Trace, bool), DbError> {
    let status = if delta.has_error { "error" } else { "ok" };
    let name = delta.name.unwrap_or_default();
    // One atomic upsert: two exports that both find no row cannot race into a unique violation.
    // The inserting transaction holds the row lock; the loser falls through to the locked read.
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "insert into traces
           (id, org_id, project_id, trace_id, session_id, external_user_id, name, target_key,
            target_version, environment, status, input, input_derived_at, output, output_derived_at,
            model, tags, run_id, started_at, ended_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18, $19, $20)
         on conflict (project_id, trace_id) do nothing
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(delta.trace_id)
    .bind(delta.session_id)
    .bind(delta.external_user_id)
    .bind(name)
    .bind(delta.target_key)
    .bind(delta.target_version)
    .bind(delta.environment)
    .bind(status)
    .bind(delta.input)
    .bind(delta.input_derived_at)
    .bind(delta.output)
    .bind(delta.output_derived_at)
    .bind(delta.model)
    .bind(delta.tags)
    .bind(delta.run_id)
    .bind(delta.started_at)
    .bind(delta.ended_at)
    .fetch_optional(&mut *conn)
    .await?;

    if let Some(id) = inserted {
        let row = sqlx::query_as::<_, Trace>("select * from traces where org_id = $1 and id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
        return Ok((row, true));
    }

    let id = sqlx::query_scalar::<_, Uuid>(
        "select id from traces
         where org_id = $1 and project_id = $2 and trace_id = $3
         for update",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(delta.trace_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;

    let row = sqlx::query_as::<_, Trace>(
        "update traces set
               session_id = coalesce(session_id, $3),
               external_user_id = coalesce(external_user_id, $4),
               target_key = coalesce(target_key, $5),
               target_version = coalesce(target_version, $6),
               environment = coalesce(environment, $7),
               run_id = coalesce(run_id, $8),
               name = case when $9 then $10 else name end,
               -- Explicit text ($12/$14 null) replaces anything. A derived input wins when its
               -- candidate started earlier; a derived output when its candidate ended later.
               input = case
                 when $11::text is null then input
                 when $12::timestamptz is null then $11
                 when input is null then $11
                 when input_derived_at is null then input
                 when $12 < input_derived_at then $11
                 else input
               end,
               input_derived_at = case
                 when $11::text is null then input_derived_at
                 when $12::timestamptz is null then null
                 when input is null then $12
                 when input_derived_at is null then input_derived_at
                 when $12 < input_derived_at then $12
                 else input_derived_at
               end,
               output = case
                 when $13::text is null then output
                 when $14::timestamptz is null then $13
                 when output is null then $13
                 when output_derived_at is null then output
                 when $14 > output_derived_at then $13
                 else output
               end,
               output_derived_at = case
                 when $13::text is null then output_derived_at
                 when $14::timestamptz is null then null
                 when output is null then $14
                 when output_derived_at is null then output_derived_at
                 when $14 > output_derived_at then $14
                 else output_derived_at
               end,
               model = case when $9 then coalesce($15, model) else model end,
               status = case when $16 then 'error' else status end,
               tags = (
                 select coalesce(array_agg(distinct tag), '{}')
                 from unnest(tags || $17) as tag
               ),
               started_at = least(started_at, $18),
               ended_at = case
                 when $19::timestamptz is null then ended_at
                 when ended_at is null then $19
                 else greatest(ended_at, $19)
               end,
               updated_at = now()
             where org_id = $1 and id = $2
             returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(delta.session_id)
    .bind(delta.external_user_id)
    .bind(delta.target_key)
    .bind(delta.target_version)
    .bind(delta.environment)
    .bind(delta.run_id)
    .bind(delta.has_root_span)
    .bind(name)
    .bind(delta.input)
    .bind(delta.input_derived_at)
    .bind(delta.output)
    .bind(delta.output_derived_at)
    .bind(delta.model)
    .bind(delta.has_error)
    .bind(delta.tags)
    .bind(delta.started_at)
    .bind(delta.ended_at)
    .fetch_one(&mut *conn)
    .await?;
    Ok((row, false))
}

/// Writes the totals the caller recomputed from the stored spans. Adding deltas is wrong: a
/// retried export would double them, and a parent may arrive after its children.
///
/// # Errors
/// `DbError::NotFound` when the trace is gone.
pub async fn set_totals(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
    totals: &TraceTotals,
) -> Result<Trace, DbError> {
    let trace = sqlx::query_as::<_, Trace>(
        "update traces set
           tokens_input = $3, tokens_output = $4, cost_micro_usd = $5,
           is_cost_partial = $8, span_count = $6, model = coalesce($9, model),
           duration_ms = case
             when ended_at is null then null
             else (extract(epoch from (ended_at - started_at)) * 1000)::bigint
           end,
           updated_at = now()
         where org_id = $1 and project_id = $2 and trace_id = $7
         returning *",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(totals.tokens_input)
    .bind(totals.tokens_output)
    .bind(totals.cost_micro_usd)
    .bind(totals.span_count)
    .bind(trace_id)
    .bind(totals.is_cost_partial)
    .bind(totals.model.as_deref())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(trace)
}

/// Escapes `%`, `_` and the escape character, caps the prefix at 200 characters and wraps it for
/// `ILIKE`. `traces.name`, `input` and `output` are free text without a full-text index, so the
/// search is an escaped `ILIKE` over those three columns.
#[must_use]
pub fn search_pattern(raw: &str) -> String {
    let bounded: String = raw.trim().chars().take(200).collect();
    let mut escaped = String::with_capacity(bounded.len() + 2);
    escaped.push('%');
    for character in bounded.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped.push('%');
    escaped
}

/// One page of the project's sessions, most recently active first.
///
/// # Errors
/// `DbError::InvalidCursor` when the cursor is not one this crate made; a driver error otherwise.
pub async fn sessions(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    limit: i64,
    cursor: Option<&str>,
) -> Result<(Vec<TraceSession>, Option<String>), DbError> {
    let after = cursor.map(decode_session_cursor).transpose()?;
    let (after_at, after_id) = match after {
        Some((at, id)) => (Some(at), Some(id)),
        None => (None, None),
    };
    let rows = sqlx::query_as::<_, TraceSession>(
        "with grouped as (
           select session_id, count(*)::bigint as trace_count,
                  min(started_at) as first_at, max(started_at) as last_at,
                  (array_agg(external_user_id order by started_at desc))[1] as external_user_id
           from traces
           where org_id = $1 and project_id = $2 and session_id is not null
           group by session_id
         ),
         scored as (
           select session_id, count(*)::bigint as score_count,
                  count(*) filter (where is_passed)::bigint as score_passed
           from scores
           where org_id = $1 and project_id = $2 and session_id is not null
             and online_evaluator_id is not null
           group by session_id
         )
         select g.session_id, g.trace_count, g.first_at, g.last_at, g.external_user_id,
                s.score_count, s.score_passed
         from grouped g left join scored s on s.session_id = g.session_id
         where ($3::timestamptz is null or (g.last_at, g.session_id) < ($3, $4::text))
         order by g.last_at desc, g.session_id desc
         limit $5",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(after_at)
    .bind(after_id)
    .bind(limit + 1)
    .fetch_all(&mut *conn)
    .await?;
    let mut rows = rows;
    let has_more = i64::try_from(rows.len()).unwrap_or(0) > limit;
    if has_more {
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    }
    let next = if has_more {
        rows.last()
            .map(|row| encode_session_cursor(row.last_at, &row.session_id))
    } else {
        None
    };
    Ok((rows, next))
}

/// What one user's recent sessions are narrowed to.
#[derive(Debug, Clone, Copy)]
pub struct UserSessionFilters<'a> {
    pub external_user_id: &'a str,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub target_key: Option<&'a str>,
}

/// The newest sessions one external user took part in inside a window, for that user's detail.
/// The session shape still describes the whole session, not only the traces inside the window.
///
/// # Errors
/// A driver error.
pub async fn sessions_for_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    filters: &UserSessionFilters<'_>,
    limit: i64,
) -> Result<Vec<TraceSession>, DbError> {
    let rows = sqlx::query_as::<_, TraceSession>(
        "with mine as (
           select distinct session_id
           from traces
           where org_id = $1 and project_id = $2 and session_id is not null
             and external_user_id = $3 and started_at >= $4 and started_at < $5
             and ($7::text is null or target_key = $7)
         ),
         grouped as (
           select t.session_id, count(*)::bigint as trace_count,
                  min(t.started_at) as first_at, max(t.started_at) as last_at,
                  (array_agg(t.external_user_id order by t.started_at desc))[1] as external_user_id
           from traces t join mine m on m.session_id = t.session_id
           where t.org_id = $1 and t.project_id = $2
             and ($7::text is null or t.target_key = $7)
           group by t.session_id
         ),
         scored as (
           select session_id, count(*)::bigint as score_count,
                  count(*) filter (where is_passed)::bigint as score_passed
           from scores
           where org_id = $1 and project_id = $2 and session_id is not null
             and online_evaluator_id is not null
           group by session_id
         )
         select g.session_id, g.trace_count, g.first_at, g.last_at, g.external_user_id,
                s.score_count, s.score_passed
         from grouped g left join scored s on s.session_id = g.session_id
         order by g.last_at desc, g.session_id desc
         limit $6",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(filters.external_user_id)
    .bind(filters.from)
    .bind(filters.to)
    .bind(limit)
    .bind(filters.target_key)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Every trace of a session, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list_for_session(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    session_id: &str,
) -> Result<Vec<Trace>, DbError> {
    let traces = sqlx::query_as::<_, Trace>(
        "select * from traces
         where org_id = $1 and project_id = $2 and session_id = $3
         order by started_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(session_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(traces)
}

/// The trace count, the summed cost of the project's traces that started within `minutes`, and
/// whether that sum is a lower bound (a trace with an unpriced model contributes nothing to it).
///
/// # Errors
/// A driver error.
pub async fn recent_stats(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    minutes: i32,
) -> Result<(i64, Option<i64>, bool), DbError> {
    let row = sqlx::query_as::<_, (i64, Option<i64>, bool)>(
        "select count(*)::bigint,
                case when count(*) = 0 then 0 else sum(cost_micro_usd)::bigint end,
                coalesce(bool_or(is_cost_partial), false)
                  or (count(*) filter (where cost_micro_usd is null)) > 0
         from traces
         where org_id = $1 and project_id = $2
           and started_at >= now() - make_interval(mins => $3)",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(minutes)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row)
}

/// Sessions sort by `lastAt` and then by the session id, which is its own key.
#[must_use]
pub fn encode_session_cursor(last_at: DateTime<Utc>, session_id: &str) -> String {
    let parts = [
        last_at.to_rfc3339_opts(SecondsFormat::Micros, true),
        session_id.to_owned(),
    ];
    let json = serde_json::to_vec(&parts).unwrap_or_default();
    hex::encode(json)
}

/// # Errors
/// `DbError::InvalidCursor` for anything [`encode_session_cursor`] did not produce.
pub fn decode_session_cursor(raw: &str) -> Result<(DateTime<Utc>, String), DbError> {
    let bytes = hex::decode(raw).map_err(|_| DbError::InvalidCursor)?;
    let parts: Vec<String> = serde_json::from_slice(&bytes).map_err(|_| DbError::InvalidCursor)?;
    let mut parts = parts.into_iter();
    let at = parts.next().ok_or(DbError::InvalidCursor)?;
    let session_id = parts.next().ok_or(DbError::InvalidCursor)?;
    if parts.next().is_some() {
        return Err(DbError::InvalidCursor);
    }
    let at = DateTime::parse_from_rfc3339(&at)
        .map_err(|_| DbError::InvalidCursor)?
        .with_timezone(&Utc);
    Ok((at, session_id))
}

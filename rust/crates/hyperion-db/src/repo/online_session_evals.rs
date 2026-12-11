//! The per-(evaluator, session) watermark for session evaluation, and the scheduler query that
//! turns recent trace arrivals into jobs.
//!
//! A session is scored from the traces it has now. The worker records the newest `created_at` it
//! read as `through_created_at`; anything that arrived after that is greater, so the session is due
//! again on the next tick even when the score was written after the arrival.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;

/// What one worker attempt at one (evaluator, session) watermark carries.
pub struct NewSessionEval<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub online_evaluator_id: Uuid,
    pub session_id: &'a str,
    pub through_created_at: DateTime<Utc>,
    /// How many traces of the session the worker read.
    pub through_trace_count: i32,
    /// `scored`, `skipped` or `failed`.
    pub outcome: &'a str,
}

/// The newest trace arrival and total trace count one attempt handled, and what it concluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watermark {
    pub created_at: DateTime<Utc>,
    pub trace_count: i32,
    pub outcome: String,
    pub updated_at: DateTime<Utc>,
}

/// Records the arrival watermark and outcome, unless a newer attempt already recorded a larger one.
/// False means this attempt is stale: it must not write its score, because a newer attempt owns it.
/// An equal watermark is already applied and is also false.
///
/// # Errors
/// A driver error.
pub async fn record(conn: &mut PgConnection, new: &NewSessionEval<'_>) -> Result<bool, DbError> {
    let recorded = sqlx::query_scalar::<_, Uuid>(
        "insert into online_session_evals
           (org_id, project_id, online_evaluator_id, session_id, through_created_at,
            through_trace_count, outcome)
         values ($1, $2, $3, $4, $5, $6, $7)
         on conflict (online_evaluator_id, session_id) do update set
           through_created_at = excluded.through_created_at,
           through_trace_count = excluded.through_trace_count,
           outcome = excluded.outcome,
           updated_at = now()
         where (excluded.through_created_at, excluded.through_trace_count)
             > (online_session_evals.through_created_at, online_session_evals.through_trace_count)
            -- A configuration fix rescores the same conversation, so an equal watermark may
            -- replace a terminal failure; an equal watermark on a scored/skipped row is already
            -- applied.
            or ((excluded.through_created_at, excluded.through_trace_count)
                = (online_session_evals.through_created_at, online_session_evals.through_trace_count)
                and online_session_evals.outcome = 'failed')
         returning online_evaluator_id",
    )
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.online_evaluator_id)
    .bind(new.session_id)
    .bind(new.through_created_at)
    .bind(new.through_trace_count)
    .bind(new.outcome)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(recorded.is_some())
}

/// The watermark already recorded for each evaluator on this session.
///
/// # Errors
/// A driver error.
pub async fn through_for_session(
    conn: &mut PgConnection,
    org_id: Uuid,
    session_id: &str,
) -> Result<HashMap<Uuid, Watermark>, DbError> {
    let rows = sqlx::query_as::<_, (Uuid, DateTime<Utc>, i32, String, DateTime<Utc>)>(
        "select online_evaluator_id, through_created_at, through_trace_count, outcome, updated_at
         from online_session_evals
         where org_id = $1 and session_id = $2",
    )
    .bind(org_id)
    .bind(session_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, created_at, trace_count, outcome, updated_at)| {
            (
                id,
                Watermark {
                    created_at,
                    trace_count,
                    outcome,
                    updated_at,
                },
            )
        })
        .collect())
}

/// The scheduler's deterministic sample decision, shared with the worker.
///
/// # Errors
/// A driver error.
pub async fn sampled(
    conn: &mut PgConnection,
    online_evaluator_id: Uuid,
    session_id: &str,
    sample_rate: f64,
) -> Result<bool, DbError> {
    let sampled = sqlx::query_scalar::<_, bool>("select hyperion_session_sample($1, $2, $3)")
        .bind(online_evaluator_id)
        .bind(session_id)
        .bind(sample_rate)
        .fetch_one(&mut *conn)
        .await?;
    Ok(sampled)
}

/// The sessions a session evaluator is due on, oldest arrival first, at most `limit`.
///
/// A session is due when its newest trace arrival is older than the evaluator's idle window and
/// newer than the watermark already handled for that evaluator. The filter is applied here so a
/// non-matching session is never queued; the sample decision is the same SQL function the worker
/// uses, so it cannot flip between ticks.
///
/// # Errors
/// A driver error.
pub async fn due_sessions(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    limit: i64,
) -> Result<Vec<String>, DbError> {
    let sessions = sqlx::query_scalar::<_, String>(
        "with active as (
           select distinct session_id
           from traces
           where org_id = $1 and project_id = $2 and session_id is not null
             -- The longest idle window plus the one-day lookback; each evaluator narrows this.
             and created_at > now() - make_interval(mins => 2880)
         ),
         counts as (
           select a.session_id,
                  (select count(*)::int from traces c
                   where c.org_id = $1 and c.project_id = $2
                     and c.session_id = a.session_id) as trace_count
           from active a
         ),
         newest as (
           select distinct on (t.session_id)
                  t.session_id, t.created_at, t.target_key, t.environment, t.tags,
                  tc.trace_count
           from traces t
           join active a on a.session_id = t.session_id
           join counts tc on tc.session_id = t.session_id
           where t.org_id = $1 and t.project_id = $2
             -- The newest arrival that can be idle; the total count below still sees an older
             -- late commit, but this scan stays inside the active-session index range.
             and t.created_at > now() - make_interval(mins => 2880)
           order by t.session_id, t.created_at desc, t.id desc
         )
         select d.session_id
         from (
           select distinct n.session_id, n.created_at as due_at
           from newest n
           join online_evaluators e
             on e.org_id = $1 and e.project_id = $2
            and e.is_enabled and e.scope = 'session'
            and n.created_at <= now() - make_interval(mins => e.session_idle_minutes)
            and n.created_at > now() - make_interval(mins => e.session_idle_minutes + 1440)
            and (e.filter ->> 'targetKey' is null
                 or n.target_key = e.filter ->> 'targetKey')
            and (e.filter ->> 'environment' is null
                 or n.environment = e.filter ->> 'environment')
            and (not (e.filter ? 'tags')
                 or n.tags @> coalesce(
                      (select array_agg(value)
                       from jsonb_array_elements_text(e.filter -> 'tags')),
                      '{}'::text[]))
           left join online_session_evals st
             on st.org_id = $1 and st.online_evaluator_id = e.id
            and st.session_id = n.session_id
           where (
             -- Never handled, a newer arrival, a late-committing trace that raises the count, or a
             -- session whose filter/sample now accepts it after a skip.
             st.online_evaluator_id is null
             or n.created_at > st.through_created_at
             or n.trace_count > st.through_trace_count
             or st.outcome = 'skipped'
             -- A failed request is retried only after the evaluator, its judge or a project secret
             -- changed; the judge's 429/408/5xx are transient and never reach this state.
             or (st.outcome = 'failed' and (
                  e.updated_at > st.updated_at
                  or exists (
                    select 1 from judges j
                    where j.org_id = $1 and j.project_id = $2
                      and j.updated_at > st.updated_at
                      and (e.judge_id is null or j.id = e.judge_id)
                  )
                  or exists (
                    select 1 from secrets s
                    where s.org_id = $1 and s.project_id = $2
                      and s.updated_at > st.updated_at
                  )
             ))
           )
           and hyperion_session_sample(e.id, n.session_id, e.sample_rate)
         ) d
         order by d.due_at asc, d.session_id asc
         limit $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(sessions)
}

//! Scores: the verdict of one metric on one trial or trace.
use hyperion_core::ScoreSource;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::run::ScoreRecord;

/// What a score needs; a score points at a trial or at a trace, never neither.
pub struct NewScore<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub run_id: Option<Uuid>,
    pub trial_id: Option<Uuid>,
    pub trace_id: Option<&'a str>,
    /// Set on a session score; such a score has no `trace_id`.
    pub session_id: Option<&'a str>,
    pub span_id: Option<&'a str>,
    pub metric: &'a str,
    pub value: f64,
    pub is_passed: bool,
    pub source: ScoreSource,
    pub reason: Option<&'a str>,
    pub judge_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub online_evaluator_id: Option<Uuid>,
    /// What the judge call that produced this score cost, in micro-USD; `None` when its model has
    /// no price row, 0 for a rule or a human.
    pub cost_micro_usd: Option<i64>,
    /// The assertion this score came from.
    pub assertion: Option<&'a Value>,
}

/// Stores a score.
///
/// # Errors
/// `DbError::NotFound` when the trial or trace it names is in another tenant.
pub async fn insert(conn: &mut PgConnection, new: &NewScore<'_>) -> Result<ScoreRecord, DbError> {
    let score = sqlx::query_as::<_, ScoreRecord>(
        "insert into scores
           (id, org_id, project_id, run_id, trial_id, trace_id, session_id, span_id, metric, value,
            is_passed, source, reason, judge_id, user_id, online_evaluator_id, cost_micro_usd,
            assertion)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18)
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.run_id)
    .bind(new.trial_id)
    .bind(new.trace_id)
    .bind(new.session_id)
    .bind(new.span_id)
    .bind(new.metric)
    .bind(new.value)
    .bind(new.is_passed)
    .bind(source_str(new.source))
    .bind(new.reason)
    .bind(new.judge_id)
    .bind(new.user_id)
    .bind(new.online_evaluator_id)
    .bind(new.cost_micro_usd)
    .bind(
        new.assertion
            .map(|assertion| sqlx::types::Json(assertion.clone())),
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(score)
}

/// Stores an online evaluation score unless the same evaluator already scored this metric on this
/// trace. The second value is false on a duplicate, so a retried job writes nothing.
///
/// # Errors
/// `DbError::NotFound` when the trace it names is in another tenant.
pub async fn insert_if_absent(
    conn: &mut PgConnection,
    new: &NewScore<'_>,
) -> Result<bool, DbError> {
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "insert into scores
           (id, org_id, project_id, run_id, trial_id, trace_id, session_id, span_id, metric, value,
            is_passed, source, reason, judge_id, user_id, online_evaluator_id, cost_micro_usd,
            assertion)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18)
         on conflict (online_evaluator_id, trace_id, metric)
           where online_evaluator_id is not null
         do nothing
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.run_id)
    .bind(new.trial_id)
    .bind(new.trace_id)
    .bind(new.session_id)
    .bind(new.span_id)
    .bind(new.metric)
    .bind(new.value)
    .bind(new.is_passed)
    .bind(source_str(new.source))
    .bind(new.reason)
    .bind(new.judge_id)
    .bind(new.user_id)
    .bind(new.online_evaluator_id)
    .bind(new.cost_micro_usd)
    .bind(
        new.assertion
            .map(|assertion| sqlx::types::Json(assertion.clone())),
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(inserted.is_some())
}

/// Stores a session score, replacing the one the same evaluator wrote on this session before, so a
/// conversation that grew keeps one verdict rather than a stack of them.
///
/// # Errors
/// A driver error.
pub async fn upsert_session(
    conn: &mut PgConnection,
    new: &NewScore<'_>,
) -> Result<ScoreRecord, DbError> {
    let score = sqlx::query_as::<_, ScoreRecord>(
        "insert into scores
           (id, org_id, project_id, run_id, trial_id, trace_id, session_id, span_id, metric, value,
            is_passed, source, reason, judge_id, user_id, online_evaluator_id, cost_micro_usd,
            assertion)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18)
         on conflict (online_evaluator_id, session_id)
           where online_evaluator_id is not null and session_id is not null
         do update set
           metric = excluded.metric,
           value = excluded.value,
           is_passed = excluded.is_passed,
           source = excluded.source,
           reason = excluded.reason,
           judge_id = excluded.judge_id,
           cost_micro_usd = excluded.cost_micro_usd,
           assertion = excluded.assertion,
           -- A rescore is a new verdict: the SLO windows must see it at the time it was made.
           created_at = now(),
           updated_at = now()
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.run_id)
    .bind(new.trial_id)
    .bind(new.trace_id)
    .bind(new.session_id)
    .bind(new.span_id)
    .bind(new.metric)
    .bind(new.value)
    .bind(new.is_passed)
    .bind(source_str(new.source))
    .bind(new.reason)
    .bind(new.judge_id)
    .bind(new.user_id)
    .bind(new.online_evaluator_id)
    .bind(new.cost_micro_usd)
    .bind(
        new.assertion
            .map(|assertion| sqlx::types::Json(assertion.clone())),
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(score)
}

/// Every score on a production trace, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list_for_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    trace_id: &str,
) -> Result<Vec<ScoreRecord>, DbError> {
    let scores = sqlx::query_as::<_, ScoreRecord>(
        "select * from scores where org_id = $1 and trace_id = $2 order by created_at, id",
    )
    .bind(org_id)
    .bind(trace_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(scores)
}

/// Every score on a production session, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list_for_session(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    session_id: &str,
) -> Result<Vec<ScoreRecord>, DbError> {
    let scores = sqlx::query_as::<_, ScoreRecord>(
        "select * from scores
         where org_id = $1 and project_id = $2 and session_id = $3
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(session_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(scores)
}

/// Every score of a run, ordered by case through its trial.
///
/// # Errors
/// A driver error.
pub async fn list_for_run(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> Result<Vec<ScoreRecord>, DbError> {
    let scores = sqlx::query_as::<_, ScoreRecord>(
        "select * from scores where org_id = $1 and run_id = $2
         order by created_at, id",
    )
    .bind(org_id)
    .bind(run_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(scores)
}

fn source_str(source: ScoreSource) -> &'static str {
    match source {
        ScoreSource::Rule => "rule",
        ScoreSource::Judge => "judge",
        ScoreSource::Human => "human",
        ScoreSource::Feedback => "feedback",
        ScoreSource::Code => "code",
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn sources_are_snake_case() {
        assert_eq!(source_str(ScoreSource::Rule), "rule");
        assert_eq!(source_str(ScoreSource::Judge), "judge");
        assert_eq!(source_str(ScoreSource::Human), "human");
        assert_eq!(source_str(ScoreSource::Feedback), "feedback");
        assert_eq!(source_str(ScoreSource::Code), "code");
    }
}

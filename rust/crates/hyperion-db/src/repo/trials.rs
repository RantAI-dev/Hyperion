//! Trials: one target call per case and repetition, with the scores it earned.
use hyperion_core::{Score, ScoreSource, TargetOutput};
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::run::Trial;
use crate::repo::scores;

/// What a finished trial carries; its scores are written in the same call.
pub struct NewTrial<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub run_id: Uuid,
    pub case_key: &'a str,
    pub index: u32,
    pub output: Option<&'a TargetOutput>,
    pub is_passed: bool,
    pub error: Option<&'a str>,
    pub latency_ms: Option<i64>,
    pub cost_micro_usd: Option<i64>,
    pub judge_cost_micro_usd: Option<i64>,
    pub trace_id: Option<&'a str>,
    /// The judge that scored this trial, when one ran; a rule score never names a judge.
    pub judge_id: Option<Uuid>,
    pub scores: &'a [Score],
}

/// Inserts a trial and its scores.
///
/// # Errors
/// `DbError::Conflict` when the same case and index was already written for the run.
pub async fn insert(conn: &mut PgConnection, trial: NewTrial<'_>) -> Result<Trial, DbError> {
    let row = sqlx::query_as::<_, Trial>(
        "insert into trials
           (id, org_id, project_id, run_id, case_key, index, output, is_passed, error,
            latency_ms, cost_micro_usd, judge_cost_micro_usd, trace_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(trial.org_id)
    .bind(trial.project_id)
    .bind(trial.run_id)
    .bind(trial.case_key)
    .bind(i32::try_from(trial.index).unwrap_or(i32::MAX))
    .bind(trial.output.map(Json))
    .bind(trial.is_passed)
    .bind(trial.error)
    .bind(trial.latency_ms)
    .bind(trial.cost_micro_usd)
    .bind(trial.judge_cost_micro_usd)
    .bind(trial.trace_id)
    .fetch_one(&mut *conn)
    .await?;

    for score in trial.scores {
        scores::insert(
            &mut *conn,
            &scores::NewScore {
                org_id: trial.org_id,
                project_id: trial.project_id,
                run_id: Some(trial.run_id),
                trial_id: Some(row.id),
                trace_id: None,
                session_id: None,
                span_id: None,
                metric: &score.metric,
                value: score.value,
                is_passed: score.is_passed,
                source: score.source,
                reason: score.reason.as_deref(),
                judge_id: if score.source == ScoreSource::Judge {
                    trial.judge_id
                } else {
                    None
                },
                user_id: None,
                online_evaluator_id: None,
                cost_micro_usd: score.cost_micro_usd.map(|cost| cost.0),
                assertion: Some(&score.assertion),
            },
        )
        .await?;
    }
    Ok(row)
}

/// Inserts a trial and its scores unless that (run, case, index) already exists. The second value
/// is `None` on a duplicate, so a retried job does not write the scores twice either.
///
/// # Errors
/// A driver error.
pub async fn insert_or_ignore(
    conn: &mut PgConnection,
    trial: NewTrial<'_>,
) -> Result<Option<Trial>, DbError> {
    let row = sqlx::query_as::<_, Trial>(
        "insert into trials
           (id, org_id, project_id, run_id, case_key, index, output, is_passed, error,
            latency_ms, cost_micro_usd, judge_cost_micro_usd, trace_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         on conflict (run_id, case_key, index) do nothing
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(trial.org_id)
    .bind(trial.project_id)
    .bind(trial.run_id)
    .bind(trial.case_key)
    .bind(i32::try_from(trial.index).unwrap_or(i32::MAX))
    .bind(trial.output.map(Json))
    .bind(trial.is_passed)
    .bind(trial.error)
    .bind(trial.latency_ms)
    .bind(trial.cost_micro_usd)
    .bind(trial.judge_cost_micro_usd)
    .bind(trial.trace_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else { return Ok(None) };

    for score in trial.scores {
        scores::insert(
            &mut *conn,
            &scores::NewScore {
                org_id: trial.org_id,
                project_id: trial.project_id,
                run_id: Some(trial.run_id),
                trial_id: Some(row.id),
                trace_id: None,
                session_id: None,
                span_id: None,
                metric: &score.metric,
                value: score.value,
                is_passed: score.is_passed,
                source: score.source,
                reason: score.reason.as_deref(),
                judge_id: if score.source == ScoreSource::Judge {
                    trial.judge_id
                } else {
                    None
                },
                user_id: None,
                online_evaluator_id: None,
                cost_micro_usd: score.cost_micro_usd.map(|cost| cost.0),
                assertion: Some(&score.assertion),
            },
        )
        .await?;
    }
    Ok(Some(row))
}

/// A run's trials, ordered by case and repetition.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> Result<Vec<Trial>, DbError> {
    let trials = sqlx::query_as::<_, Trial>(
        "select * from trials where org_id = $1 and run_id = $2 order by case_key, index",
    )
    .bind(org_id)
    .bind(run_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(trials)
}

/// Only the trials with the given ids: enough for a scan detail that joins findings to their
/// transcripts without paging through a whole run.
pub async fn list_by_ids(
    conn: &mut PgConnection,
    org_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<Trial>, DbError> {
    let trials = sqlx::query_as::<_, Trial>(
        "select * from trials where org_id = $1 and id = any($2) order by case_key, index",
    )
    .bind(org_id)
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(trials)
}

/// One trial with the scores that point at it.
///
/// # Errors
/// `DbError::NotFound` when the trial is not this tenant's.
pub async fn index(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<(Trial, Vec<crate::models::run::ScoreRecord>), DbError> {
    let trial = sqlx::query_as::<_, Trial>("select * from trials where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(DbError::NotFound)?;
    let scores = sqlx::query_as::<_, crate::models::run::ScoreRecord>(
        "select * from scores where org_id = $1 and trial_id = $2 order by metric, id",
    )
    .bind(org_id)
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    Ok((trial, scores))
}

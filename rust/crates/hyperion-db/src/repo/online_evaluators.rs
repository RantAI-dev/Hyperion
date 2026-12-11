//! Online evaluators: the assertions that score a sampled share of production traces.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::OnlineEvaluator;

/// The project's enabled evaluators, oldest first so scoring order is stable.
///
/// # Errors
/// A driver error.
pub async fn list_enabled(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<OnlineEvaluator>, DbError> {
    let evaluators = sqlx::query_as::<_, OnlineEvaluator>(
        "select * from online_evaluators
         where org_id = $1 and project_id = $2 and is_enabled
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(evaluators)
}

/// What a new evaluator carries.
pub struct NewOnlineEvaluator<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub name: &'a str,
    pub assertion: &'a Value,
    pub sample_rate: f64,
    pub filter: &'a Value,
    pub judge_id: Option<Uuid>,
    pub scope: &'a str,
    pub session_idle_minutes: i32,
    pub is_enabled: bool,
}

/// What an update may change; `None` leaves a field alone.
pub struct OnlineEvaluatorUpdate<'a> {
    pub name: Option<&'a str>,
    pub assertion: Option<&'a Value>,
    pub sample_rate: Option<f64>,
    pub filter: Option<&'a Value>,
    /// Set to `Some(None)` to clear the judge, `Some(Some(id))` to point at one.
    pub judge_id: Option<Option<Uuid>>,
    pub scope: Option<&'a str>,
    pub session_idle_minutes: Option<i32>,
    pub is_enabled: Option<bool>,
}

/// One page of a project's evaluators, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<OnlineEvaluator>, DbError> {
    let rows = sqlx::query_as::<_, OnlineEvaluator>(
        "select * from online_evaluators
         where org_id = $1 and project_id = $2
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Finds one evaluator of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<OnlineEvaluator>, DbError> {
    let row = sqlx::query_as::<_, OnlineEvaluator>(
        "select * from online_evaluators where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// Inserts one evaluator.
///
/// # Errors
/// A driver error.
pub async fn create(
    conn: &mut PgConnection,
    new: &NewOnlineEvaluator<'_>,
) -> Result<OnlineEvaluator, DbError> {
    let row = sqlx::query_as::<_, OnlineEvaluator>(
        "insert into online_evaluators
           (id, org_id, project_id, name, assertion, sample_rate, filter, judge_id, scope,
            session_idle_minutes, is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.name)
    .bind(new.assertion)
    .bind(new.sample_rate)
    .bind(new.filter)
    .bind(new.judge_id)
    .bind(new.scope)
    .bind(new.session_idle_minutes)
    .bind(new.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row)
}

/// Updates the editable fields.
///
/// # Errors
/// `DbError::NotFound` when the evaluator is not this tenant's.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &OnlineEvaluatorUpdate<'_>,
) -> Result<OnlineEvaluator, DbError> {
    let row = sqlx::query_as::<_, OnlineEvaluator>(
        "update online_evaluators set
           name = coalesce($3::text, name),
           assertion = coalesce($4::jsonb, assertion),
           sample_rate = coalesce($5::float8, sample_rate),
           filter = coalesce($6::jsonb, filter),
           judge_id = case when $7 then $8::uuid else judge_id end,
           scope = coalesce($9::text, scope),
           session_idle_minutes = coalesce($10::integer, session_idle_minutes),
           is_enabled = coalesce($11::bool, is_enabled),
           updated_at = now()
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.name)
    .bind(update.assertion)
    .bind(update.sample_rate)
    .bind(update.filter)
    .bind(update.judge_id.is_some())
    .bind(update.judge_id.flatten())
    .bind(update.scope)
    .bind(update.session_idle_minutes)
    .bind(update.is_enabled)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(row)
}

/// Deletes one evaluator.
///
/// # Errors
/// `DbError::NotFound` when the evaluator is not this tenant's.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<(), DbError> {
    let result = sqlx::query("delete from online_evaluators where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    if result.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

/// The orgs and projects with at least one enabled session evaluator, across tenants, for the
/// scheduler.
///
/// # Errors
/// A driver error.
pub async fn projects_with_session_evaluators(
    conn: &mut PgConnection,
) -> Result<Vec<(Uuid, Uuid)>, DbError> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        "select org_id, project_id from hyperion_projects_with_session_evaluators()",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Sessions with a session evaluator that is due and has not scored the conversation as it now
/// stands. A session becomes due when its newest trace is older than that evaluator's idle window;
/// it becomes due again when a newer trace arrives after its last score.
///
/// # Errors
/// A driver error.
pub async fn due_sessions(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<String>, DbError> {
    let sessions = sqlx::query_scalar::<_, String>(
        "with sessions as (
           select session_id, max(started_at) as last_at
           from traces
           where org_id = $1 and project_id = $2 and session_id is not null
           group by session_id
         )
         select distinct s.session_id
         from sessions s
         join online_evaluators e
           on e.org_id = $1 and e.project_id = $2 and e.is_enabled and e.scope = 'session'
          and s.last_at < now() - make_interval(mins => e.session_idle_minutes)
         left join scores sc
           on sc.org_id = $1 and sc.project_id = $2 and sc.session_id = s.session_id
          and sc.online_evaluator_id = e.id
         where sc.id is null or s.last_at > sc.updated_at
         order by s.session_id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(sessions)
}

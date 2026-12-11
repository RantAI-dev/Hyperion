//! Service-level objectives and the alerts they fire.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::{AlertWithSlo, Slo};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new SLO needs.
pub struct NewSlo<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Option<Uuid>,
    pub name: &'a str,
    pub indicator: &'a str,
    pub comparator: &'a str,
    pub objective: f64,
    pub window_minutes: i32,
    pub is_enabled: bool,
}

/// The fields an update may change.
pub struct SloUpdate<'a> {
    pub target_id: Option<Uuid>,
    pub name: &'a str,
    pub indicator: &'a str,
    pub comparator: &'a str,
    pub objective: f64,
    pub window_minutes: i32,
    pub is_enabled: bool,
}

/// Creates an SLO.
///
/// # Errors
/// A driver error.
pub async fn create(conn: &mut PgConnection, new: &NewSlo<'_>) -> Result<Slo, DbError> {
    let slo = sqlx::query_as::<_, Slo>(
        "insert into slos
           (id, org_id, project_id, target_id, name, indicator, comparator, objective,
            window_minutes, is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.target_id)
    .bind(new.name)
    .bind(new.indicator)
    .bind(new.comparator)
    .bind(new.objective)
    .bind(new.window_minutes)
    .bind(new.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(slo)
}

/// Finds one SLO of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Option<Slo>, DbError> {
    let slo = sqlx::query_as::<_, Slo>("select * from slos where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(slo)
}

/// One page of a project's SLOs, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Slo>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Slo>(
        "select * from slos
         where org_id = $1 and project_id = $2
           and ($3::timestamptz is null or (created_at, id) < ($3, $4::uuid))
         order by created_at desc, id desc
         limit $5",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |slo| Cursor {
        created_at: slo.created_at,
        id: slo.id,
    }))
}

/// Replaces an SLO's editable fields.
///
/// # Errors
/// `DbError::NotFound` when the SLO is not this tenant's.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &SloUpdate<'_>,
) -> Result<Slo, DbError> {
    let slo = sqlx::query_as::<_, Slo>(
        "update slos
         set target_id = $3, name = $4, indicator = $5, comparator = $6, objective = $7,
             window_minutes = $8, is_enabled = $9
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.target_id)
    .bind(update.name)
    .bind(update.indicator)
    .bind(update.comparator)
    .bind(update.objective)
    .bind(update.window_minutes)
    .bind(update.is_enabled)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(slo)
}

/// Deletes an SLO and its alerts; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from slos where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// One page of a project's alerts, newest first, each with its SLO name.
///
/// # Errors
/// A driver error.
pub async fn alerts(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    state: Option<&str>,
    request: &PageRequest,
) -> Result<Page<AlertWithSlo>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, AlertWithSlo>(
        "select a.id, a.org_id, a.project_id, a.slo_id, a.state, a.value, a.is_value_partial,
                a.fired_at, a.resolved_at, a.created_at, a.updated_at, s.name as slo_name
         from alerts a join slos s on s.id = a.slo_id
         where a.org_id = $1 and a.project_id = $2
           and ($3::text is null or a.state = $3)
           and ($4::timestamptz is null or (a.fired_at, a.id) < ($4, $5::uuid))
         order by a.fired_at desc, a.id desc
         limit $6",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(state)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |alert| Cursor {
        created_at: alert.fired_at,
        id: alert.id,
    }))
}

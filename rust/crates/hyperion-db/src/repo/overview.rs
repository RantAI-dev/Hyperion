//! The aggregates one overview screen needs, each section in one query so a page with many
//! targets does not make a query per target.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::run::Run;
use crate::models::target::TargetVersion;

/// The newest version of every target in the project, one row per target.
///
/// # Errors
/// A driver error.
pub async fn latest_versions(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<TargetVersion>, DbError> {
    let rows = sqlx::query_as::<_, TargetVersion>(
        "select distinct on (target_id) *
         from target_versions
         where org_id = $1 and project_id = $2
         order by target_id, version desc",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The latest and the previous run of every target, newest first.
///
/// # Errors
/// A driver error.
pub async fn latest_runs(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<Run>, DbError> {
    let rows = sqlx::query_as::<_, Run>(
        "select * from (
           select *, row_number() over (
             partition by target_id order by created_at desc, id desc
           ) as rank
           from runs
           where org_id = $1 and project_id = $2
         ) ranked
         where rank <= 2
         order by target_id, created_at desc, id desc",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Firing alerts of the project, by the target their SLO watches (`None` is project-wide).
///
/// # Errors
/// A driver error.
pub async fn open_alerts_by_target(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<(Option<Uuid>, i64)>, DbError> {
    let rows = sqlx::query_as::<_, (Option<Uuid>, i64)>(
        "select s.target_id, count(*)::bigint
         from alerts a join slos s on s.org_id = a.org_id and s.id = a.slo_id
         where a.org_id = $1 and a.project_id = $2 and a.state = 'firing'
         group by s.target_id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

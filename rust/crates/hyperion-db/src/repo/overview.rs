//! The aggregates one overview screen needs, each section in one query so a page with many
//! targets does not make a query per target.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::run::Run;
use crate::models::target::{Target, TargetVersion};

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

/// Every live target in the project, newest first, with no page cap: the overview must not drop a
/// target merely because a project has more than one page of them.
///
/// # Errors
/// A driver error.
pub async fn targets(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<Target>, DbError> {
    let rows = sqlx::query_as::<_, Target>(
        "select * from targets
         where org_id = $1 and project_id = $2 and not is_archived
         order by created_at desc, id desc",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The names a run view embeds, for many runs in one query. `None` on a broken join so the view
/// can still be built rather than failing the page.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RunNameRow {
    pub run_id: Uuid,
    pub suite_key: Option<String>,
    pub suite_name: Option<String>,
    pub target_key: Option<String>,
    pub target_name: Option<String>,
    pub version: Option<i32>,
    pub label: Option<String>,
}

/// The suite, target and version names of `run_ids`, joined in one read.
///
/// # Errors
/// A driver error.
pub async fn run_names(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    run_ids: &[Uuid],
) -> Result<Vec<RunNameRow>, DbError> {
    if run_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, RunNameRow>(
        "select r.id as run_id,
                s.key as suite_key, s.name as suite_name,
                t.key as target_key, t.name as target_name,
                v.version as version, v.label as label
         from runs r
         left join suites s on s.id = r.suite_id
         left join targets t on t.id = r.target_id
         left join target_versions v on v.id = r.target_version_id
         where r.org_id = $1 and r.project_id = $2 and r.id = any($3)
         order by r.id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(run_ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

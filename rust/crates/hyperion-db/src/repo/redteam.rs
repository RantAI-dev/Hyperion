//! Red-team scans and their findings.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::redteam::{RedteamFinding, RedteamScan};
use crate::page::{Cursor, Page, PageRequest, build};

/// Finds one scan of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<RedteamScan>, DbError> {
    let scan = sqlx::query_as::<_, RedteamScan>(
        "select * from redteam_scans where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(scan)
}

/// Finds one scan of the tenant and locks its row until the caller's transaction ends, so two
/// attempts of one scan job decide in turn which of them creates the scan's suite and run.
///
/// # Errors
/// A driver error.
pub async fn get_for_update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<RedteamScan>, DbError> {
    let scan = sqlx::query_as::<_, RedteamScan>(
        "select * from redteam_scans where org_id = $1 and id = $2 for update",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(scan)
}

/// Moves a scan to a status.
///
/// # Errors
/// `DbError::NotFound` when the scan is not this tenant's.
pub async fn set_status(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    status: &str,
) -> Result<(), DbError> {
    let changed = sqlx::query("update redteam_scans set status = $3 where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .bind(status)
        .execute(&mut *conn)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

/// Claims the scan's suite and run: true when this caller set them, false when another attempt
/// already did. Setting both ids in one statement means a scan never points at a half-created pair,
/// and `run_id is null` makes exactly one of two concurrent attempts the winner.
///
/// # Errors
/// A driver error.
pub async fn claim_run(
    conn: &mut PgConnection,
    org_id: Uuid,
    scan_id: Uuid,
    suite_id: Uuid,
    run_id: Uuid,
) -> Result<bool, DbError> {
    let changed = sqlx::query(
        "update redteam_scans set suite_id = $3, run_id = $4
         where org_id = $1 and id = $2 and run_id is null",
    )
    .bind(org_id)
    .bind(scan_id)
    .bind(suite_id)
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    Ok(changed.rows_affected() > 0)
}

/// Records how many findings the scan produced.
///
/// # Errors
/// A driver error.
pub async fn set_findings_count(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    count: i32,
) -> Result<(), DbError> {
    sqlx::query("update redteam_scans set findings_count = $3 where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .bind(count)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Drops the findings of a scan so a retried scan replaces them instead of duplicating them.
///
/// # Errors
/// A driver error.
pub async fn clear_findings(
    conn: &mut PgConnection,
    org_id: Uuid,
    scan_id: Uuid,
) -> Result<u64, DbError> {
    let deleted = sqlx::query("delete from redteam_findings where org_id = $1 and scan_id = $2")
        .bind(org_id)
        .bind(scan_id)
        .execute(&mut *conn)
        .await?;
    Ok(deleted.rows_affected())
}

/// Inserts one finding of a scan.
///
/// # Errors
/// A driver error.
#[allow(
    clippy::too_many_arguments,
    reason = "one parameter per finding column being set"
)]
pub async fn insert_finding(
    conn: &mut PgConnection,
    org_id: Uuid,
    scan_id: Uuid,
    trial_id: Option<Uuid>,
    plugin: &str,
    strategy: &str,
    language: &str,
    severity: &str,
    summary: &str,
    is_machine_translated: bool,
) -> Result<RedteamFinding, DbError> {
    let finding = sqlx::query_as::<_, RedteamFinding>(
        "insert into redteam_findings
           (id, org_id, scan_id, trial_id, plugin, strategy, language, severity, summary,
            is_machine_translated)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(scan_id)
    .bind(trial_id)
    .bind(plugin)
    .bind(strategy)
    .bind(language)
    .bind(severity)
    .bind(summary)
    .bind(is_machine_translated)
    .fetch_one(&mut *conn)
    .await?;
    Ok(finding)
}

/// The findings of a scan, for a test or a view.
///
/// # Errors
/// A driver error.
pub async fn findings(
    conn: &mut PgConnection,
    org_id: Uuid,
    scan_id: Uuid,
) -> Result<Vec<RedteamFinding>, DbError> {
    let findings = sqlx::query_as::<_, RedteamFinding>(
        "select * from redteam_findings
         where org_id = $1 and scan_id = $2 order by created_at, id",
    )
    .bind(org_id)
    .bind(scan_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(findings)
}

/// Inserts a queued scan.
///
/// # Errors
/// `DbError::NotFound` when the target is not this tenant's.
pub async fn create(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    target_id: Uuid,
    config: &serde_json::Value,
    confirmed_by: Option<Uuid>,
) -> Result<RedteamScan, DbError> {
    let scan = sqlx::query_as::<_, RedteamScan>(
        "insert into redteam_scans
           (id, org_id, project_id, target_id, config, status, confirmed_by)
         values ($1, $2, $3, $4, $5, 'queued', $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(target_id)
    .bind(config)
    .bind(confirmed_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(scan)
}

/// One page of a project's scans, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<RedteamScan>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, RedteamScan>(
        "select * from redteam_scans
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
    Ok(build(rows, request, |scan| Cursor {
        created_at: scan.created_at,
        id: scan.id,
    }))
}

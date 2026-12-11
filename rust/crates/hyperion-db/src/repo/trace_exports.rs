//! S3-compatible export destinations and the rows one export window reads.
//!
//! The watermark update is a compare-and-set on the window start: a slow upload that finishes after
//! a newer one cannot move the watermark backwards, and a retry of the same window is harmless.
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::export::TraceExportDestination;
use crate::models::trace::{Span, Trace};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new destination needs.
pub struct NewDestination<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub endpoint: &'a str,
    pub region: &'a str,
    pub bucket: &'a str,
    pub prefix: &'a str,
    pub access_key_id_ciphertext: &'a [u8],
    pub secret_access_key_ciphertext: &'a [u8],
    pub credential_hint: &'a str,
    pub path_style: bool,
    pub schedule: &'a str,
    pub is_enabled: bool,
    /// The start of the first unexported window, already aligned to the schedule.
    pub watermark: DateTime<Utc>,
}

/// The fields an update may change. The watermark is not one: only an export moves it.
pub struct DestinationUpdate<'a> {
    pub endpoint: &'a str,
    pub region: &'a str,
    pub bucket: &'a str,
    pub prefix: &'a str,
    pub access_key_id_ciphertext: &'a [u8],
    pub secret_access_key_ciphertext: &'a [u8],
    pub credential_hint: &'a str,
    pub path_style: bool,
    pub schedule: &'a str,
    pub is_enabled: bool,
}

/// Creates a destination.
///
/// # Errors
/// A driver error.
pub async fn create(
    conn: &mut PgConnection,
    new: &NewDestination<'_>,
) -> Result<TraceExportDestination, DbError> {
    let destination = sqlx::query_as::<_, TraceExportDestination>(
        "insert into trace_export_destinations
           (id, org_id, project_id, endpoint, region, bucket, prefix,
            access_key_id_ciphertext, secret_access_key_ciphertext, credential_hint, path_style,
            schedule, is_enabled, watermark)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.endpoint)
    .bind(new.region)
    .bind(new.bucket)
    .bind(new.prefix)
    .bind(new.access_key_id_ciphertext)
    .bind(new.secret_access_key_ciphertext)
    .bind(new.credential_hint)
    .bind(new.path_style)
    .bind(new.schedule)
    .bind(new.is_enabled)
    .bind(new.watermark)
    .fetch_one(&mut *conn)
    .await?;
    Ok(destination)
}

/// Finds one destination of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<TraceExportDestination>, DbError> {
    let destination = sqlx::query_as::<_, TraceExportDestination>(
        "select * from trace_export_destinations where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(destination)
}

/// One page of a project's destinations, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<TraceExportDestination>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, TraceExportDestination>(
        "select * from trace_export_destinations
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
    Ok(build(rows, request, |destination| Cursor {
        created_at: destination.created_at,
        id: destination.id,
    }))
}

/// Every enabled destination of a project, oldest first, for the scheduler.
///
/// # Errors
/// A driver error.
pub async fn enabled(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<TraceExportDestination>, DbError> {
    let rows = sqlx::query_as::<_, TraceExportDestination>(
        "select * from trace_export_destinations
         where org_id = $1 and project_id = $2 and is_enabled
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The org and project of every enabled destination, across tenants, for the scheduler.
///
/// # Errors
/// A driver error.
pub async fn projects_with_destinations(
    conn: &mut PgConnection,
) -> Result<Vec<(Uuid, Uuid)>, DbError> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        "select org_id, project_id from hyperion_projects_with_trace_exports()",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Replaces every field an update may change; false when the row is gone.
///
/// # Errors
/// A driver error.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    fields: &DestinationUpdate<'_>,
) -> Result<Option<TraceExportDestination>, DbError> {
    let destination = sqlx::query_as::<_, TraceExportDestination>(
        "update trace_export_destinations set
           endpoint = $3, region = $4, bucket = $5, prefix = $6,
           access_key_id_ciphertext = $7, secret_access_key_ciphertext = $8,
           credential_hint = $9, path_style = $10, schedule = $11, is_enabled = $12,
           updated_at = now()
         where org_id = $1 and id = $2
         returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(fields.endpoint)
    .bind(fields.region)
    .bind(fields.bucket)
    .bind(fields.prefix)
    .bind(fields.access_key_id_ciphertext)
    .bind(fields.secret_access_key_ciphertext)
    .bind(fields.credential_hint)
    .bind(fields.path_style)
    .bind(fields.schedule)
    .bind(fields.is_enabled)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(destination)
}

/// Deletes a destination; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from trace_export_destinations where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Moves the watermark from `window_start` to `window_end` after both objects uploaded. A row whose
/// watermark already moved is left alone, so a late completion cannot export a window twice or
/// rewind progress. True when this call moved it.
///
/// # Errors
/// A driver error.
pub async fn mark_exported(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    exported_at: DateTime<Utc>,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update trace_export_destinations
         set watermark = $4, last_exported_at = $5, last_error = null, updated_at = now()
         where org_id = $1 and id = $2 and watermark = $3",
    )
    .bind(org_id)
    .bind(id)
    .bind(window_start)
    .bind(window_end)
    .bind(exported_at)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Records the short fixed sentence the UI shows after the queue gave up. The watermark stays
/// where it was, so the window is tried again when the destination is reachable. False when the
/// destination was deleted meanwhile.
///
/// # Errors
/// A driver error.
pub async fn record_error(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    error: &str,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update trace_export_destinations set last_error = $3, updated_at = now()
         where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .bind(error)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// One keyset page of the traces stored in `[from, to)`, oldest first. `after` is the `(created_at,
/// id)` of the last row the caller read; pass both or neither. A window is streamed page by page,
/// so the export never holds a whole window in memory.
///
/// # Errors
/// A driver error.
pub async fn traces_page(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<Trace>, DbError> {
    let (after_at, after_id) = after.map_or((None, None), |(at, id)| (Some(at), Some(id)));
    let rows = sqlx::query_as::<_, Trace>(
        "select * from traces
         where org_id = $1 and project_id = $2 and created_at >= $3 and created_at < $4
           and ($5::timestamptz is null or (created_at, id) > ($5, $6::uuid))
         order by created_at, id
         limit $7",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(from)
    .bind(to)
    .bind(after_at)
    .bind(after_id)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// One keyset page of the spans stored in `[from, to)`, oldest first.
///
/// # Errors
/// A driver error.
pub async fn spans_page(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<Span>, DbError> {
    let (after_at, after_id) = after.map_or((None, None), |(at, id)| (Some(at), Some(id)));
    let rows = sqlx::query_as::<_, Span>(
        "select * from spans
         where org_id = $1 and project_id = $2 and created_at >= $3 and created_at < $4
           and ($5::timestamptz is null or (created_at, id) > ($5, $6::uuid))
         order by created_at, id
         limit $7",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(from)
    .bind(to)
    .bind(after_at)
    .bind(after_id)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

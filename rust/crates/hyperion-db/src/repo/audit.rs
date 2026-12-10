//! The audit log: who did what, to what, and when.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::ops::AuditEvent;
use crate::page::{Cursor, Page, PageRequest, build};

/// One entry of the audit log.
pub struct NewAuditEvent<'a> {
    pub org_id: Uuid,
    pub project_id: Option<Uuid>,
    /// `user`, `api_key`, `embed` or `system`.
    pub actor_type: &'a str,
    pub actor_id: Option<&'a str>,
    /// `<noun>.<verb in the past tense>`, for example `suite.updated`.
    pub action: &'a str,
    pub resource_type: &'a str,
    pub resource_id: Option<&'a str>,
    pub data: &'a Value,
}

/// Appends an entry.
///
/// # Errors
/// A driver error.
pub async fn record(
    conn: &mut PgConnection,
    event: &NewAuditEvent<'_>,
) -> Result<AuditEvent, DbError> {
    let audit = sqlx::query_as::<_, AuditEvent>(
        "insert into audit_events
           (id, org_id, project_id, actor_type, actor_id, action, resource_type, resource_id, data)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(event.org_id)
    .bind(event.project_id)
    .bind(event.actor_type)
    .bind(event.actor_id)
    .bind(event.action)
    .bind(event.resource_type)
    .bind(event.resource_id)
    .bind(event.data)
    .fetch_one(&mut *conn)
    .await?;
    Ok(audit)
}

/// One page of the org's audit log, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    request: &PageRequest,
) -> Result<Page<AuditEvent>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, AuditEvent>(
        "select * from audit_events
         where org_id = $1
           and ($2::timestamptz is null or (created_at, id) < ($2, $3::uuid))
         order by created_at desc, id desc
         limit $4",
    )
    .bind(org_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |event| Cursor {
        created_at: event.created_at,
        id: event.id,
    }))
}

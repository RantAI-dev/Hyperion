//! Webhooks: the endpoints a project wants events delivered to.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::Webhook;

/// Every enabled webhook of the project subscribed to `event_type`, oldest first.
///
/// # Errors
/// A driver error.
pub async fn enabled_for_event(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    event_type: &str,
) -> Result<Vec<Webhook>, DbError> {
    let rows = sqlx::query_as::<_, Webhook>(
        "select * from webhooks
         where org_id = $1 and project_id = $2 and is_enabled and $3 = any(event_types)
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(event_type)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

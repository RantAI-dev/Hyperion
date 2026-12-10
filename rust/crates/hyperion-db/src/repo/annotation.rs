//! Annotation queues and items: feedback and low scores waiting for a person's label.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;

/// The project's default queue, created on demand. A queue named `Default` wins when it exists;
/// otherwise the oldest queue is the default, so a project that renamed its only queue still gets
/// its feedback items somewhere a person will look.
///
/// # Errors
/// A driver error.
pub async fn default_queue(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Uuid, DbError> {
    let existing = sqlx::query_scalar::<_, Uuid>(
        "select id from annotation_queues
         where org_id = $1 and project_id = $2
         order by (name = 'Default') desc, created_at, id
         limit 1",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into annotation_queues (id, org_id, project_id, name, description)
         values ($1, $2, $3, 'Default', 'Feedback and low-scoring traces that need a human label.')
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(id)
}

/// Queues one trace for annotation.
///
/// # Errors
/// A driver error.
pub async fn enqueue_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    trace_id: &str,
    origin: &serde_json::Value,
) -> Result<Uuid, DbError> {
    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into annotation_items (id, org_id, queue_id, trace_id, origin)
         values ($1, $2, $3, $4, $5) returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(queue_id)
    .bind(trace_id)
    .bind(origin)
    .fetch_one(&mut *conn)
    .await?;
    Ok(id)
}

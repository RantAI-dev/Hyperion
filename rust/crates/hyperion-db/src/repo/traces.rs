//! Reads of ingested production traces that the library and playground endpoints need.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;

/// The part of a trace a replay needs.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TraceInput {
    pub id: Uuid,
    pub input: Option<String>,
}

/// Finds a trace by its wire id within a project.
///
/// # Errors
/// A driver error.
pub async fn input_by_trace_id(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    trace_id: &str,
) -> Result<Option<TraceInput>, DbError> {
    let trace = sqlx::query_as::<_, TraceInput>(
        "select id, input from traces
         where org_id = $1 and project_id = $2 and trace_id = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(trace)
}

//! Judges: the model graders a suite or an online evaluator can point at.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;

/// True when the judge exists in this project.
///
/// # Errors
/// A driver error.
pub async fn exists_in_project(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    id: Uuid,
) -> Result<bool, DbError> {
    let exists = sqlx::query_scalar::<_, bool>(
        "select exists (
           select 1 from judges where org_id = $1 and project_id = $2 and id = $3
         )",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(exists)
}

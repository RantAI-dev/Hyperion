//! Online evaluators: the assertions that score a sampled share of production traces.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::OnlineEvaluator;

/// The project's enabled evaluators, oldest first so scoring order is stable.
///
/// # Errors
/// A driver error.
pub async fn list_enabled(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<OnlineEvaluator>, DbError> {
    let evaluators = sqlx::query_as::<_, OnlineEvaluator>(
        "select * from online_evaluators
         where org_id = $1 and project_id = $2 and is_enabled
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(evaluators)
}

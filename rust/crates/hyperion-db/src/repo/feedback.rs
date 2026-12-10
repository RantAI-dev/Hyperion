//! Feedback people leave on a production trace.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::trace::Feedback;

/// What one feedback entry carries.
pub struct NewFeedback<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub trace_id: &'a str,
    /// `1` or `-1`.
    pub value: i16,
    pub comment: Option<&'a str>,
    pub external_user_id: Option<&'a str>,
}

/// Stores one feedback entry. A signed-in host user has one entry per trace: posting again
/// updates the value and comment instead of adding a row. Feedback without an `externalUserId`
/// (an anonymous reviewer) always inserts, because there is no identity to deduplicate on.
///
/// # Errors
/// A driver error.
pub async fn create(conn: &mut PgConnection, new: &NewFeedback<'_>) -> Result<Feedback, DbError> {
    let query = match new.external_user_id {
        Some(_) => {
            "insert into feedback
               (id, org_id, project_id, trace_id, value, comment, external_user_id)
             values ($1, $2, $3, $4, $5, $6, $7)
             on conflict (project_id, trace_id, external_user_id)
               where external_user_id is not null
             do update set value = excluded.value, comment = excluded.comment, updated_at = now()
             returning *"
        }
        None => {
            "insert into feedback
               (id, org_id, project_id, trace_id, value, comment, external_user_id)
             values ($1, $2, $3, $4, $5, $6, $7) returning *"
        }
    };
    let feedback = sqlx::query_as::<_, Feedback>(query)
        .bind(Uuid::now_v7())
        .bind(new.org_id)
        .bind(new.project_id)
        .bind(new.trace_id)
        .bind(new.value)
        .bind(new.comment)
        .bind(new.external_user_id)
        .fetch_one(&mut *conn)
        .await?;
    Ok(feedback)
}

/// Every feedback entry on one trace, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list_for_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    trace_id: &str,
) -> Result<Vec<Feedback>, DbError> {
    let rows = sqlx::query_as::<_, Feedback>(
        "select * from feedback where org_id = $1 and trace_id = $2 order by created_at, id",
    )
    .bind(org_id)
    .bind(trace_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// How many thumbs-down the project received in the last `minutes`.
///
/// # Errors
/// A driver error.
pub async fn count_negative_recent(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    minutes: i32,
) -> Result<i64, DbError> {
    let count = sqlx::query_scalar::<_, i64>(
        "select count(*)::bigint from feedback
         where org_id = $1 and project_id = $2 and value = -1
           and created_at >= now() - make_interval(mins => $3)",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(minutes)
    .fetch_one(&mut *conn)
    .await?;
    Ok(count)
}

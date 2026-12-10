//! Login sessions: opaque tokens, stored only as a hash.
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::Session;

/// Stores a session for a user.
///
/// # Errors
/// `DbError::NotFound` when the user does not exist.
pub async fn create(
    conn: &mut PgConnection,
    user_id: Uuid,
    token_hash: &str,
    expires_at: DateTime<Utc>,
    user_agent: &str,
) -> Result<Session, DbError> {
    let session = sqlx::query_as::<_, Session>(
        "insert into sessions (id, user_id, token_hash, expires_at, user_agent)
         values ($1, $2, $3, $4, $5) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(user_id)
    .bind(token_hash)
    .bind(expires_at)
    .bind(user_agent)
    .fetch_one(&mut *conn)
    .await?;
    Ok(session)
}

/// Finds a live session by the hash of its token; expired sessions are not returned.
///
/// # Errors
/// A driver error.
pub async fn by_token_hash(
    conn: &mut PgConnection,
    token_hash: &str,
) -> Result<Option<Session>, DbError> {
    let session = sqlx::query_as::<_, Session>(
        "select * from sessions where token_hash = $1 and expires_at > now()",
    )
    .bind(token_hash)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(session)
}

/// Deletes one session (sign-out).
///
/// # Errors
/// A driver error.
pub async fn delete(conn: &mut PgConnection, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from sessions where id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Pushes a session's deadline forward on use (sliding expiry).
///
/// # Errors
/// A driver error.
pub async fn extend(
    conn: &mut PgConnection,
    id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<bool, DbError> {
    let result = sqlx::query("update sessions set expires_at = $2 where id = $1")
        .bind(id)
        .bind(expires_at)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Deletes every expired session; returns how many went.
///
/// # Errors
/// A driver error.
pub async fn delete_expired(conn: &mut PgConnection) -> Result<u64, DbError> {
    let result = sqlx::query("delete from sessions where expires_at <= now()")
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected())
}

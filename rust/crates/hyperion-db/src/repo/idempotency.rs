//! Idempotency keys: a request reserves a key before it runs, then stores the response. A repeat
//! with the same key and body replays the response; one with another body is a conflict.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::ops::IdempotencyKey;

/// What a `begin` found or created.
#[derive(Debug)]
pub enum Begin {
    /// This caller owns the key and may run the handler.
    Reserved,
    /// The handler already finished with this body; replay its response.
    Replay { status: i32, body: Value },
    /// The key was used with a different request body.
    Conflict,
    /// Another caller owns the reservation and has not finished yet.
    InProgress,
}

/// Reserves a key, or says what the earlier request did with it.
///
/// Inserting first and re-reading makes the decision atomic: two concurrent callers cannot both
/// be told `Reserved`, and neither can overwrite the other's row.
///
/// # Errors
/// A driver error.
pub async fn begin(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
    request_hash: &str,
) -> Result<Begin, DbError> {
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "insert into idempotency_keys (id, org_id, key, request_hash)
         values ($1, $2, $3, $4)
         on conflict (org_id, key) do nothing
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(key)
    .bind(request_hash)
    .fetch_optional(&mut *conn)
    .await?
    .is_some();

    let stored = sqlx::query_as::<_, IdempotencyKey>(
        "select * from idempotency_keys where org_id = $1 and key = $2",
    )
    .bind(org_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;

    if stored.request_hash != request_hash {
        return Ok(Begin::Conflict);
    }
    match (stored.response_status, stored.response_body) {
        (Some(status), Some(body)) => Ok(Begin::Replay { status, body }),
        _ if inserted => Ok(Begin::Reserved),
        _ => Ok(Begin::InProgress),
    }
}

/// Stores the response for the reservation this caller holds. False when the reservation is gone,
/// or another request already completed it.
///
/// # Errors
/// A driver error.
pub async fn complete(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
    status: i32,
    body: &Value,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update idempotency_keys set response_status = $3, response_body = $4
         where org_id = $1 and key = $2 and response_status is null",
    )
    .bind(org_id)
    .bind(key)
    .bind(status)
    .bind(body)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Drops an unfinished reservation after the handler failed, so the caller may retry the key.
///
/// # Errors
/// A driver error.
pub async fn abandon(conn: &mut PgConnection, org_id: Uuid, key: &str) -> Result<bool, DbError> {
    let result = sqlx::query(
        "delete from idempotency_keys where org_id = $1 and key = $2 and response_status is null",
    )
    .bind(org_id)
    .bind(key)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

//! Idempotency keys: the first response to a POST with an `Idempotency-Key` header is replayed.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::ops::IdempotencyKey;

/// Finds the stored response for a key.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> Result<Option<IdempotencyKey>, DbError> {
    let stored = sqlx::query_as::<_, IdempotencyKey>(
        "select * from idempotency_keys where org_id = $1 and key = $2",
    )
    .bind(org_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(stored)
}

/// Stores the response for a key, replacing an earlier one for the same key.
///
/// # Errors
/// A driver error.
pub async fn put(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
    request_hash: &str,
    status: i32,
    body: &Value,
) -> Result<IdempotencyKey, DbError> {
    let stored = sqlx::query_as::<_, IdempotencyKey>(
        "insert into idempotency_keys
           (id, org_id, key, request_hash, response_status, response_body)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (org_id, key) do update set
           request_hash = excluded.request_hash,
           response_status = excluded.response_status,
           response_body = excluded.response_body
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(key)
    .bind(request_hash)
    .bind(status)
    .bind(body)
    .fetch_one(&mut *conn)
    .await?;
    Ok(stored)
}

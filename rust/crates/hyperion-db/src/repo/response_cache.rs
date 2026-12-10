//! Response cache for judge calls: keyed by a hash of the request, never shared across tenants.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::ops::ResponseCache;

/// A live cached value, or `None` when it is missing or expired.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    key_hash: &str,
) -> Result<Option<ResponseCache>, DbError> {
    let entry = sqlx::query_as::<_, ResponseCache>(
        "select * from response_cache
         where org_id = $1 and key_hash = $2 and expires_at > now()",
    )
    .bind(org_id)
    .bind(key_hash)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(entry)
}

/// Stores a value for `ttl_seconds`, replacing an expired entry with the same key.
///
/// # Errors
/// A driver error.
pub async fn put(
    conn: &mut PgConnection,
    org_id: Uuid,
    key_hash: &str,
    value: &Value,
    ttl_seconds: i32,
) -> Result<ResponseCache, DbError> {
    let entry = sqlx::query_as::<_, ResponseCache>(
        "insert into response_cache (id, org_id, key_hash, value, expires_at)
         values ($1, $2, $3, $4, now() + make_interval(secs => $5::double precision))
         on conflict (org_id, key_hash) do update set
           value = excluded.value, expires_at = excluded.expires_at
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(key_hash)
    .bind(value)
    .bind(ttl_seconds)
    .fetch_one(&mut *conn)
    .await?;
    Ok(entry)
}

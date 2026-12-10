//! Embed keys: the secret a host product signs embed tokens with.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::project::{EmbedKey, EmbedKeyLookup};

/// Stores an embed key; the caller encrypts the secret before it gets here.
///
/// # Errors
/// A driver error.
pub async fn create(
    conn: &mut PgConnection,
    org_id: Uuid,
    name: &str,
    secret_ciphertext: &[u8],
) -> Result<EmbedKey, DbError> {
    let key = sqlx::query_as::<_, EmbedKey>(
        "insert into embed_keys (id, org_id, name, secret_ciphertext)
         values ($1, $2, $3, $4) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(name)
    .bind(secret_ciphertext)
    .fetch_one(&mut *conn)
    .await?;
    Ok(key)
}

/// The org's embed keys, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list(conn: &mut PgConnection, org_id: Uuid) -> Result<Vec<EmbedKey>, DbError> {
    let keys = sqlx::query_as::<_, EmbedKey>(
        "select * from embed_keys where org_id = $1 order by created_at, id",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(keys)
}

/// Revokes a key so it can no longer sign tokens.
///
/// # Errors
/// `DbError::NotFound` when the key does not exist in this tenant.
pub async fn revoke(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<EmbedKey, DbError> {
    let key = sqlx::query_as::<_, EmbedKey>(
        "update embed_keys set revoked_at = now() where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(key)
}

/// Resolves an embed key before the tenant is known, through the security-definer function.
///
/// # Errors
/// A driver error.
pub async fn lookup(conn: &mut PgConnection, id: Uuid) -> Result<Option<EmbedKeyLookup>, DbError> {
    let key = sqlx::query_as::<_, EmbedKeyLookup>(
        "select id, org_id, secret_ciphertext from hyperion_lookup_embed_key($1)",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(key)
}

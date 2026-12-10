//! API keys: the program credential. The secret is shown once and only its hash is stored.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::project::{ApiKey, ApiKeyLookup};

/// What a new key needs; the caller hashes the secret before it gets here.
pub struct NewApiKey<'a> {
    pub org_id: Uuid,
    /// `None` for an org-level key (provisioning, admin).
    pub project_id: Option<Uuid>,
    pub name: &'a str,
    pub prefix: &'a str,
    pub key_hash: &'a str,
    pub scopes: &'a [String],
    pub created_by: Option<Uuid>,
}

/// Stores a key.
///
/// # Errors
/// `DbError::Conflict` when the hash already exists (astronomically unlikely) or the project is
/// in another tenant.
pub async fn create(conn: &mut PgConnection, new: &NewApiKey<'_>) -> Result<ApiKey, DbError> {
    let key = sqlx::query_as::<_, ApiKey>(
        "insert into api_keys (id, org_id, project_id, name, prefix, key_hash, scopes, created_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.name)
    .bind(new.prefix)
    .bind(new.key_hash)
    .bind(new.scopes)
    .bind(new.created_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(key)
}

/// Finds one key of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ApiKey>, DbError> {
    let key = sqlx::query_as::<_, ApiKey>("select * from api_keys where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(key)
}

/// The tenant's keys, optionally only one project's, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
) -> Result<Vec<ApiKey>, DbError> {
    let keys = sqlx::query_as::<_, ApiKey>(
        "select * from api_keys
         where org_id = $1 and ($2::uuid is null or project_id = $2)
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(keys)
}

/// Revokes a key; a revoked key no longer authenticates.
///
/// # Errors
/// `DbError::NotFound` when the key does not exist in this tenant.
pub async fn revoke(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<ApiKey, DbError> {
    let key = sqlx::query_as::<_, ApiKey>(
        "update api_keys set revoked_at = now() where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(key)
}

/// Resolves a key before the tenant is known, through the security-definer function. Works in a
/// `system()` transaction; revoked keys are never returned.
///
/// # Errors
/// A driver error.
pub async fn lookup(
    conn: &mut PgConnection,
    key_hash: &str,
) -> Result<Option<ApiKeyLookup>, DbError> {
    let key = sqlx::query_as::<_, ApiKeyLookup>(
        "select id, org_id, project_id, scopes from hyperion_lookup_api_key($1)",
    )
    .bind(key_hash)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(key)
}

/// Records that a key was used, at most once a minute.
///
/// # Errors
/// A driver error.
pub async fn touch(conn: &mut PgConnection, id: Uuid) -> Result<(), DbError> {
    sqlx::query("select hyperion_touch_api_key($1)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

//! Project secrets: referenced from configs by name, fetched only where they are needed.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::project::Secret;

/// Creates or replaces a secret by name.
///
/// # Errors
/// A driver error.
pub async fn upsert(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    name: &str,
    ciphertext: &[u8],
) -> Result<Secret, DbError> {
    let secret = sqlx::query_as::<_, Secret>(
        "insert into secrets (id, org_id, project_id, name, ciphertext)
         values ($1, $2, $3, $4, $5)
         on conflict (project_id, name) do update set ciphertext = excluded.ciphertext
         returning id, org_id, project_id, name, created_at, updated_at",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(name)
    .bind(ciphertext)
    .fetch_one(&mut *conn)
    .await?;
    Ok(secret)
}

/// Lists a project's secrets without their ciphertext.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<Secret>, DbError> {
    let secrets = sqlx::query_as::<_, Secret>(
        "select id, org_id, project_id, name, created_at, updated_at
         from secrets where org_id = $1 and project_id = $2 order by name",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(secrets)
}

/// Fetches a secret's ciphertext by name.
///
/// # Errors
/// A driver error.
pub async fn get_ciphertext(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    name: &str,
) -> Result<Option<Vec<u8>>, DbError> {
    let ciphertext = sqlx::query_scalar::<_, Vec<u8>>(
        "select ciphertext from secrets
         where org_id = $1 and project_id = $2 and name = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(ciphertext)
}

/// Deletes a secret by name; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    name: &str,
) -> Result<bool, DbError> {
    let result =
        sqlx::query("delete from secrets where org_id = $1 and project_id = $2 and name = $3")
            .bind(org_id)
            .bind(project_id)
            .bind(name)
            .execute(&mut *conn)
            .await?;
    Ok(result.rows_affected() > 0)
}

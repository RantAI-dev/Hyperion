//! Guard policies: the checks a host product runs inline on a user message or an agent answer.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::guard::GuardPolicy;

/// What a new policy carries.
pub struct NewGuardPolicy<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub stage: &'a str,
    pub checks: &'a Value,
    pub redact_kinds: &'a [String],
    pub on_fail: &'a str,
    pub is_enabled: bool,
}

/// What an update may change; `None` leaves a field alone.
pub struct GuardPolicyUpdate<'a> {
    pub key: Option<&'a str>,
    pub name: Option<&'a str>,
    pub stage: Option<&'a str>,
    pub checks: Option<&'a Value>,
    pub redact_kinds: Option<&'a [String]>,
    pub on_fail: Option<&'a str>,
    pub is_enabled: Option<bool>,
}

/// The project's policies, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<GuardPolicy>, DbError> {
    let rows = sqlx::query_as::<_, GuardPolicy>(
        "select * from guard_policies
         where org_id = $1 and project_id = $2
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// Finds one policy of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<GuardPolicy>, DbError> {
    let row = sqlx::query_as::<_, GuardPolicy>(
        "select * from guard_policies where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// Finds the policy a guard call names, disabled rows included; the caller decides whether a
/// disabled policy is callable (the API answers `404`, the same as a missing one).
///
/// # Errors
/// A driver error.
pub async fn get_by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<GuardPolicy>, DbError> {
    let row = sqlx::query_as::<_, GuardPolicy>(
        "select * from guard_policies
         where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// Inserts one policy.
///
/// # Errors
/// `DbError::Conflict` when the project already has that key.
pub async fn create(
    conn: &mut PgConnection,
    new: &NewGuardPolicy<'_>,
) -> Result<GuardPolicy, DbError> {
    let row = sqlx::query_as::<_, GuardPolicy>(
        "insert into guard_policies
           (id, org_id, project_id, key, name, stage, checks, redact_kinds, on_fail, is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.key)
    .bind(new.name)
    .bind(new.stage)
    .bind(new.checks)
    .bind(new.redact_kinds)
    .bind(new.on_fail)
    .bind(new.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row)
}

/// Updates the editable fields.
///
/// # Errors
/// `DbError::NotFound` when the policy is not this tenant's; `DbError::Conflict` when the key is
/// already used by another policy in the project.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &GuardPolicyUpdate<'_>,
) -> Result<GuardPolicy, DbError> {
    let row = sqlx::query_as::<_, GuardPolicy>(
        "update guard_policies set
           key = coalesce($3::text, key),
           name = coalesce($4::text, name),
           stage = coalesce($5::text, stage),
           checks = coalesce($6::jsonb, checks),
           redact_kinds = coalesce($7::text[], redact_kinds),
           on_fail = coalesce($8::text, on_fail),
           is_enabled = coalesce($9::bool, is_enabled),
           updated_at = now()
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.key)
    .bind(update.name)
    .bind(update.stage)
    .bind(update.checks)
    .bind(update.redact_kinds)
    .bind(update.on_fail)
    .bind(update.is_enabled)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(row)
}

/// Deletes one policy.
///
/// # Errors
/// `DbError::NotFound` when the policy is not this tenant's.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<(), DbError> {
    let result = sqlx::query("delete from guard_policies where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    if result.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

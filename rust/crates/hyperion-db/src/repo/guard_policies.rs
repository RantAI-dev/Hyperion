//! Guard policies: the checks a host product runs inline on a user message or an agent answer.
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::guard::GuardPolicy;
use crate::page::{Cursor, Page, PageRequest, build};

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

/// One page of a project's policies, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<GuardPolicy>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, GuardPolicy>(
        "select * from guard_policies
         where org_id = $1 and project_id = $2
           and ($3::timestamptz is null or (created_at, id) < ($3, $4::uuid))
         order by created_at desc, id desc
         limit $5",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |policy| Cursor {
        created_at: policy.created_at,
        id: policy.id,
    }))
}

/// What a guard decision needs to know about a cached policy before using it: whether it is still
/// enabled and whether any field changed. One indexed read, so a disable in another process takes
/// effect on the next decision.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct GuardPolicyState {
    pub is_enabled: bool,
    pub updated_at: DateTime<Utc>,
}

/// The enabled flag and update time of the policy a guard call names.
///
/// # Errors
/// A driver error.
pub async fn state_by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<GuardPolicyState>, DbError> {
    let state = sqlx::query_as::<_, GuardPolicyState>(
        "select is_enabled, updated_at from guard_policies
         where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(state)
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

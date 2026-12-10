//! Target versions: immutable snapshots of what a target was when a run happened.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::target::TargetVersion;
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new version carries; `version` is assigned by [`create`].
pub struct NewTargetVersion<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target_id: Uuid,
    pub label: &'a str,
    pub model: Option<&'a str>,
    pub prompt_revisions: &'a Value,
    pub tool_set: &'a Value,
    pub kb_snapshot_hash: Option<&'a str>,
    pub change_kinds: &'a [String],
    pub config_override: &'a Value,
    pub metadata: &'a Value,
}

/// Inserts a version, numbering it `max + 1` for the target.
///
/// The target row is locked first, so concurrent publishes get distinct, gap-free numbers in the
/// order they took the lock.
///
/// # Errors
/// `DbError::NotFound` when the target does not exist in this tenant.
pub async fn create(
    conn: &mut PgConnection,
    new: &NewTargetVersion<'_>,
) -> Result<TargetVersion, DbError> {
    sqlx::query_scalar::<_, Uuid>(
        "select id from targets where org_id = $1 and id = $2 for update",
    )
    .bind(new.org_id)
    .bind(new.target_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;

    let version = sqlx::query_scalar::<_, i32>(
        "select coalesce(max(version), 0) + 1 from target_versions
         where org_id = $1 and target_id = $2",
    )
    .bind(new.org_id)
    .bind(new.target_id)
    .fetch_one(&mut *conn)
    .await?;

    let row = sqlx::query_as::<_, TargetVersion>(
        "insert into target_versions
           (id, org_id, project_id, target_id, version, label, model, prompt_revisions,
            tool_set, kb_snapshot_hash, change_kinds, config_override, metadata)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.target_id)
    .bind(version)
    .bind(new.label)
    .bind(new.model)
    .bind(new.prompt_revisions)
    .bind(new.tool_set)
    .bind(new.kb_snapshot_hash)
    .bind(new.change_kinds)
    .bind(new.config_override)
    .bind(new.metadata)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row)
}

/// One page of a target's versions, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
    request: &PageRequest,
) -> Result<Page<TargetVersion>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, TargetVersion>(
        "select * from target_versions
         where org_id = $1 and target_id = $2
           and ($3::timestamptz is null or (created_at, id) < ($3, $4::uuid))
         order by created_at desc, id desc
         limit $5",
    )
    .bind(org_id)
    .bind(target_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |version| Cursor {
        created_at: version.created_at,
        id: version.id,
    }))
}

/// Finds one version.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<TargetVersion>, DbError> {
    let version = sqlx::query_as::<_, TargetVersion>(
        "select * from target_versions where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(version)
}

/// The highest version of a target.
///
/// # Errors
/// A driver error.
pub async fn latest(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
) -> Result<Option<TargetVersion>, DbError> {
    let version = sqlx::query_as::<_, TargetVersion>(
        "select * from target_versions where org_id = $1 and target_id = $2
         order by version desc limit 1",
    )
    .bind(org_id)
    .bind(target_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(version)
}

/// The version just below `version`, for comparing a publish with the one before it.
///
/// # Errors
/// A driver error.
pub async fn previous(
    conn: &mut PgConnection,
    org_id: Uuid,
    target_id: Uuid,
    version: i32,
) -> Result<Option<TargetVersion>, DbError> {
    let previous = sqlx::query_as::<_, TargetVersion>(
        "select * from target_versions
         where org_id = $1 and target_id = $2 and version < $3
         order by version desc limit 1",
    )
    .bind(org_id)
    .bind(target_id)
    .bind(version)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(previous)
}

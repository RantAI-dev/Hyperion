//! Targets under test and their version history.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::target::Target;
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new target needs.
pub struct NewTarget<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub kind: &'a str,
    pub config: &'a Value,
    pub is_redteam_allowed: bool,
}

/// What an update may change.
pub struct TargetUpdate<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub config: &'a Value,
    pub is_redteam_allowed: bool,
    pub is_archived: bool,
}

/// Creates a target with a key unique within the project.
///
/// # Errors
/// `DbError::Conflict` when the key is taken; `NotFound` when the project is in another tenant.
pub async fn create(conn: &mut PgConnection, new: &NewTarget<'_>) -> Result<Target, DbError> {
    let target = sqlx::query_as::<_, Target>(
        "insert into targets
           (id, org_id, project_id, key, name, description, kind, config, is_redteam_allowed)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.key)
    .bind(new.name)
    .bind(new.description)
    .bind(new.kind)
    .bind(new.config)
    .bind(new.is_redteam_allowed)
    .fetch_one(&mut *conn)
    .await?;
    Ok(target)
}

/// Finds one target of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Target>, DbError> {
    let target = sqlx::query_as::<_, Target>("select * from targets where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(target)
}

/// Finds a target by its key within the project.
///
/// # Errors
/// A driver error.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<Target>, DbError> {
    let target = sqlx::query_as::<_, Target>(
        "select * from targets where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(target)
}

/// One page of a project's targets, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    include_archived: bool,
    request: &PageRequest,
) -> Result<Page<Target>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Target>(
        "select * from targets
         where org_id = $1 and project_id = $2
           and ($3 or not is_archived)
           and ($4::timestamptz is null or (created_at, id) < ($4, $5::uuid))
         order by created_at desc, id desc
         limit $6",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(include_archived)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |target| Cursor {
        created_at: target.created_at,
        id: target.id,
    }))
}

/// Updates the editable fields of a target.
///
/// # Errors
/// `DbError::NotFound` when the target does not exist in this tenant.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &TargetUpdate<'_>,
) -> Result<Target, DbError> {
    let target = sqlx::query_as::<_, Target>(
        "update targets
         set name = $3, description = $4, config = $5,
             is_redteam_allowed = $6, is_archived = $7
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.name)
    .bind(update.description)
    .bind(update.config)
    .bind(update.is_redteam_allowed)
    .bind(update.is_archived)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(target)
}

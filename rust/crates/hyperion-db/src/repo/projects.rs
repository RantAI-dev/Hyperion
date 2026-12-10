//! Projects: the container for targets, suites, runs and credentials.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::project::Project;
use crate::page::{Page, PageRequest, build};

/// Creates a project with a slug unique within the org.
///
/// # Errors
/// `DbError::Conflict` when the slug or external id is taken.
pub async fn create(
    conn: &mut PgConnection,
    org_id: Uuid,
    slug: &str,
    name: &str,
    external_id: Option<&str>,
    settings: &Value,
) -> Result<Project, DbError> {
    let project = sqlx::query_as::<_, Project>(
        "insert into projects (id, org_id, slug, name, external_id, settings)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(slug)
    .bind(name)
    .bind(external_id)
    .bind(settings)
    .fetch_one(&mut *conn)
    .await?;
    Ok(project)
}

/// Finds a project of one tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Project>, DbError> {
    let project =
        sqlx::query_as::<_, Project>("select * from projects where org_id = $1 and id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(project)
}

/// One page of the org's projects, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Project>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Project>(
        "select * from projects
         where org_id = $1
           and ($2::timestamptz is null or (created_at, id) < ($2, $3::uuid))
         order by created_at desc, id desc
         limit $4",
    )
    .bind(org_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |project| crate::page::Cursor {
        created_at: project.created_at,
        id: project.id,
    }))
}

/// Updates what the project settings screen may change.
///
/// # Errors
/// `DbError::NotFound` when the project does not exist in this tenant.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    name: &str,
    settings: &Value,
) -> Result<Project, DbError> {
    let project = sqlx::query_as::<_, Project>(
        "update projects set name = $3, settings = $4
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(name)
    .bind(settings)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(project)
}

/// Every project of the org, for scheduled work that must touch each one.
///
/// # Errors
/// A driver error.
pub async fn all(conn: &mut PgConnection, org_id: Uuid) -> Result<Vec<Project>, DbError> {
    let projects = sqlx::query_as::<_, Project>(
        "select * from projects where org_id = $1 order by created_at, id",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(projects)
}

/// Finds a project by its slug within the org.
///
/// # Errors
/// A driver error.
pub async fn by_slug(
    conn: &mut PgConnection,
    org_id: Uuid,
    slug: &str,
) -> Result<Option<Project>, DbError> {
    let project =
        sqlx::query_as::<_, Project>("select * from projects where org_id = $1 and slug = $2")
            .bind(org_id)
            .bind(slug)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(project)
}

/// Provisions a project from a host platform by external id. The second value says whether this
/// call created it.
///
/// # Errors
/// `DbError::Conflict` when the slug belongs to another project.
pub async fn upsert_by_external_id(
    conn: &mut PgConnection,
    org_id: Uuid,
    external_id: &str,
    name: &str,
    slug: &str,
) -> Result<(Project, bool), DbError> {
    let existing = sqlx::query_as::<_, Project>(
        "select * from projects where org_id = $1 and external_id = $2",
    )
    .bind(org_id)
    .bind(external_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(project) = existing {
        let project = sqlx::query_as::<_, Project>(
            "update projects set name = $3, slug = $4 where org_id = $1 and id = $2 returning *",
        )
        .bind(org_id)
        .bind(project.id)
        .bind(name)
        .bind(slug)
        .fetch_one(&mut *conn)
        .await?;
        return Ok((project, false));
    }
    let project = create(
        &mut *conn,
        org_id,
        slug,
        name,
        Some(external_id),
        &serde_json::json!({}),
    )
    .await
    .map(|project| (project, true))?;
    Ok(project)
}

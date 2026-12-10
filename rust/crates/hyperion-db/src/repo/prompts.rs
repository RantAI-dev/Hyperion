//! Prompts and their append-only version history. A new version takes `max(version) + 1` while
//! holding the prompt row, so two concurrent appends cannot claim the same number.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::library::{Prompt, PromptLabel, PromptVersion};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new prompt needs.
pub struct NewPrompt<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub description: &'a str,
}

/// What one version carries.
pub struct NewPromptVersion<'a> {
    pub org_id: Uuid,
    pub prompt_id: Uuid,
    pub template: &'a Value,
    pub variables: &'a [String],
    pub config: &'a Value,
    pub note: &'a str,
    pub created_by: Option<Uuid>,
}

/// Creates a prompt with a key unique within the project.
///
/// # Errors
/// `DbError::Conflict` when the key is taken.
pub async fn create(conn: &mut PgConnection, new: &NewPrompt<'_>) -> Result<Prompt, DbError> {
    let prompt = sqlx::query_as::<_, Prompt>(
        "insert into prompts (id, org_id, project_id, key, name, description)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.key)
    .bind(new.name)
    .bind(new.description)
    .fetch_one(&mut *conn)
    .await?;
    Ok(prompt)
}

/// Finds one prompt of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Prompt>, DbError> {
    let prompt = sqlx::query_as::<_, Prompt>("select * from prompts where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(prompt)
}

/// Finds a prompt by its key within the project.
///
/// # Errors
/// A driver error.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<Prompt>, DbError> {
    let prompt = sqlx::query_as::<_, Prompt>(
        "select * from prompts where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(prompt)
}

/// One page of a project's prompts, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Prompt>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Prompt>(
        "select * from prompts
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
    Ok(build(rows, request, |prompt| Cursor {
        created_at: prompt.created_at,
        id: prompt.id,
    }))
}

/// Every version of the prompt, newest first.
///
/// # Errors
/// A driver error.
pub async fn versions(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
) -> Result<Vec<PromptVersion>, DbError> {
    let versions = sqlx::query_as::<_, PromptVersion>(
        "select * from prompt_versions where org_id = $1 and prompt_id = $2
         order by version desc",
    )
    .bind(org_id)
    .bind(prompt_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(versions)
}

/// One numbered version.
///
/// # Errors
/// A driver error.
pub async fn version(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
    number: i32,
) -> Result<Option<PromptVersion>, DbError> {
    let version = sqlx::query_as::<_, PromptVersion>(
        "select * from prompt_versions
         where org_id = $1 and prompt_id = $2 and version = $3",
    )
    .bind(org_id)
    .bind(prompt_id)
    .bind(number)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(version)
}

/// Appends a version under the prompt's row lock.
///
/// # Errors
/// `DbError::NotFound` when the prompt is not this tenant's; `Conflict` when the version number was
/// taken by a writer that did not take the lock.
pub async fn append_version(
    conn: &mut PgConnection,
    new: &NewPromptVersion<'_>,
) -> Result<PromptVersion, DbError> {
    let exists = sqlx::query_scalar::<_, Uuid>(
        "select id from prompts where org_id = $1 and id = $2 for update",
    )
    .bind(new.org_id)
    .bind(new.prompt_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    let next = sqlx::query_scalar::<_, i32>(
        "select coalesce(max(version), 0) + 1 from prompt_versions
         where org_id = $1 and prompt_id = $2",
    )
    .bind(new.org_id)
    .bind(new.prompt_id)
    .fetch_one(&mut *conn)
    .await?;
    let version = sqlx::query_as::<_, PromptVersion>(
        "insert into prompt_versions
           (id, org_id, prompt_id, version, template, variables, config, commit_message, created_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(exists)
    .bind(next)
    .bind(new.template)
    .bind(new.variables)
    .bind(new.config)
    .bind(new.note)
    .bind(new.created_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(version)
}

/// Points a label at a version, creating or moving it.
///
/// # Errors
/// `DbError::NotFound` when the prompt or the version does not exist in this tenant.
pub async fn set_label(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
    label: &str,
    version_id: Uuid,
) -> Result<PromptLabel, DbError> {
    let row = sqlx::query_as::<_, PromptLabel>(
        "insert into prompt_labels (id, org_id, prompt_id, label, prompt_version_id)
         values ($1, $2, $3, $4, $5)
         on conflict (prompt_id, label) do update set prompt_version_id = excluded.prompt_version_id
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(prompt_id)
    .bind(label)
    .bind(version_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row)
}

/// The label table as `{name: version}`, for the prompt views.
///
/// # Errors
/// A driver error.
pub async fn labels(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
) -> Result<Vec<(String, i32)>, DbError> {
    let rows = sqlx::query_as::<_, (String, i32)>(
        "select l.label, v.version
         from prompt_labels l join prompt_versions v on v.id = l.prompt_version_id
         where l.org_id = $1 and l.prompt_id = $2
         order by l.label",
    )
    .bind(org_id)
    .bind(prompt_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The version a label points at.
///
/// # Errors
/// A driver error.
pub async fn labeled_version(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
    label: &str,
) -> Result<Option<PromptVersion>, DbError> {
    let version = sqlx::query_as::<_, PromptVersion>(
        "select v.* from prompt_versions v
         join prompt_labels l on l.prompt_version_id = v.id
         where l.org_id = $1 and l.prompt_id = $2 and l.label = $3",
    )
    .bind(org_id)
    .bind(prompt_id)
    .bind(label)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(version)
}

//! Judges: project-scoped LLM graders and the labelled examples used to calibrate them.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::library::{CalibrationItem, Judge};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new judge needs.
pub struct NewJudge<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub config: &'a Value,
    pub is_default: bool,
}

/// The fields an update may change.
pub struct JudgeUpdate<'a> {
    pub name: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub config: &'a Value,
    pub is_default: bool,
}

/// Creates a judge with a key unique within the project.
///
/// # Errors
/// `DbError::Conflict` when the key is taken.
pub async fn create(conn: &mut PgConnection, new: &NewJudge<'_>) -> Result<Judge, DbError> {
    let judge = sqlx::query_as::<_, Judge>(
        "insert into judges
           (id, org_id, project_id, key, name, provider, model, config, is_default)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.key)
    .bind(new.name)
    .bind(new.provider)
    .bind(new.model)
    .bind(new.config)
    .bind(new.is_default)
    .fetch_one(&mut *conn)
    .await?;
    Ok(judge)
}

/// Finds one judge of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Judge>, DbError> {
    let judge = sqlx::query_as::<_, Judge>("select * from judges where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(judge)
}

/// Finds a judge by its key within the project.
///
/// # Errors
/// A driver error.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<Judge>, DbError> {
    let judge = sqlx::query_as::<_, Judge>(
        "select * from judges where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(judge)
}

/// One page of a project's judges, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Judge>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Judge>(
        "select * from judges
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
    Ok(build(rows, request, |judge| Cursor {
        created_at: judge.created_at,
        id: judge.id,
    }))
}

/// Clears the project's current default, so the caller can set a new one.
///
/// # Errors
/// A driver error.
pub async fn clear_defaults(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<u64, DbError> {
    let result = sqlx::query(
        "update judges set is_default = false
         where org_id = $1 and project_id = $2 and is_default",
    )
    .bind(org_id)
    .bind(project_id)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected())
}

/// True when the project already has a default judge.
///
/// # Errors
/// A driver error.
pub async fn has_default(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<bool, DbError> {
    let found = sqlx::query_scalar::<_, bool>(
        "select exists(select 1 from judges
         where org_id = $1 and project_id = $2 and is_default)",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(found)
}

/// Replaces a judge's editable fields.
///
/// # Errors
/// `DbError::NotFound` when the judge is not this tenant's.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &JudgeUpdate<'_>,
) -> Result<Judge, DbError> {
    let judge = sqlx::query_as::<_, Judge>(
        "update judges
         set name = $3, provider = $4, model = $5, config = $6, is_default = $7
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.name)
    .bind(update.provider)
    .bind(update.model)
    .bind(update.config)
    .bind(update.is_default)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(judge)
}

/// What a calibration item carries; the judge's verdict is filled in by the worker.
pub struct NewCalibrationItem<'a> {
    pub org_id: Uuid,
    pub judge_id: Uuid,
    pub assertion: &'a Value,
    pub input: &'a str,
    pub output: &'a str,
    pub context: &'a Value,
    pub expected: Option<&'a str>,
    pub human_value: f64,
    pub tool_calls: &'a Value,
}

/// Adds a labelled example.
///
/// # Errors
/// `DbError::Conflict` when the judge does not exist in this tenant.
pub async fn create_calibration_item(
    conn: &mut PgConnection,
    new: &NewCalibrationItem<'_>,
) -> Result<CalibrationItem, DbError> {
    let item = sqlx::query_as::<_, CalibrationItem>(
        "insert into judge_calibration_items
           (id, org_id, judge_id, assertion, input, output, context, expected, human_value,
            tool_calls)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.judge_id)
    .bind(new.assertion)
    .bind(new.input)
    .bind(new.output)
    .bind(new.context)
    .bind(new.expected)
    .bind(new.human_value)
    .bind(new.tool_calls)
    .fetch_one(&mut *conn)
    .await?;
    Ok(item)
}

/// What an item copied from a judge template carries, on top of what a hand-made item carries.
pub struct NewTemplateCalibrationItem<'a> {
    pub org_id: Uuid,
    pub judge_id: Uuid,
    pub assertion: &'a Value,
    pub input: &'a str,
    pub output: &'a str,
    pub context: &'a Value,
    pub expected: Option<&'a str>,
    pub human_value: f64,
    pub tool_calls: &'a Value,
    pub template_key: &'a str,
    pub template_version: i32,
    pub language: &'a str,
    pub ordinal: i32,
}

/// Copies one template example into a judge's calibration items. The same template, version,
/// language and ordinal inserts nothing on a repeat, so installing a template twice is a no-op;
/// `None` comes back then.
///
/// # Errors
/// A driver error.
pub async fn create_template_calibration_item(
    conn: &mut PgConnection,
    new: &NewTemplateCalibrationItem<'_>,
) -> Result<Option<CalibrationItem>, DbError> {
    let item = sqlx::query_as::<_, CalibrationItem>(
        "insert into judge_calibration_items
           (id, org_id, judge_id, assertion, input, output, context, expected, human_value,
            tool_calls, template_key, template_version, language, ordinal)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         on conflict (judge_id, template_key, template_version, language, ordinal)
           where template_key is not null
         do nothing
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.judge_id)
    .bind(new.assertion)
    .bind(new.input)
    .bind(new.output)
    .bind(new.context)
    .bind(new.expected)
    .bind(new.human_value)
    .bind(new.tool_calls)
    .bind(new.template_key)
    .bind(new.template_version)
    .bind(new.language)
    .bind(new.ordinal)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(item)
}

/// Every calibration item of a judge, oldest first.
///
/// # Errors
/// A driver error.
pub async fn calibration_items(
    conn: &mut PgConnection,
    org_id: Uuid,
    judge_id: Uuid,
) -> Result<Vec<CalibrationItem>, DbError> {
    let items = sqlx::query_as::<_, CalibrationItem>(
        "select * from judge_calibration_items
         where org_id = $1 and judge_id = $2 order by created_at, id",
    )
    .bind(org_id)
    .bind(judge_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(items)
}

/// One calibration item of the tenant.
///
/// # Errors
/// A driver error.
pub async fn calibration_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<CalibrationItem>, DbError> {
    let item = sqlx::query_as::<_, CalibrationItem>(
        "select * from judge_calibration_items where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(item)
}

/// The fields an update may change on a calibration item.
pub struct CalibrationUpdate<'a> {
    pub assertion: &'a Value,
    pub input: &'a str,
    pub output: &'a str,
    pub context: &'a Value,
    pub expected: Option<&'a str>,
    pub human_value: f64,
    pub tool_calls: &'a Value,
}

/// Replaces a calibration item's labelled fields.
///
/// # Errors
/// `DbError::NotFound` when the item is not this tenant's.
pub async fn update_calibration_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &CalibrationUpdate<'_>,
) -> Result<CalibrationItem, DbError> {
    let item = sqlx::query_as::<_, CalibrationItem>(
        "update judge_calibration_items
         set assertion = $3, input = $4, output = $5, context = $6, expected = $7,
             human_value = $8, tool_calls = $9
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.assertion)
    .bind(update.input)
    .bind(update.output)
    .bind(update.context)
    .bind(update.expected)
    .bind(update.human_value)
    .bind(update.tool_calls)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(item)
}

/// Stores a per-item calibration error, so one bad item never fails the whole job. A stale
/// verdict is cleared: an error is the item's latest judge answer.
///
/// # Errors
/// A driver error.
pub async fn set_item_error(
    conn: &mut PgConnection,
    org_id: Uuid,
    item_id: Uuid,
    message: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "update judge_calibration_items
         set judge_value = null, judge_reason = $3
         where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(item_id)
    .bind(message)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes a calibration item; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete_calibration_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<bool, DbError> {
    let result = sqlx::query("delete from judge_calibration_items where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// The project's default judge, or its oldest one when none is marked default. The worker uses it
/// for a suite or evaluator that names no judge.
///
/// # Errors
/// A driver error.
pub async fn default_for_project(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Option<Judge>, DbError> {
    let judge = sqlx::query_as::<_, Judge>(
        "select * from judges
         where org_id = $1 and project_id = $2
         order by is_default desc, created_at, id
         limit 1",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(judge)
}

/// Stores what the judge scored one calibration item.
///
/// # Errors
/// A driver error.
pub async fn set_item_score(
    conn: &mut PgConnection,
    org_id: Uuid,
    item_id: Uuid,
    value: f64,
    reason: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "update judge_calibration_items
         set judge_value = $3, judge_reason = $4
         where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(item_id)
    .bind(value)
    .bind(reason)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Stores the agreement summary on the judge.
///
/// # Errors
/// `DbError::NotFound` when the judge is not this tenant's.
pub async fn set_agreement(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    agreement: &Value,
) -> Result<(), DbError> {
    let changed = sqlx::query("update judges set agreement = $3 where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .bind(agreement)
        .execute(&mut *conn)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

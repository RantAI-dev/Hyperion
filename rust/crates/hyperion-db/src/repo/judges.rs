//! Judges and their calibration items.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::{CalibrationItem, Judge};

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

/// The project's default judge, or its oldest one when none is marked default.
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
         where org_id = $1 and judge_id = $2
         order by created_at, id",
    )
    .bind(org_id)
    .bind(judge_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(items)
}

/// Stores what the judge scored one item.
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
/// A driver error.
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

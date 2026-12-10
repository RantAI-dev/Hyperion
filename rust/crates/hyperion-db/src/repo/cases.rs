//! Cases: the individual inputs a suite runs, their opt-outs, and cases created from production.
use hyperion_core::CaseSpec;
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::suite::{CaseOptOut, CaseRecord};

/// Lists a suite's cases in file order.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
    include_archived: bool,
) -> Result<Vec<CaseRecord>, DbError> {
    let cases = sqlx::query_as::<_, CaseRecord>(
        "select * from cases
         where suite_id = $1 and (org_id = $2 or org_id is null)
           and ($3 or not is_archived)
         order by position, id",
    )
    .bind(suite_id)
    .bind(org_id)
    .bind(include_archived)
    .fetch_all(&mut *conn)
    .await?;
    Ok(cases)
}

/// Finds one case the tenant may read.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<CaseRecord>, DbError> {
    let case = sqlx::query_as::<_, CaseRecord>(
        "select * from cases where id = $2 and (org_id = $1 or org_id is null)",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(case)
}

/// Adds one case.
///
/// # Errors
/// `DbError::Conflict` when the suite already has a case with that key.
pub async fn create(
    conn: &mut PgConnection,
    org_id: Option<Uuid>,
    suite_id: Uuid,
    spec: &CaseSpec,
    position: i32,
) -> Result<CaseRecord, DbError> {
    let case = sqlx::query_as::<_, CaseRecord>(
        "insert into cases (id, org_id, suite_id, key, spec, policy, position, source_trace_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(suite_id)
    .bind(&spec.key)
    .bind(Json(spec))
    .bind(policy_str(spec))
    .bind(position)
    .bind(spec.source_trace_id.as_deref())
    .fetch_one(&mut *conn)
    .await?;
    Ok(case)
}

/// Replaces a case's spec and policy.
///
/// # Errors
/// `DbError::NotFound` when the case is not the tenant's.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    spec: &CaseSpec,
) -> Result<CaseRecord, DbError> {
    let case = sqlx::query_as::<_, CaseRecord>(
        "update cases set spec = $3, policy = $4 where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(Json(spec))
    .bind(policy_str(spec))
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(case)
}

/// Archives a case; runs keep referencing it.
///
/// # Errors
/// `DbError::NotFound` when the case is not the tenant's.
pub async fn archive(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<CaseRecord, DbError> {
    let case = sqlx::query_as::<_, CaseRecord>(
        "update cases set is_archived = true where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(case)
}

/// Creates a case from a production trace, at the end of the suite.
///
/// # Errors
/// `DbError::Conflict` when the suite already has a case with that key.
pub async fn create_from_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
    spec: &CaseSpec,
    source_trace_id: &str,
) -> Result<CaseRecord, DbError> {
    let position = sqlx::query_scalar::<_, i32>(
        "select coalesce(max(position), -1) + 1 from cases
         where suite_id = $1 and org_id = $2",
    )
    .bind(suite_id)
    .bind(org_id)
    .fetch_one(&mut *conn)
    .await?;
    let case = sqlx::query_as::<_, CaseRecord>(
        "insert into cases
           (id, org_id, suite_id, key, spec, policy, position, source_trace_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(suite_id)
    .bind(&spec.key)
    .bind(Json(spec))
    .bind(policy_str(spec))
    .bind(position)
    .bind(source_trace_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(case)
}

/// Records that an inherited case is intentionally skipped, with the reason.
///
/// # Errors
/// A driver error.
pub async fn opt_out(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
    case_id: Uuid,
    reason: &str,
    user: Option<Uuid>,
) -> Result<CaseOptOut, DbError> {
    let opt_out = sqlx::query_as::<_, CaseOptOut>(
        "insert into case_opt_outs (id, org_id, suite_id, case_id, reason, created_by)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (suite_id, case_id) do update set
           reason = excluded.reason, created_by = excluded.created_by
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(suite_id)
    .bind(case_id)
    .bind(reason)
    .bind(user)
    .fetch_one(&mut *conn)
    .await?;
    Ok(opt_out)
}

/// The suite's opt-outs, oldest first.
///
/// # Errors
/// A driver error.
pub async fn opt_outs(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> Result<Vec<CaseOptOut>, DbError> {
    let opt_outs = sqlx::query_as::<_, CaseOptOut>(
        "select * from case_opt_outs where org_id = $1 and suite_id = $2
         order by created_at, id",
    )
    .bind(org_id)
    .bind(suite_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(opt_outs)
}

fn policy_str(spec: &CaseSpec) -> &'static str {
    match spec.policy {
        hyperion_core::CasePolicy::Default => "default",
        hyperion_core::CasePolicy::Required => "required",
    }
}

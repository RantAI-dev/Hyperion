//! Idempotency keys: a request reserves a key before it runs, then stores the response. A repeat
//! with the same key and body replays the response; one with another body is a conflict.
//!
//! A key is scoped to the organisation, the project and the caller. Two projects of one org, or
//! two callers, may use the same key without seeing each other's response; within one scope the
//! key means the same request.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::ops::IdempotencyKey;

/// What a `begin` found or created.
#[derive(Debug)]
pub enum Begin {
    /// This caller owns the key and may run the handler.
    Reserved,
    /// The handler already finished with this body; replay its response.
    Replay { status: i32, body: Value },
    /// The key was used with a different request body.
    Conflict,
    /// Another caller owns the reservation and has not finished yet.
    InProgress,
}

/// Reserves a key, or says what the earlier request did with it.
///
/// Inserting first and re-reading makes the decision atomic: two concurrent callers cannot both
/// be told `Reserved`, and neither can overwrite the other's row.
///
/// A handler that crashed leaves its reservation behind. Once it is older than 10 minutes another
/// request with the same body takes the row over; the conditional update holds the row lock, so a
/// second caller re-checks `created_at` against the value the winner just wrote and waits instead.
///
/// # Errors
/// A driver error.
pub async fn begin(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    caller_id: Option<&str>,
    key: &str,
    request_hash: &str,
) -> Result<Begin, DbError> {
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "insert into idempotency_keys (id, org_id, project_id, caller_id, key, request_hash)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (
           org_id,
           coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid),
           coalesce(caller_id, ''),
           key
         ) do nothing
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(caller_id)
    .bind(key)
    .bind(request_hash)
    .fetch_optional(&mut *conn)
    .await?
    .is_some();

    // Moving `created_at` to now starts a fresh window for the taker; without it two later
    // callers would both find the same stale time and both take over. A different body is never a
    // takeover: the hash condition leaves it a conflict, as it is for a live reservation.
    let taken_over = !inserted
        && sqlx::query(
            "update idempotency_keys
             set created_at = now()
             where org_id = $1 and key = $2 and request_hash = $3
               and project_id is not distinct from $4
               and caller_id is not distinct from $5
               and response_status is null
               and created_at < now() - interval '10 minutes'",
        )
        .bind(org_id)
        .bind(key)
        .bind(request_hash)
        .bind(project_id)
        .bind(caller_id)
        .execute(&mut *conn)
        .await?
        .rows_affected()
            > 0;

    let stored = sqlx::query_as::<_, IdempotencyKey>(
        "select * from idempotency_keys
         where org_id = $1 and key = $2
           and project_id is not distinct from $3
           and caller_id is not distinct from $4",
    )
    .bind(org_id)
    .bind(key)
    .bind(project_id)
    .bind(caller_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;

    if stored.request_hash != request_hash {
        return Ok(Begin::Conflict);
    }
    match (stored.response_status, stored.response_body) {
        (Some(status), Some(body)) => Ok(Begin::Replay { status, body }),
        _ if inserted || taken_over => Ok(Begin::Reserved),
        _ => Ok(Begin::InProgress),
    }
}

/// Stores the response for the reservation this caller holds. False when the reservation is gone,
/// or another request already completed it.
///
/// # Errors
/// A driver error.
pub async fn complete(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    caller_id: Option<&str>,
    key: &str,
    status: i32,
    body: &Value,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update idempotency_keys set response_status = $5, response_body = $6
         where org_id = $1 and key = $2 and project_id is not distinct from $3
           and caller_id is not distinct from $4 and response_status is null",
    )
    .bind(org_id)
    .bind(key)
    .bind(project_id)
    .bind(caller_id)
    .bind(status)
    .bind(body)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Drops an unfinished reservation after the handler failed, so the caller may retry the key.
///
/// # Errors
/// A driver error.
pub async fn abandon(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    caller_id: Option<&str>,
    key: &str,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "delete from idempotency_keys
         where org_id = $1 and key = $2 and project_id is not distinct from $3
           and caller_id is not distinct from $4 and response_status is null",
    )
    .bind(org_id)
    .bind(key)
    .bind(project_id)
    .bind(caller_id)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

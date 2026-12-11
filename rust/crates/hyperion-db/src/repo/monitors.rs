//! Monitors: SLOs, the alerts they open, and webhooks with their deliveries.
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::{Alert, Slo, Webhook, WebhookDelivery};

/// The project's enabled SLOs whose last evaluation is older than `seconds`.
///
/// # Errors
/// A driver error.
pub async fn due_slos(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    seconds: i32,
) -> Result<Vec<Slo>, DbError> {
    let slos = sqlx::query_as::<_, Slo>(
        "select * from slos
         where org_id = $1 and project_id = $2 and is_enabled
           and (last_evaluated_at is null
                or last_evaluated_at < now() - make_interval(secs => $3))
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(seconds)
    .fetch_all(&mut *conn)
    .await?;
    Ok(slos)
}

/// Takes the evaluation lock for one SLO in this transaction. False means another worker holds it.
///
/// # Errors
/// A driver error.
pub async fn try_lock(conn: &mut PgConnection, slo_id: Uuid) -> Result<bool, DbError> {
    let locked = sqlx::query_scalar::<_, bool>("select pg_try_advisory_xact_lock(hashtext($1))")
        .bind(slo_id.to_string())
        .fetch_one(&mut *conn)
        .await?;
    Ok(locked)
}

/// Records the state and value this evaluation saw.
///
/// # Errors
/// A driver error.
pub async fn set_state(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    state: &str,
    value: Option<f64>,
    is_value_partial: bool,
) -> Result<(), DbError> {
    sqlx::query(
        "update slos
         set state = $3, last_value = $4, is_value_partial = $5, last_evaluated_at = now()
         where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .bind(state)
    .bind(value)
    .bind(is_value_partial)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Opens an alert unless one is already firing for the SLO. `None` means one was already open.
///
/// The caller holds the per-SLO advisory lock, so the check and the insert cannot race another
/// worker evaluating the same SLO.
///
/// # Errors
/// A driver error.
pub async fn open_alert(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    slo_id: Uuid,
    value: Option<f64>,
    is_value_partial: bool,
) -> Result<Option<Alert>, DbError> {
    let alert = sqlx::query_as::<_, Alert>(
        "insert into alerts
           (id, org_id, project_id, slo_id, state, value, is_value_partial, fired_at)
         select $1, $2, $3, $4, 'firing', $5, $6, now()
         where not exists (
           select 1 from alerts
           where org_id = $2 and slo_id = $4 and state = 'firing'
         )
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(slo_id)
    .bind(value)
    .bind(is_value_partial)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(alert)
}

/// The alert currently firing for an SLO, if any.
///
/// # Errors
/// A driver error.
pub async fn open_alert_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    slo_id: Uuid,
) -> Result<Option<Alert>, DbError> {
    let alert = sqlx::query_as::<_, Alert>(
        "select * from alerts
         where org_id = $1 and slo_id = $2 and state = 'firing'
         order by fired_at desc limit 1",
    )
    .bind(org_id)
    .bind(slo_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(alert)
}

/// Resolves the firing alert of an SLO; `None` when none was open.
///
/// # Errors
/// A driver error.
pub async fn resolve_open_alert(
    conn: &mut PgConnection,
    org_id: Uuid,
    slo_id: Uuid,
) -> Result<Option<Alert>, DbError> {
    let alert = sqlx::query_as::<_, Alert>(
        "update alerts set state = 'resolved', resolved_at = now()
         where org_id = $1 and slo_id = $2 and state = 'firing'
         returning *",
    )
    .bind(org_id)
    .bind(slo_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(alert)
}

/// One webhook of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get_webhook(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Webhook>, DbError> {
    let webhook =
        sqlx::query_as::<_, Webhook>("select * from webhooks where org_id = $1 and id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(webhook)
}

/// The org's enabled webhooks subscribed to an event type.
///
/// # Errors
/// A driver error.
pub async fn webhooks_for_event(
    conn: &mut PgConnection,
    org_id: Uuid,
    event_type: &str,
) -> Result<Vec<Webhook>, DbError> {
    let webhooks = sqlx::query_as::<_, Webhook>(
        "select * from webhooks
         where org_id = $1 and is_enabled and $2 = any (event_types)
         order by created_at, id",
    )
    .bind(org_id)
    .bind(event_type)
    .fetch_all(&mut *conn)
    .await?;
    Ok(webhooks)
}

/// Starts a delivery attempt row, in `pending`.
///
/// # Errors
/// A driver error.
pub async fn begin_delivery(
    conn: &mut PgConnection,
    org_id: Uuid,
    webhook_id: Uuid,
    event_id: Uuid,
    event_type: &str,
    payload: &Value,
) -> Result<WebhookDelivery, DbError> {
    let delivery = sqlx::query_as::<_, WebhookDelivery>(
        "insert into webhook_deliveries
           (id, org_id, webhook_id, event_id, event_type, payload, status)
         values ($1, $2, $3, $4, $5, $6, 'pending')
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(webhook_id)
    .bind(event_id)
    .bind(event_type)
    .bind(payload)
    .fetch_one(&mut *conn)
    .await?;
    Ok(delivery)
}

/// Records how an attempt ended. `next_attempt_at` is set only for a retry.
///
/// # Errors
/// A driver error.
#[allow(
    clippy::too_many_arguments,
    reason = "one parameter per delivery column being set"
)]
pub async fn finish_delivery(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    status: &str,
    attempts: i32,
    response_status: Option<i32>,
    latency_ms: Option<i32>,
    next_attempt_at: Option<DateTime<Utc>>,
) -> Result<(), DbError> {
    sqlx::query(
        "update webhook_deliveries
         set status = $3, attempts = $4, response_status = $5, latency_ms = $6,
             next_attempt_at = $7
         where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .bind(status)
    .bind(attempts)
    .bind(response_status)
    .bind(latency_ms)
    .bind(next_attempt_at)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

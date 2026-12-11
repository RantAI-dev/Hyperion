//! Webhooks and their delivery attempts. A signing secret is returned once and stored encrypted;
//! no read path ever returns it again.
use chrono::{SecondsFormat, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::{Webhook, WebhookDelivery};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new webhook needs.
pub struct NewWebhook<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub url: &'a str,
    pub secret_ciphertext: &'a [u8],
    pub event_types: &'a [String],
    pub is_enabled: bool,
}

/// Creates a webhook.
///
/// # Errors
/// A driver error.
pub async fn create(conn: &mut PgConnection, new: &NewWebhook<'_>) -> Result<Webhook, DbError> {
    let webhook = sqlx::query_as::<_, Webhook>(
        "insert into webhooks (id, org_id, project_id, url, secret_ciphertext, event_types, is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.url)
    .bind(new.secret_ciphertext)
    .bind(new.event_types)
    .bind(new.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(webhook)
}

/// Finds one webhook of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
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

/// One page of a project's webhooks, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Webhook>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Webhook>(
        "select * from webhooks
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
    Ok(build(rows, request, |webhook| Cursor {
        created_at: webhook.created_at,
        id: webhook.id,
    }))
}

/// Deletes a webhook and its deliveries; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from webhooks where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Every enabled webhook in a project subscribed to `event_type`, for fan-out.
///
/// # Errors
/// A driver error.
pub async fn subscribed(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    event_type: &str,
) -> Result<Vec<Webhook>, DbError> {
    let rows = sqlx::query_as::<_, Webhook>(
        "select * from webhooks
         where org_id = $1 and project_id = $2 and is_enabled and $3 = any (event_types)
         order by created_at, id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(event_type)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// One page of a webhook's delivery attempts, newest first.
///
/// # Errors
/// A driver error.
pub async fn deliveries(
    conn: &mut PgConnection,
    org_id: Uuid,
    webhook_id: Uuid,
    request: &PageRequest,
) -> Result<Page<WebhookDelivery>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, WebhookDelivery>(
        "select * from webhook_deliveries
         where org_id = $1 and webhook_id = $2
           and ($3::timestamptz is null or (created_at, id) < ($3, $4::uuid))
         order by created_at desc, id desc
         limit $5",
    )
    .bind(org_id)
    .bind(webhook_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |delivery| Cursor {
        created_at: delivery.created_at,
        id: delivery.id,
    }))
}

/// Records a delivery attempt's payload before the worker sends it.
///
/// # Errors
/// A driver error.
pub async fn record_delivery(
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
         values ($1, $2, $3, $4, $5, $6, 'pending') returning *",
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

/// The instant an event happened, in the wire format: UTC with three decimals.
#[must_use]
pub fn occurred_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Queues one `webhook` job per enabled webhook subscribed to `event_type`, and one
/// `alert_delivery` job per enabled alert channel, in the caller's transaction. The API and the
/// worker both call this, so the payload and the dedupe key cannot drift:
/// `{webhookId, eventId, eventType, occurredAt, data}` with `webhook:<id>:<eventId>` for a webhook
/// and `{channelId, eventId, eventType, occurredAt, data}` with `alert:<id>:<eventId>` for a
/// channel.
///
/// `project_id` narrows the subscribers to one project; `None` keeps the org-wide lookup the
/// worker's monitor events use. Alert channels are project-scoped, so a `None` project queues none.
///
/// # Errors
/// A driver error from the subscriber lookup or the job insert.
pub async fn emit_event(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    event_type: &str,
    data: &Value,
) -> Result<usize, DbError> {
    let subscribers = match project_id {
        Some(project_id) => subscribed(conn, org_id, project_id, event_type).await?,
        None => crate::repo::monitors::webhooks_for_event(conn, org_id, event_type).await?,
    };
    let event_id = Uuid::now_v7();
    let occurred_at = occurred_now();
    let count = subscribers.len();
    for webhook in subscribers {
        let dedupe_key = format!("webhook:{}:{event_id}", webhook.id);
        let payload = serde_json::json!({
            "webhookId": webhook.id,
            "eventId": event_id,
            "eventType": event_type,
            "occurredAt": occurred_at.clone(),
            "data": data,
        });
        crate::repo::jobs::enqueue(
            conn,
            &crate::repo::jobs::NewJob {
                org_id,
                project_id,
                kind: "webhook",
                payload: &payload,
                dedupe_key: Some(&dedupe_key),
                run_after: None,
            },
        )
        .await?;
    }
    let channels = match project_id {
        Some(project_id) => {
            crate::repo::alert_channels::enqueue_for_event(
                conn,
                org_id,
                project_id,
                event_type,
                event_id,
                &occurred_at,
                data,
            )
            .await?
        }
        None => 0,
    };
    Ok(count + channels)
}

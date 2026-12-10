//! Emitting an event: one `webhook` job per enabled webhook subscribed to its type, all carrying
//! the same event id and the same `occurredAt`, fixed when the event was emitted. The jobs are
//! written in the caller's transaction, so the state change and the event commit together.
use chrono::{SecondsFormat, Utc};
use hyperion_db::models::monitor::Webhook;
use hyperion_db::repo::{jobs, monitors};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::JobError;

/// The instant an event happened, in the wire format: UTC with three decimals.
#[must_use]
pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A body the webhook receiver gets: `{id, type, occurredAt, tenantId, data}`. `occurred_at` is the
/// value stored with the event, so every delivery of it, including a retry, carries the same time;
/// a job queued before that was stored falls back to the delivery time.
#[must_use]
pub fn body(
    event_id: Uuid,
    event_type: &str,
    org_id: Uuid,
    occurred_at: Option<&str>,
    data: &Value,
) -> Value {
    json!({
        "id": event_id,
        "type": event_type,
        "occurredAt": occurred_at.map_or_else(now, str::to_owned),
        "tenantId": org_id,
        "data": data,
    })
}

/// Queues one delivery job per enabled subscriber. Returns how many jobs were written.
///
/// # Errors
/// A driver error from the subscriber lookup or the insert.
pub async fn emit(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    event_type: &str,
    data: &Value,
) -> Result<usize, JobError> {
    let event_id = Uuid::now_v7();
    let occurred_at = now();
    let webhooks: Vec<Webhook> = monitors::webhooks_for_event(&mut *conn, org_id, event_type)
        .await
        .map_err(JobError::from)?;
    for webhook in &webhooks {
        let dedupe_key = format!("webhook:{}:{event_id}", webhook.id);
        let payload = json!({
            "webhookId": webhook.id,
            "eventId": event_id,
            "eventType": event_type,
            "occurredAt": occurred_at.clone(),
            "data": data,
        });
        let new = jobs::NewJob {
            org_id,
            project_id,
            kind: "webhook",
            payload: &payload,
            dedupe_key: Some(&dedupe_key),
            run_after: None,
        };
        jobs::enqueue(&mut *conn, &new)
            .await
            .map_err(JobError::from)?;
    }
    Ok(webhooks.len())
}

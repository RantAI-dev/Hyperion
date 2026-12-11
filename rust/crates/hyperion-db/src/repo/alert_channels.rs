//! Alert channels: a project's Slack incoming webhook or PagerDuty routing key, the events it
//! receives, and the outcome of its last delivery. The destination is stored encrypted and no read
//! path returns it.
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::monitor::AlertChannel;
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new alert channel needs.
pub struct NewAlertChannel<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub kind: &'a str,
    pub name: &'a str,
    pub target_ciphertext: &'a [u8],
    pub hint: &'a str,
    /// `us` or `eu` for PagerDuty, `None` for Slack.
    pub region: Option<&'a str>,
    pub event_types: &'a [String],
    pub is_enabled: bool,
}

/// The fields an update may change. A `None` ciphertext keeps the stored destination.
pub struct AlertChannelUpdate<'a> {
    pub name: &'a str,
    pub target_ciphertext: Option<&'a [u8]>,
    pub hint: Option<&'a str>,
    pub region: Option<&'a str>,
    pub event_types: &'a [String],
    pub is_enabled: bool,
}

/// Creates an alert channel.
///
/// # Errors
/// A driver error.
pub async fn create(
    conn: &mut PgConnection,
    new: &NewAlertChannel<'_>,
) -> Result<AlertChannel, DbError> {
    let channel = sqlx::query_as::<_, AlertChannel>(
        "insert into alert_channels
           (id, org_id, project_id, kind, name, target_ciphertext, hint, region, event_types,
            is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.kind)
    .bind(new.name)
    .bind(new.target_ciphertext)
    .bind(new.hint)
    .bind(new.region)
    .bind(new.event_types)
    .bind(new.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(channel)
}

/// Finds one alert channel of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<AlertChannel>, DbError> {
    let channel = sqlx::query_as::<_, AlertChannel>(
        "select * from alert_channels where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(channel)
}

/// One page of a project's alert channels, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<AlertChannel>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, AlertChannel>(
        "select * from alert_channels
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
    Ok(build(rows, request, |channel| Cursor {
        created_at: channel.created_at,
        id: channel.id,
    }))
}

/// Replaces a channel's editable fields; a `None` ciphertext rotates nothing.
///
/// # Errors
/// `DbError::NotFound` when the channel is not this tenant's.
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &AlertChannelUpdate<'_>,
) -> Result<AlertChannel, DbError> {
    let channel = sqlx::query_as::<_, AlertChannel>(
        "update alert_channels
         set name = $3,
             target_ciphertext = coalesce($4, target_ciphertext),
             hint = coalesce($5, hint),
             region = $6,
             event_types = $7,
             is_enabled = $8
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.name)
    .bind(update.target_ciphertext)
    .bind(update.hint)
    .bind(update.region)
    .bind(update.event_types)
    .bind(update.is_enabled)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(channel)
}

/// Deletes an alert channel; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn delete(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from alert_channels where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Every enabled channel in a project subscribed to `event_type`, for fan-out.
///
/// # Errors
/// A driver error.
pub async fn subscribed(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    event_type: &str,
) -> Result<Vec<AlertChannel>, DbError> {
    let rows = sqlx::query_as::<_, AlertChannel>(
        "select * from alert_channels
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

/// Records the outcome of one delivery attempt, so a broken channel is visible without the queue.
///
/// `attempted_at` is taken before the send. An attempt that started earlier but commits later loses
/// to the newer one: the row is only written when it is older than what is stored, so a slow attempt
/// cannot overwrite a success that already happened.
///
/// # Errors
/// A driver error.
pub async fn record_delivery(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    attempted_at: DateTime<Utc>,
    status: &str,
    error: Option<&str>,
) -> Result<(), DbError> {
    sqlx::query(
        "update alert_channels
         set last_delivery_at = $3, last_delivery_status = $4, last_error = $5
         where org_id = $1 and id = $2
           and (last_delivery_at is null or last_delivery_at < $3)",
    )
    .bind(org_id)
    .bind(id)
    .bind(attempted_at)
    .bind(status)
    .bind(error)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Queues one `alert_delivery` job per enabled channel subscribed to `event_type`, in the caller's
/// transaction. Called from [`super::webhooks::emit_event`], the one place an event is emitted, so
/// a channel and a webhook subscribe to the same event with one lookup and one commit.
///
/// Alert channels are project-scoped: an event without a project has none to fan out to.
///
/// # Errors
/// A driver error from the subscriber lookup or the job insert.
pub async fn enqueue_for_event(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    event_type: &str,
    event_id: Uuid,
    occurred_at: &str,
    data: &Value,
) -> Result<usize, DbError> {
    let channels = subscribed(conn, org_id, project_id, event_type).await?;
    let count = channels.len();
    for channel in channels {
        let dedupe_key = format!("alert:{}:{event_id}", channel.id);
        let payload = serde_json::json!({
            "channelId": channel.id,
            "eventId": event_id,
            "eventType": event_type,
            "occurredAt": occurred_at,
            "data": data,
        });
        crate::repo::jobs::enqueue(
            conn,
            &crate::repo::jobs::NewJob {
                org_id,
                project_id: Some(project_id),
                kind: "alert_delivery",
                payload: &payload,
                dedupe_key: Some(&dedupe_key),
                run_after: None,
            },
        )
        .await?;
    }
    Ok(count)
}

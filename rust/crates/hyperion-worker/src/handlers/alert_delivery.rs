//! `alert_delivery`: one Slack Block Kit message or PagerDuty Events API v2 event per attempt.
//!
//! The queue owns the retry, so an attempt is one POST. A 429 or 5xx is retryable, a 429's
//! `Retry-After` becomes the job's next run time, and any other 4xx stops the job: another attempt
//! gets the same answer. Every outcome is written on the channel, including the last failure, so
//! the UI shows a broken channel without reading the queue. The provider's response body is never
//! read, stored or logged.
use chrono::{DateTime, Utc};
use hyperion_db::models::monitor::AlertChannel;
use hyperion_db::repo::alert_channels;
use hyperion_providers::ProviderError;

use crate::alerts;
use crate::error::JobError;
use crate::payloads;
use crate::worker::Worker;

const REJECTED: &str = "The provider rejected the message";
const TEMPORARY: &str = "The provider is temporarily unavailable";
const UNREACHABLE: &str = "The provider could not be reached";
const BLOCKED: &str = "The provider address is not allowed";

/// Handles one `alert_delivery` job.
///
/// # Errors
/// A transient error for a 429, a 5xx, a timeout or a network failure; a permanent one for any
/// other 4xx and for an address the egress policy refuses. A channel that no longer exists, is
/// disabled or does not subscribe to the event is delivered to nobody and succeeds.
pub async fn handle(
    worker: &Worker,
    job: &hyperion_db::models::ops::ClaimedJob,
) -> Result<(), JobError> {
    let payload = payloads::alert_delivery(&job.payload)?;
    let org_id = job.org_id;
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let Some(channel) = alert_channels::get(&mut tx, org_id, payload.channel_id)
        .await
        .map_err(JobError::from)?
    else {
        tx.commit().await.map_err(JobError::from)?;
        tracing::info!(
            channel_id = %payload.channel_id,
            "alert channel is gone; the event had nobody to deliver to"
        );
        return Ok(());
    };
    tx.commit().await.map_err(JobError::from)?;
    if !delivers_to(&channel, &payload.event_type) {
        tracing::info!(
            channel_id = %channel.id,
            event_type = %payload.event_type,
            "alert channel is disabled or no longer subscribed; nothing was sent"
        );
        return Ok(());
    }
    let link = alerts::event_link(
        &payload.event_type,
        &payload.data,
        channel.project_id,
        worker.config.public_url.as_deref(),
    );
    let body = match channel.kind.as_str() {
        "slack" => {
            let url = destination(worker, &channel)?;
            Some((
                url,
                alerts::slack_body(&payload.event_type, &payload.data, link.as_deref()),
            ))
        }
        "pagerduty" => {
            if !alerts::pagerduty_offered(&payload.event_type) {
                tracing::warn!(
                    channel_id = %channel.id,
                    event_type = %payload.event_type,
                    "a PagerDuty channel is subscribed to an event it cannot carry"
                );
                return Ok(());
            }
            let key = destination(worker, &channel)?;
            let region = channel.region.as_deref().unwrap_or("us");
            let url = worker.config.alerts.pagerduty_url(region).to_owned();
            alerts::pagerduty_body(&key, &payload.event_type, &payload.data, link.as_deref())
                .map(|body| (url, body))
        }
        other => {
            return Err(JobError::broken(format!(
                "the alert channel kind {other} has no delivery"
            )));
        }
    };
    let Some((url, body)) = body else {
        // A finding below `high` does not page anyone: the event is handled, nothing is wrong.
        tracing::info!(
            channel_id = %channel.id,
            event_type = %payload.event_type,
            "event does not need a PagerDuty incident; nothing was sent"
        );
        return Ok(());
    };
    deliver(worker, org_id, &channel, &url, &body).await
}

/// True when this attempt should still send: enabled, and subscribed to the event. A job queued
/// before an update may arrive after it, so the row is re-checked rather than trusted.
fn delivers_to(channel: &AlertChannel, event_type: &str) -> bool {
    channel.is_enabled && channel.event_types.iter().any(|known| known == event_type)
}

/// The channel's destination, decrypted. It never reaches a log line or a response.
fn destination(worker: &Worker, channel: &AlertChannel) -> Result<String, JobError> {
    let plain = worker
        .cipher()?
        .decrypt(&channel.target_ciphertext)
        .map_err(|_| JobError::broken("the alert channel destination could not be decrypted"))?;
    String::from_utf8(plain)
        .map_err(|_| JobError::broken("the alert channel destination is not text"))
}

/// One POST, then the outcome on the channel and the decision the queue acts on. `attempted_at` is
/// taken before the send, so a late failure cannot overwrite a newer success on the channel.
async fn deliver(
    worker: &Worker,
    org_id: uuid::Uuid,
    channel: &AlertChannel,
    url: &str,
    body: &serde_json::Value,
) -> Result<(), JobError> {
    let attempted_at = Utc::now();
    let client = &worker.alerts;
    let outcome = client.post(url, body).await;
    match outcome {
        Ok(answer) if answer.is_accepted() => {
            // A provider that accepted the message delivered it. Bookkeeping must never make the
            // job retry: a retry would send the same message a second time.
            if let Err(error) =
                record(worker, org_id, channel.id, attempted_at, "succeeded", None).await
            {
                tracing::error!(
                    channel_id = %channel.id,
                    code = error.code,
                    detail = ?error.detail,
                    "could not record an accepted alert delivery"
                );
            }
            Ok(())
        }
        Ok(answer) if answer.status == 429 => {
            let message = format!("{TEMPORARY} (status 429).");
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(&message),
            )
            .await?;
            let mut error = JobError::transient("rate_limited").with_detail(message);
            if let Some(delay) = answer.retry_after {
                error = error.with_retry_after(delay);
            }
            Err(error)
        }
        Ok(answer) if answer.is_retryable() => {
            let message = format!("{TEMPORARY} (status {}).", answer.status);
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(&message),
            )
            .await?;
            Err(JobError::upstream(message))
        }
        Ok(answer) => {
            let message = format!("{REJECTED} (status {}).", answer.status);
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(&message),
            )
            .await?;
            Err(JobError::permanent("upstream_failed").with_detail(message))
        }
        Err(ProviderError::Config(detail)) => {
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(BLOCKED),
            )
            .await?;
            Err(JobError::permanent("permission_denied").with_detail(detail))
        }
        Err(ProviderError::Timeout) => {
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(UNREACHABLE),
            )
            .await?;
            Err(JobError::timeout())
        }
        Err(_) => {
            record(
                worker,
                org_id,
                channel.id,
                attempted_at,
                "failed",
                Some(UNREACHABLE),
            )
            .await?;
            Err(JobError::transient("upstream_failed").with_detail(UNREACHABLE))
        }
    }
}

async fn record(
    worker: &Worker,
    org_id: uuid::Uuid,
    channel_id: uuid::Uuid,
    attempted_at: DateTime<Utc>,
    status: &str,
    error: Option<&str>,
) -> Result<(), JobError> {
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    alert_channels::record_delivery(&mut tx, org_id, channel_id, attempted_at, status, error)
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    Ok(())
}

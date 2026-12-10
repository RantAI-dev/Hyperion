//! `webhook`: one signed HTTP POST per attempt, recorded in `webhook_deliveries`.
//!
//! The receiver verifies `X-Hyperion-Signature: t=<unix>,v1=<hex HMAC-SHA256(secret, "t.body")>`.
//! The response body is never read into the database or a log line.
use std::error::Error as _;
use std::time::{Duration, Instant};

use chrono::Utc;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::monitors;
use hyperion_providers::ProviderError;
use sha2::{Digest, Sha256};

use crate::error::JobError;
use crate::payloads;
use crate::worker::Worker;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Handles one `webhook` job.
///
/// # Errors
/// `not_found` for a webhook that no longer exists (treated as delivered to nobody); a transient
/// error for a 5xx or timeout, so the job's backoff retries it.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::webhook_delivery(&job.payload)?;
    let org_id = job.org_id;
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let Some(webhook) = monitors::get_webhook(&mut tx, org_id, payload.webhook_id)
        .await
        .map_err(JobError::from)?
    else {
        tx.commit().await.map_err(JobError::from)?;
        tracing::info!(
            webhook_id = %payload.webhook_id,
            "webhook is gone; the event had nobody to deliver to"
        );
        return Ok(());
    };
    if !webhook.is_enabled {
        tx.commit().await.map_err(JobError::from)?;
        tracing::info!(
            webhook_id = %webhook.id,
            "webhook is disabled; the event had nobody to deliver to"
        );
        return Ok(());
    }
    let cipher = worker.cipher()?;
    let secret = cipher
        .decrypt(&webhook.secret_ciphertext)
        .map_err(|_| JobError::broken("the webhook secret could not be decrypted"))?;
    let event = crate::events::body(
        payload.event_id,
        &payload.event_type,
        org_id,
        payload.occurred_at.as_deref(),
        &payload.data,
    );
    let body = serde_json::to_string(&event)
        .map_err(|error| JobError::broken(format!("the event could not be serialized: {error}")))?;
    let delivery = monitors::begin_delivery(
        &mut tx,
        org_id,
        webhook.id,
        payload.event_id,
        &payload.event_type,
        &event,
    )
    .await
    .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;

    if let Err(error) = worker.config.egress.check_url(&webhook.url) {
        let message = match error {
            ProviderError::Config(message) => message,
            other => other.to_string(),
        };
        record(worker, org_id, delivery.id, "failed", None, None).await?;
        return Err(JobError::permanent("permission_denied").with_detail(message));
    }

    let timestamp = Utc::now().timestamp();
    let signature = hex::encode(hmac_sha256(
        &secret,
        format!("{timestamp}.{body}").as_bytes(),
    ));
    let started = Instant::now();
    let response = worker
        .client
        .post(&webhook.url)
        .header("content-type", "application/json")
        .header(
            "x-hyperion-signature",
            format!("t={timestamp},v1={signature}"),
        )
        .timeout(TIMEOUT)
        .body(body)
        .send()
        .await;
    let latency = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);

    match response {
        Ok(response) => {
            let status = i32::from(response.status().as_u16());
            if response.status().is_success() {
                record(
                    worker,
                    org_id,
                    delivery.id,
                    "succeeded",
                    Some(status),
                    Some(latency),
                )
                .await?;
                return Ok(());
            }
            record(
                worker,
                org_id,
                delivery.id,
                "failed",
                Some(status),
                Some(latency),
            )
            .await?;
            if response.status().is_server_error() || response.status().as_u16() == 429 {
                return Err(JobError::upstream(format!(
                    "the webhook receiver returned status {status}"
                )));
            }
            Err(JobError::permanent("upstream_failed"))
        }
        Err(error) => {
            record(worker, org_id, delivery.id, "failed", None, Some(latency)).await?;
            if error.is_timeout() {
                return Err(JobError::timeout());
            }
            if is_egress_refusal(&error) {
                // The egress resolver refused the address the name points at. Another attempt
                // resolves the same name to the same blocked address.
                return Err(JobError::permanent("permission_denied")
                    .with_detail("the webhook URL resolves to a blocked address"));
            }
            Err(JobError::transient("upstream_failed")
                .with_detail("the webhook could not be reached"))
        }
    }
}

async fn record(
    worker: &Worker,
    org_id: uuid::Uuid,
    delivery_id: uuid::Uuid,
    status: &str,
    response_status: Option<i32>,
    latency_ms: Option<i32>,
) -> Result<(), JobError> {
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    monitors::finish_delivery(
        &mut tx,
        org_id,
        delivery_id,
        status,
        1,
        response_status,
        latency_ms,
        None,
    )
    .await
    .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    Ok(())
}

/// True when the egress resolver refused the name, not when the network dropped the call. The
/// resolver reports a refusal as an `io::Error` of kind `PermissionDenied` on the error's source
/// chain; the chain is inspected by type, never by its text.
fn is_egress_refusal(error: &reqwest::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = error.source();
    while let Some(current) = source {
        if let Some(io) = current.downcast_ref::<std::io::Error>() {
            return io.kind() == std::io::ErrorKind::PermissionDenied;
        }
        source = current.source();
    }
    false
}

/// HMAC-SHA256 (RFC 2104) with a 64-byte block, which is what SHA-256 uses.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut key_block = [0_u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        if let Some(head) = key_block.get_mut(..digest.len()) {
            head.copy_from_slice(&digest);
        }
    } else if let Some(head) = key_block.get_mut(..key.len()) {
        head.copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let inner_key: Vec<u8> = key_block.iter().map(|byte| byte ^ 0x36).collect();
    inner.update(&inner_key);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    let outer_key: Vec<u8> = key_block.iter().map(|byte| byte ^ 0x5c).collect();
    outer.update(&outer_key);
    outer.update(inner_digest);
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::hmac_sha256;

    #[test]
    fn hmac_matches_the_rfc_4231_example() {
        // RFC 4231 test case 2.
        let digest = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(digest),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}

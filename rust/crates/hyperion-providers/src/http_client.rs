//! Shared HTTP execution with retries, backoff, and an overall timeout.
//!
//! Retries cover 429, 5xx, timeouts, and network errors. Bodies and headers
//! (which may carry secrets) are never logged; only the attempt number and
//! status go to the `warn` log.
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::ProviderError;

/// A completed upstream response. `body` is the raw bytes; callers decode.
#[derive(Debug, Clone)]
pub struct SentResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

const MAX_ATTEMPTS: u32 = 3;
const BACKOFF_MS: [u64; 3] = [250, 1_000, 4_000];
const RETRY_AFTER_CAP_MS: u64 = 30_000;

/// Sends one request with retries.
///
/// Retries retryable outcomes (429, 5xx, network errors, timeouts) up to
/// `MAX_ATTEMPTS` total sends with exponential backoff (250 ms, 1 s, 4 s,
/// ±20% jitter), honouring `Retry-After` seconds capped at 30 s. A non-retryable
/// status returns `Upstream` immediately. The whole operation is bounded by
/// `timeout_ms`.
pub async fn execute_with_retries(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&serde_json::Value>,
    timeout_ms: u64,
) -> Result<SentResponse, ProviderError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ProviderError::Timeout);
        }
        let mut req = client.request(
            reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::POST),
            url,
        );
        for (name, value) in headers {
            req = req.header(name, value);
        }
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let send_result = tokio::time::timeout(remaining, req.send()).await;
        let response = match send_result {
            Err(_) => {
                if attempt < MAX_ATTEMPTS {
                    backoff(attempt, None, deadline).await;
                    continue;
                }
                return Err(ProviderError::Timeout);
            }
            Ok(Err(err)) => {
                if err.is_timeout() {
                    if attempt < MAX_ATTEMPTS {
                        backoff(attempt, None, deadline).await;
                        continue;
                    }
                    return Err(ProviderError::Timeout);
                }
                if attempt < MAX_ATTEMPTS {
                    tracing::warn!(
                        attempt = attempt,
                        "retrying upstream request after network error"
                    );
                    backoff(attempt, None, deadline).await;
                    continue;
                }
                return Err(ProviderError::Network(err));
            }
            Ok(Ok(r)) => r,
        };
        let status = response.status().as_u16();
        let mut response_headers = BTreeMap::new();
        for (name, value) in response.headers().iter() {
            if let Ok(s) = value.to_str() {
                response_headers.insert(name.as_str().to_string(), s.to_string());
            }
        }
        let retry_after = response_headers
            .get("retry-after")
            .and_then(|s| s.parse::<u64>().ok());
        let remaining = deadline.saturating_duration_since(Instant::now());
        let body_bytes = match tokio::time::timeout(remaining, response.bytes()).await {
            Err(_) => return Err(ProviderError::Timeout),
            Ok(Err(err)) => {
                if err.is_timeout() {
                    return Err(ProviderError::Timeout);
                }
                return Err(ProviderError::Network(err));
            }
            Ok(Ok(b)) => b.to_vec(),
        };
        if is_retryable_status(status) {
            if attempt < MAX_ATTEMPTS {
                tracing::warn!(
                    attempt = attempt,
                    status = status,
                    "retrying upstream request"
                );
                backoff(attempt, retry_after, deadline).await;
                continue;
            }
            return Err(ProviderError::Upstream { status });
        }
        if status >= 400 {
            return Err(ProviderError::Upstream { status });
        }
        return Ok(SentResponse {
            status,
            headers: response_headers,
            body: body_bytes,
        });
    }
}

fn is_retryable_status(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

async fn backoff(attempt: u32, retry_after_secs: Option<u64>, deadline: Instant) {
    let delay = match retry_after_secs {
        Some(secs) => Duration::from_millis((secs * 1_000).min(RETRY_AFTER_CAP_MS)),
        None => {
            let idx = (attempt - 1) as usize;
            let base_ms = BACKOFF_MS.get(idx).copied().unwrap_or(4_000);
            Duration::from_millis(jittered(base_ms))
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let sleep_for = delay.min(remaining);
    if !sleep_for.is_zero() {
        tokio::time::sleep(sleep_for).await;
    }
}

/// Base backoff with ±20% jitter derived from wall-clock nanoseconds, so no
/// extra dependency is needed.
fn jittered(base_ms: u64) -> u64 {
    if base_ms == 0 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() % 1_000_000_000);
    let quarter = base_ms / 5;
    let shift = (nanos % (quarter.saturating_mul(2).max(1)) as u128) as u64;
    base_ms + shift.saturating_sub(quarter)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{is_retryable_status, jittered};

    #[test]
    fn status_retry_rules() {
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(503));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(200));
        assert!(!is_retryable_status(301));
    }

    #[test]
    fn jitter_stays_in_band() {
        for _ in 0..200 {
            let j = jittered(1_000);
            assert!((800..=1_200).contains(&j));
        }
        assert_eq!(jittered(0), 0);
    }
}

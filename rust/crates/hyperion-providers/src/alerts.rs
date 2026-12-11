//! Slack incoming webhooks and the PagerDuty Events API v2: one JSON POST per delivery attempt,
//! with the status the provider answered and nothing else.
//!
//! There is no retry loop here on purpose. An alert delivery is a job, so the queue owns the
//! back-off; this module reports a status the handler can classify, and the provider's
//! `Retry-After` so a 429 is honoured instead of guessed. The response body is never read: it may
//! echo the message, and nothing of it belongs in the database or a log line.
//!
//! The endpoint configuration lives here too, so the server (which validates a URL when it is
//! saved) and the worker (which posts to it) read one copy of the defaults.

use std::time::Duration;

use hyperion_core::config::{self, ConfigError, Lookup};
use serde_json::Value;

use crate::error::ProviderError;
use crate::http_client::{EgressPolicy, build_client, parse_retry_after};

/// The Slack incoming-webhook origins a channel URL may use.
pub const DEFAULT_SLACK_BASE_URLS: [&str; 2] =
    ["https://hooks.slack.com", "https://hooks.slack-gov.com"];

/// The PagerDuty Events API v2 endpoints, by the channel's region.
pub const DEFAULT_PAGERDUTY_US_URL: &str = "https://events.pagerduty.com/v2/enqueue";
pub const DEFAULT_PAGERDUTY_EU_URL: &str = "https://events.eu.pagerduty.com/v2/enqueue";

/// How long one delivery attempt may take. The job queue retries what times out.
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(10);

/// Where alert deliveries go. One value for the server and the worker, built from the environment
/// at startup; the defaults are the production endpoints, and a test or a self-hosted check may
/// point them at a local catcher without any other change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertEndpoints {
    /// Origins a Slack channel URL must start with, without a trailing slash.
    pub slack_base_urls: Vec<String>,
    pub pagerduty_us_url: String,
    pub pagerduty_eu_url: String,
}

impl Default for AlertEndpoints {
    fn default() -> Self {
        Self {
            slack_base_urls: DEFAULT_SLACK_BASE_URLS
                .iter()
                .map(|base| (*base).to_owned())
                .collect(),
            pagerduty_us_url: DEFAULT_PAGERDUTY_US_URL.to_owned(),
            pagerduty_eu_url: DEFAULT_PAGERDUTY_EU_URL.to_owned(),
        }
    }
}

impl AlertEndpoints {
    /// Reads `HYPERION_SLACK_WEBHOOK_BASE_URLS`, `HYPERION_PAGERDUTY_US_URL` and
    /// `HYPERION_PAGERDUTY_EU_URL`.
    ///
    /// # Errors
    /// [`ConfigError`] naming the first variable whose value is not a comma-separated list of
    /// http(s) URLs.
    pub fn from_lookup(lookup: Lookup<'_>) -> Result<Self, ConfigError> {
        let slack_base_urls = match config::optional(lookup, "HYPERION_SLACK_WEBHOOK_BASE_URLS")? {
            None => Self::default().slack_base_urls,
            Some(value) => split_urls("HYPERION_SLACK_WEBHOOK_BASE_URLS", &value)?,
        };
        let pagerduty_us_url = match config::optional(lookup, "HYPERION_PAGERDUTY_US_URL")? {
            None => DEFAULT_PAGERDUTY_US_URL.to_owned(),
            Some(value) => single_url("HYPERION_PAGERDUTY_US_URL", &value)?,
        };
        let pagerduty_eu_url = match config::optional(lookup, "HYPERION_PAGERDUTY_EU_URL")? {
            None => DEFAULT_PAGERDUTY_EU_URL.to_owned(),
            Some(value) => single_url("HYPERION_PAGERDUTY_EU_URL", &value)?,
        };
        Ok(Self {
            slack_base_urls,
            pagerduty_us_url,
            pagerduty_eu_url,
        })
    }

    /// The configured origin a Slack URL starts with, or `None` when it is not an allowed one. The
    /// match is on whole path segments: `https://hooks.slack.com.evil.test/…` is not accepted.
    #[must_use]
    pub fn slack_base_for(&self, url: &str) -> Option<&str> {
        let url = url.trim();
        self.slack_base_urls
            .iter()
            .find(|base| {
                url.strip_prefix(base.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .map(String::as_str)
    }

    /// The Events API endpoint for a channel's region.
    #[must_use]
    pub fn pagerduty_url(&self, region: &str) -> &str {
        if region == "eu" {
            &self.pagerduty_eu_url
        } else {
            &self.pagerduty_us_url
        }
    }
}

fn split_urls(variable: &'static str, value: &str) -> Result<Vec<String>, ConfigError> {
    let mut urls = Vec::new();
    for part in value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        urls.push(single_url(variable, part)?);
    }
    if urls.is_empty() {
        return Err(ConfigError::new(variable, "must name at least one URL"));
    }
    Ok(urls)
}

fn single_url(variable: &'static str, value: &str) -> Result<String, ConfigError> {
    let value = value.trim().trim_end_matches('/').to_owned();
    if value.starts_with("http://") || value.starts_with("https://") {
        Ok(value)
    } else {
        Err(ConfigError::new(
            variable,
            "must be an http:// or https:// URL",
        ))
    }
}

/// What the provider answered. `retry_after` is the provider's own delay, already parsed and
/// capped like every other outbound call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertAnswer {
    pub status: u16,
    pub retry_after: Option<Duration>,
}

impl AlertAnswer {
    /// True for a 2xx.
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// True when another attempt could succeed: rate limiting or the provider's own failure.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.status == 429 || (500..=599).contains(&self.status)
    }
}

/// Sends alert bodies with the same egress rules as targets and webhooks.
#[derive(Clone)]
pub struct AlertClient {
    client: reqwest::Client,
    policy: EgressPolicy,
}

impl AlertClient {
    /// # Errors
    /// [`ProviderError::Config`] when the HTTP client cannot be built.
    pub fn new(policy: &EgressPolicy) -> Result<Self, ProviderError> {
        Ok(Self {
            client: build_client(policy)?,
            policy: policy.clone(),
        })
    }

    /// POSTs `body` as JSON to `url`, once. A refusal by the egress policy is an error; any answer
    /// the provider gives is returned with its status.
    ///
    /// # Errors
    /// [`ProviderError::Config`] when the egress policy refuses the address,
    /// [`ProviderError::Timeout`] when the attempt ran out of time, and
    /// [`ProviderError::Network`] when the call did not complete.
    pub async fn post(&self, url: &str, body: &Value) -> Result<AlertAnswer, ProviderError> {
        self.policy.check_url(url)?;
        let response = self
            .client
            .post(url)
            .header("content-type", "application/json")
            .timeout(DELIVERY_TIMEOUT)
            .json(body)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    ProviderError::Timeout
                } else {
                    ProviderError::Network(error.without_url())
                }
            })?;
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(parse_retry_after);
        Ok(AlertAnswer {
            status: response.status().as_u16(),
            retry_after,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]
    use super::*;

    fn lookup(
        pairs: &[(&'static str, &'static str)],
    ) -> impl Fn(&'static str) -> Result<Option<String>, ConfigError> {
        move |name| {
            Ok(pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned()))
        }
    }

    #[test]
    fn defaults_are_the_production_endpoints() {
        let endpoints = AlertEndpoints::from_lookup(&lookup(&[])).unwrap();
        assert_eq!(endpoints.slack_base_urls, DEFAULT_SLACK_BASE_URLS);
        assert_eq!(
            endpoints.pagerduty_url("us"),
            "https://events.pagerduty.com/v2/enqueue"
        );
        assert_eq!(
            endpoints.pagerduty_url("eu"),
            "https://events.eu.pagerduty.com/v2/enqueue"
        );
    }

    #[test]
    fn a_configured_base_must_cover_the_whole_origin() {
        let endpoints = AlertEndpoints::from_lookup(&lookup(&[(
            "HYPERION_SLACK_WEBHOOK_BASE_URLS",
            "http://127.0.0.1:8099/, https://hooks.slack-gov.com, https://hooks.slack.com",
        )]))
        .unwrap();
        assert_eq!(
            endpoints.slack_base_for("http://127.0.0.1:8099/services/T000/B000/xxxx"),
            Some("http://127.0.0.1:8099")
        );
        assert_eq!(
            endpoints.slack_base_for("https://hooks.slack-gov.com/services/T000/B000/xxxx"),
            Some("https://hooks.slack-gov.com")
        );
        // A longer host that merely starts with the base string is another origin.
        assert_eq!(
            endpoints.slack_base_for("https://hooks.slack.com.evil.test/services/T000"),
            None
        );
        assert_eq!(
            endpoints.slack_base_for("https://hooks.slack.com/services/T000"),
            Some("https://hooks.slack.com")
        );
    }

    #[test]
    fn a_bad_endpoint_variable_names_itself() {
        let error = AlertEndpoints::from_lookup(&lookup(&[(
            "HYPERION_PAGERDUTY_EU_URL",
            "ftp://events.example.test",
        )]))
        .unwrap_err();
        assert_eq!(error.variable, "HYPERION_PAGERDUTY_EU_URL");
        let error = AlertEndpoints::from_lookup(&lookup(&[(
            "HYPERION_SLACK_WEBHOOK_BASE_URLS",
            "not a url",
        )]))
        .unwrap_err();
        assert_eq!(error.variable, "HYPERION_SLACK_WEBHOOK_BASE_URLS");
    }

    #[test]
    fn an_answer_classifies_retryable_statuses() {
        let answer = |status| AlertAnswer {
            status,
            retry_after: None,
        };
        assert!(answer(200).is_accepted());
        assert!(answer(204).is_accepted());
        assert!(!answer(400).is_accepted());
        assert!(answer(429).is_retryable());
        assert!(answer(503).is_retryable());
        assert!(!answer(404).is_retryable());
        assert!(!answer(200).is_retryable());
    }
}

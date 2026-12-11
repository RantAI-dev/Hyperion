//! The one call every tool makes: an HTTP request against the Hyperion API.
//!
//! `path_and_query` is a path with an optional `?` query, never a full URL. `auth` is the
//! caller's `Authorization` header value; a backend with its own key ignores it. `body` is sent
//! as JSON, except a string, which is sent raw — the one raw body the API reads is a suite's
//! YAML source. A `2xx` answer is `(status, json)`; a body that is not JSON, such as that YAML,
//! comes back as a string.
use async_trait::async_trait;
use axum::http::StatusCode;
use serde_json::Value;

/// What a tool call needs from the API, in one call.
#[async_trait]
pub trait Backend: Send + Sync + Clone + 'static {
    /// Runs `method path_and_query` with the auth header and body, returning the status and the
    /// body parsed as JSON (or as a string when the API answered with plain text).
    async fn request(
        &self,
        method: &str,
        path_and_query: &str,
        auth: Option<&str>,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), BackendError>;
}

/// The request never reached the API, so there is no response to forward.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The API did not answer. The reason is for the log, never for the tool result.
    #[error("the Hyperion API could not be reached: {reason}")]
    Transport {
        /// What happened, for a person reading the log. Never shown to the agent.
        reason: String,
    },
}

impl BackendError {
    /// A transport failure whose detail only the log may carry.
    #[must_use]
    pub fn transport(reason: impl Into<String>) -> Self {
        Self::Transport {
            reason: reason.into(),
        }
    }
}

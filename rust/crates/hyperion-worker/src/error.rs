//! The error a handler returns, and what the loop does with it.
//!
//! `last_error` stores the registry code only: an upstream body, SQL or a secret must never reach
//! the job row. The detail goes to the log at the same moment.

use std::time::Duration;

/// How one job attempt ended.
#[derive(Debug, Clone)]
pub struct JobError {
    /// A row of `.agents/error-codes.tsv`.
    pub code: &'static str,
    /// Whether another attempt could succeed. A permanent error fails the job at once.
    pub retryable: bool,
    /// What an operator needs in the log; never stored, never returned.
    pub detail: Option<String>,
    /// The worker no longer holds the job's lease, so the attempt changed nothing and must not be
    /// counted as a failure.
    pub lease_lost: bool,
    /// A dependency asked for a specific delay before the next attempt (`Retry-After`). It replaces
    /// the queue's exponential back-off; `None` lets the queue decide.
    pub retry_after: Option<Duration>,
}

impl JobError {
    /// The job cannot succeed by being retried.
    #[must_use]
    pub fn permanent(code: &'static str) -> Self {
        Self {
            code,
            retryable: false,
            detail: None,
            lease_lost: false,
            retry_after: None,
        }
    }

    /// Another attempt could succeed.
    #[must_use]
    pub fn transient(code: &'static str) -> Self {
        Self {
            code,
            retryable: true,
            detail: None,
            lease_lost: false,
            retry_after: None,
        }
    }

    /// Something went wrong on our side; retry it.
    #[must_use]
    pub fn internal(detail: impl Into<String>) -> Self {
        Self {
            code: "internal",
            retryable: true,
            detail: Some(detail.into()),
            lease_lost: false,
            retry_after: None,
        }
    }

    /// A configuration or code problem another attempt will not fix.
    #[must_use]
    pub fn broken(detail: impl Into<String>) -> Self {
        Self {
            code: "internal",
            retryable: false,
            detail: Some(detail.into()),
            lease_lost: false,
            retry_after: None,
        }
    }

    /// The row the job names is gone or belongs to another tenant.
    #[must_use]
    pub fn not_found() -> Self {
        Self::permanent("not_found")
    }

    /// A dependency failed; retry.
    #[must_use]
    pub fn upstream(detail: impl Into<String>) -> Self {
        Self {
            code: "upstream_failed",
            retryable: true,
            detail: Some(detail.into()),
            lease_lost: false,
            retry_after: None,
        }
    }

    /// A dependency answered too slowly; retry.
    #[must_use]
    pub fn timeout() -> Self {
        Self::transient("timeout")
    }

    /// Adds an operator-facing cause. It stays in the log and is never stored.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Delays the next attempt by what a dependency asked for.
    #[must_use]
    pub fn with_retry_after(mut self, delay: Duration) -> Self {
        self.retry_after = Some(delay);
        self
    }

    /// The queue requeued this job as stale and another worker may hold it now. The handler rolled
    /// back, so nothing it wrote survives; the loop logs it and does not count it as a failure.
    #[must_use]
    pub fn lease_lost() -> Self {
        Self {
            code: "conflict",
            retryable: false,
            detail: Some("the job lease was lost before the final commit".to_owned()),
            lease_lost: true,
            retry_after: None,
        }
    }

    /// A job kind this build does not handle.
    #[must_use]
    pub fn unknown_kind() -> Self {
        Self::broken("the job kind has no handler in this worker")
    }
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The code, not the detail: a log line must not carry an upstream body.
        f.write_str(self.code)
    }
}

impl std::error::Error for JobError {}

impl From<hyperion_db::DbError> for JobError {
    fn from(error: hyperion_db::DbError) -> Self {
        match error {
            hyperion_db::DbError::NotFound => Self::not_found(),
            hyperion_db::DbError::Invalid(reason) => Self::broken(reason),
            hyperion_db::DbError::Conflict(_) => {
                Self::broken("the job conflicts with stored state")
            }
            other => Self::internal(other.to_string()),
        }
    }
}

impl From<sqlx::Error> for JobError {
    fn from(_: sqlx::Error) -> Self {
        // The driver text can quote row values, so it stays out of the log as well.
        Self::internal("a database operation failed")
    }
}

impl From<hyperion_providers::ProviderError> for JobError {
    fn from(error: hyperion_providers::ProviderError) -> Self {
        use hyperion_providers::ProviderError;
        match error {
            ProviderError::Timeout => Self::timeout(),
            ProviderError::Network(_) => Self::transient("upstream_failed"),
            ProviderError::Upstream { .. } => Self::upstream("an upstream call failed"),
            ProviderError::Config(message) => Self::broken(message),
            ProviderError::Template(message) => Self::broken(message),
            ProviderError::Response(message) => Self::upstream(message),
            ProviderError::MissingSecret(name) => {
                Self::broken(format!("the secret {name} is not set"))
            }
        }
    }
}

impl From<hyperion_eval::EvalError> for JobError {
    fn from(error: hyperion_eval::EvalError) -> Self {
        match error {
            hyperion_eval::EvalError::Config(message) => Self::broken(message),
            hyperion_eval::EvalError::Render(message) => Self::broken(message.to_string()),
            hyperion_eval::EvalError::Observer(message) => Self::internal(message),
        }
    }
}

/// Why a worker process could not start or keep running.
#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error("{0}")]
    Config(#[from] crate::config::ConfigError),
    #[error("the database could not be reached")]
    Database(#[from] hyperion_db::DbError),
    #[error("the HTTP client could not be built")]
    Client,
}

//! Provider error types.

/// An error from calling a target or judge.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("template error: {0}")]
    Template(String),
    #[error("upstream returned status {status}")]
    Upstream { status: u16 },
    #[error("upstream response could not be read: {0}")]
    Response(String),
    #[error("timed out")]
    Timeout,
    #[error("network error")]
    Network(#[source] reqwest::Error),
    #[error("secret {0} is not set")]
    MissingSecret(String),
}

impl ProviderError {
    /// Whether the call may succeed if retried: 429, 5xx, timeouts and network errors.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Upstream { status } => *status == 429 || (*status >= 500 && *status <= 599),
            Self::Timeout | Self::Network(_) => true,
            Self::Config(_) | Self::Template(_) | Self::Response(_) | Self::MissingSecret(_) => {
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::ProviderError;

    #[test]
    fn retryable_states() {
        assert!(ProviderError::Upstream { status: 429 }.is_retryable());
        assert!(ProviderError::Upstream { status: 500 }.is_retryable());
        assert!(ProviderError::Upstream { status: 503 }.is_retryable());
        assert!(ProviderError::Upstream { status: 599 }.is_retryable());
        assert!(!ProviderError::Upstream { status: 400 }.is_retryable());
        assert!(!ProviderError::Upstream { status: 404 }.is_retryable());
        assert!(!ProviderError::Upstream { status: 200 }.is_retryable());
        assert!(ProviderError::Timeout.is_retryable());
        assert!(!ProviderError::Config("x".into()).is_retryable());
        assert!(!ProviderError::Template("x".into()).is_retryable());
        assert!(!ProviderError::Response("x".into()).is_retryable());
        assert!(!ProviderError::MissingSecret("X".into()).is_retryable());
    }
}

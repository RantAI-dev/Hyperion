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

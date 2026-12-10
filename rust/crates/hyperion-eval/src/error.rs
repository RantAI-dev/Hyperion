//! Error type of the runner.
use hyperion_core::RenderError;

/// Why a run could not be produced at all.
///
/// A target or judge failure is not one of these: it becomes the `error` of the trial it
/// happened in, so one bad call does not discard the trials that finished.
#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    #[error("the run plan is not valid: {0}")]
    Config(String),
    #[error("the progress observer failed: {0}")]
    Observer(String),
    #[error("{0}")]
    Render(#[from] RenderError),
}

//! How a caller follows a run: the worker persists each trial, the CLI prints a line.
use hyperion_core::TrialResult;

use crate::error::EvalError;

/// Receives every finished trial, in completion order, plus a cancellation poll.
#[async_trait::async_trait]
pub trait RunObserver: Send + Sync {
    /// `done` counts trials finished so far, `total` the trials the plan scheduled.
    ///
    /// # Errors
    /// Whatever the observer could not do (a failed database write). The run stops.
    async fn trial_finished(
        &self,
        trial: &TrialResult,
        done: u32,
        total: u32,
    ) -> Result<(), EvalError>;

    /// Polled before every trial; `true` stops scheduling new ones.
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// An observer that does nothing, for a run nobody follows.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopObserver;

#[async_trait::async_trait]
impl RunObserver for NoopObserver {
    async fn trial_finished(
        &self,
        _trial: &TrialResult,
        _done: u32,
        _total: u32,
    ) -> Result<(), EvalError> {
        Ok(())
    }
}

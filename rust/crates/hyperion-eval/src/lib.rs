//! The evaluation runner: expands a suite into trials, calls the target and judges, scores each
//! trial with the rules in `hyperion-core`, enforces the budget and aggregates the result.
//!
//! The worker follows a run through [`RunObserver`]; the CLI prints it. The [`report`] module turns
//! a finished run into JSON, JUnit XML or a standalone HTML page, so the CLI and the API serve the
//! same report.
use std::sync::Arc;
mod error;
mod observer;
mod plan;
pub mod report;
mod runner;
mod time;

#[cfg(test)]
mod simulate_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_templates;

pub use error::EvalError;
pub use observer::{NoopObserver, RunObserver};
pub use plan::{Estimate, RunPlan, estimate};
pub use report::{RunReport, finish, required_keys};
pub use runner::Runner;

/// The judge that scores assertions and the simulated user that plays the user of a simulated
/// case, both from the same configuration. Shared by the CLI and the worker.
pub type JudgeAndSimulator = (
    Option<Arc<dyn hyperion_providers::Judge>>,
    Option<Arc<dyn hyperion_providers::Simulator>>,
);

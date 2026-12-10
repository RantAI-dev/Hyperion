//! The evaluation runner: expands a suite into trials, calls the target and judges, scores each
//! trial with the rules in `hyperion-core`, enforces the budget and aggregates the result.
//!
//! The worker persists trials through [`RunObserver`]; the CLI prints them. Nothing here reads a
//! file, a database or a terminal.
mod error;
mod observer;
mod plan;
mod report;
mod runner;
mod time;

#[cfg(test)]
mod tests;

pub use error::EvalError;
pub use observer::{NoopObserver, RunObserver};
pub use plan::{Estimate, RunPlan, estimate};
pub use report::{RunReport, finish, required_keys};
pub use runner::Runner;

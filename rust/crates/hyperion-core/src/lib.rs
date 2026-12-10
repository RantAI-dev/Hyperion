//! Pure domain of Hyperion: the suite format, assertions, scores, run summaries, comparison and
//! gate rules. No I/O lives here; every other crate depends on this one.

pub mod assertion;
pub mod money;
pub mod output;
pub mod redteam;
pub mod run;
pub mod score;
pub mod suite;

pub use assertion::{Assertion, AssertionKind, MetricFamily};
pub use money::MicroUsd;
pub use output::{Message, Role, TargetOutput, TokenUsage, ToolCall};
pub use run::{CaseOutcome, RunStatus, RunSummary, TrialResult};
pub use score::{Score, ScoreSource};
pub use suite::{CaseInput, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec, TriggerKind};

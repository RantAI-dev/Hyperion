//! Pure domain of Hyperion: the suite format, assertions, scores, run summaries, comparison and
//! gate rules. No I/O lives here; every other crate depends on this one.

pub mod aggregate;
pub mod assertion;
pub mod compare;
pub mod config;
pub mod gate;
pub mod import;
pub mod inherit;
pub mod judge;
pub mod judge_templates;
pub mod money;
pub mod output;
pub mod redteam;
pub mod render;
pub mod rules;
pub mod run;
pub mod score;
pub mod stats;
pub mod suite;

pub use aggregate::{case_outcome, summarize, trial_passed};
pub use assertion::{Assertion, AssertionKind, DEFAULT_SCORER_TIMEOUT_MS, MetricFamily};
pub use compare::{
    CaseChange, CaseComparison, ComparisonReport, TemplateChange, TemplateVersion, compare,
};
pub use gate::{GateReason, GateReasonCode, GateResult, GateSpec, evaluate_gate};
pub use import::{ImportError, ImportReport, ImportWarning, from_deepeval, from_promptfoo};
pub use inherit::{CaseOrigin, InheritError, ResolvedSuite, resolve};
pub use judge::{JudgeConfig, JudgeConfigError};
pub use judge_templates::{
    Catalogue, CatalogueError, Example, ExpandError, ExpandedAssertion, FindError, Localized, Need,
    Template, TemplateAssertion, catalogue, expand, find,
};
pub use money::MicroUsd;
pub use output::{
    AttackSummary, ConversationEnd, ConversationMessage, Message, MessageToolCall, Role,
    TargetOutput, TokenUsage, ToolCall, attack_counts,
};
pub use render::{RenderError, render_case};
pub use rules::{
    InjectionMatch, PII_KINDS, PiiMatch, PreparedAssertion, RuleContext, detect_injection,
    detect_language, detect_pii, evaluate_rule, extract_json, is_refusal, redact_pii,
};
pub use run::{CaseOutcome, MetricTemplate, RunStatus, RunSummary, TrialResult};
pub use score::{Score, ScoreSource};
pub use stats::{mean, percentile, wilson_interval};
pub use suite::{
    AttackSpec, AttackStrategy, CaseInput, CasePolicy, CaseSpec, SimulateSpec, SuiteDefaults,
    SuiteSpec, TriggerKind, is_language_tag,
};

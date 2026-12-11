use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::money::MicroUsd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreSource {
    /// A deterministic rule metric computed in `hyperion-core`.
    Rule,
    /// An LLM judge.
    Judge,
    /// A person, in an annotation queue or a review.
    Human,
    /// End-user feedback from a host application (thumbs up or down).
    Feedback,
    /// User-written code: an `http` or `script` assertion, or a production score posted through
    /// the API.
    Code,
}

/// One metric's verdict on one output. `value` is always within `0.0..=1.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    /// The assertion's `metric` name, or its kind when it has none (`contains`, `llm_rubric`).
    pub metric: String,
    pub value: f64,
    pub is_passed: bool,
    pub source: ScoreSource,
    /// Why, in a sentence: the rule that failed or the judge's reasoning.
    #[serde(default)]
    pub reason: Option<String>,
    /// What producing this score cost, in micro-USD: the judge call's price for a judge score, 0
    /// for a deterministic rule or a person, `None` when the judge's model has no price row.
    #[serde(default)]
    pub cost_micro_usd: Option<MicroUsd>,
    /// The assertion this score came from, serialized. For a template reference this carries the
    /// resolved `version` and `language`, so two runs on different versions are not silently
    /// compared. Null for scores written before this field existed.
    #[serde(default)]
    pub assertion: Value,
}

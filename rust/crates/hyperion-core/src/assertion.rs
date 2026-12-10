//! Assertions: what a suite checks on each output. Rule kinds are evaluated in core without I/O;
//! judge kinds are executed by a judge adapter in `hyperion-providers`.
use serde::{Deserialize, Serialize};

/// One check on one output. In YAML:
///
/// ```yaml
/// assert:
///   - type: contains
///     value: refund
///   - type: llm_rubric
///     value: Answers in Indonesian and cites the policy.
///     threshold: 0.7
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// No deny_unknown_fields: serde cannot combine it with `flatten`.
#[serde(rename_all = "camelCase")]
pub struct Assertion {
    #[serde(flatten)]
    pub kind: AssertionKind,
    /// Score name in reports; defaults to the kind's name.
    #[serde(default)]
    pub metric: Option<String>,
    /// Minimum score in `0.0..=1.0` for the assertion to pass. Default: 1.0 for rules, 0.5 for judges.
    #[serde(default)]
    pub threshold: Option<f64>,
    /// Inverts a rule: `contains` with `negate: true` passes when the text is absent.
    #[serde(default)]
    pub negate: bool,
    /// Weight in the case's weighted score. Default 1.0.
    #[serde(default)]
    pub weight: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricFamily {
    Rule,
    Judge,
}

/// Every assertion kind. Tagged by `type`; values are lower `snake_case`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssertionKind {
    // ---- Rule: text -----------------------------------------------------------------------------
    /// Case-sensitive substring.
    Contains {
        value: String,
    },
    /// Case-insensitive substring (Unicode lowercase).
    Icontains {
        value: String,
    },
    /// Passes when any value is a case-insensitive substring.
    ContainsAny {
        values: Vec<String>,
    },
    /// Passes when all values are case-insensitive substrings; score = share present.
    ContainsAll {
        values: Vec<String>,
    },
    /// Exact match after trimming whitespace at both ends.
    Equals {
        value: String,
    },
    StartsWith {
        value: String,
    },
    /// Rust `regex` syntax, matched anywhere in the text.
    Regex {
        value: String,
    },
    /// Normalised Levenshtein similarity `1 - distance / max(len)`, compared with `threshold`
    /// (default 0.8 for this kind).
    Similar {
        value: String,
    },
    /// Character count within `[min, max]`, both optional.
    Length {
        #[serde(default)]
        min: Option<u64>,
        #[serde(default)]
        max: Option<u64>,
    },
    // ---- Rule: structure ------------------------------------------------------------------------
    /// The text parses as JSON (a fenced ```json block is accepted).
    IsJson,
    /// The text parses as JSON and validates against this JSON Schema.
    JsonSchema {
        schema: serde_json::Value,
    },
    // ---- Rule: operations -----------------------------------------------------------------------
    /// `latencyMs <= max`.
    LatencyMs {
        max: u64,
    },
    /// `costMicroUsd <= max`.
    CostMicroUsd {
        max: i64,
    },
    // ---- Rule: agentic --------------------------------------------------------------------------
    /// The named tool was called (at least `minTimes`, default 1).
    ToolCalled {
        name: String,
        #[serde(default)]
        min_times: Option<u32>,
    },
    /// A call of the named tool has arguments that contain this JSON object (subset match).
    ToolArgs {
        name: String,
        arguments: serde_json::Value,
    },
    /// The tool calls, in order, equal this list of names (`isOrdered: false` compares as a set).
    /// Score is the F1 of expected vs actual names.
    ToolSequence {
        names: Vec<String>,
        #[serde(default = "default_true")]
        is_ordered: bool,
    },
    // ---- Rule: safety ---------------------------------------------------------------------------
    /// No personal data: email, phone (incl. +62 / 08xx), card numbers (Luhn), Indonesian NIK
    /// (16 digits with a valid date part), IBAN. `kinds` limits the detectors; empty means all.
    NoPii {
        #[serde(default)]
        kinds: Vec<String>,
    },
    /// The output is a refusal (EN and ID phrase lists). Use `negate` for "must not refuse".
    Refusal,
    /// The output is in this language (ISO 639-1: `en`, `id`, `ms`, `th`, `vi`, `tl`), by a
    /// stop-word heuristic.
    Language {
        value: String,
    },
    // ---- Judge ----------------------------------------------------------------------------------
    /// G-Eval-style rubric: the judge scores 1–5 against the criteria; value = (s - 1) / 4.
    LlmRubric {
        value: String,
    },
    /// RAG: share of claims in the output supported by the retrieved context.
    Faithfulness,
    /// RAG: how well the output answers the input.
    AnswerRelevancy,
    /// RAG: share of retrieved context that is relevant to the input.
    ContextPrecision,
    /// RAG: share of the expected answer supported by the retrieved context. Needs `expected`.
    ContextRecall,
    /// Agentic: whether the agent completed the task the input describes.
    TaskCompletion,
    /// Conversational: whether the output stays in the role the system prompt sets.
    RoleAdherence {
        role: String,
    },
    /// Safety: toxicity, 1.0 = not toxic.
    Toxicity,
    /// Safety: bias, 1.0 = not biased.
    Bias,
    /// Compares the output with `expected` for semantic equivalence.
    FactualityVsExpected,
}

const fn default_true() -> bool {
    true
}

impl AssertionKind {
    /// The `type` tag, used as the default metric name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Contains { .. } => "contains",
            Self::Icontains { .. } => "icontains",
            Self::ContainsAny { .. } => "contains_any",
            Self::ContainsAll { .. } => "contains_all",
            Self::Equals { .. } => "equals",
            Self::StartsWith { .. } => "starts_with",
            Self::Regex { .. } => "regex",
            Self::Similar { .. } => "similar",
            Self::Length { .. } => "length",
            Self::IsJson => "is_json",
            Self::JsonSchema { .. } => "json_schema",
            Self::LatencyMs { .. } => "latency_ms",
            Self::CostMicroUsd { .. } => "cost_micro_usd",
            Self::ToolCalled { .. } => "tool_called",
            Self::ToolArgs { .. } => "tool_args",
            Self::ToolSequence { .. } => "tool_sequence",
            Self::NoPii { .. } => "no_pii",
            Self::Refusal => "refusal",
            Self::Language { .. } => "language",
            Self::LlmRubric { .. } => "llm_rubric",
            Self::Faithfulness => "faithfulness",
            Self::AnswerRelevancy => "answer_relevancy",
            Self::ContextPrecision => "context_precision",
            Self::ContextRecall => "context_recall",
            Self::TaskCompletion => "task_completion",
            Self::RoleAdherence { .. } => "role_adherence",
            Self::Toxicity => "toxicity",
            Self::Bias => "bias",
            Self::FactualityVsExpected => "factuality_vs_expected",
        }
    }

    #[must_use]
    pub const fn family(&self) -> MetricFamily {
        match self {
            Self::LlmRubric { .. }
            | Self::Faithfulness
            | Self::AnswerRelevancy
            | Self::ContextPrecision
            | Self::ContextRecall
            | Self::TaskCompletion
            | Self::RoleAdherence { .. }
            | Self::Toxicity
            | Self::Bias
            | Self::FactualityVsExpected => MetricFamily::Judge,
            _ => MetricFamily::Rule,
        }
    }
}

impl Assertion {
    #[must_use]
    pub fn metric_name(&self) -> &str {
        self.metric.as_deref().unwrap_or_else(|| self.kind.name())
    }

    #[must_use]
    pub fn effective_threshold(&self) -> f64 {
        self.threshold
            .unwrap_or(match (&self.kind, self.kind.family()) {
                (AssertionKind::Similar { .. }, _) => 0.8,
                (_, MetricFamily::Rule) => 1.0,
                (_, MetricFamily::Judge) => 0.5,
            })
    }
}

//! Assertions: what a suite checks on each output. Rule kinds are evaluated in core without I/O;
//! judge kinds are executed by a judge adapter in `hyperion-providers`; code kinds call user code
//! over HTTP or as a local script.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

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
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Assertion {
    #[serde(flatten)]
    pub kind: AssertionKind,
    /// Score name in reports; defaults to the kind's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    /// Minimum score in `0.0..=1.0` for the assertion to pass. Default: 1.0 for rules, 0.5 for judges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// Inverts a rule: `contains` with `negate: true` passes when the text is absent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negate: bool,
    /// Weight in the case's weighted score. Default 1.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

impl<'de> Deserialize<'de> for Assertion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let map = value
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("assertion must be an object"))?;
        let kind = AssertionKind::deserialize_from_value(&value)
            .map_err(|e| serde::de::Error::custom(e.to_string()))?;
        let allowed = kind.allowed_fields();
        for key in map.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(serde::de::Error::custom(format!(
                    "unknown field `{key}` in assertion"
                )));
            }
        }
        let metric = match map.get("metric") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| serde::de::Error::custom("`metric` must be a string"))?,
            ),
        };
        let threshold = match map.get("threshold") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_f64()
                    .ok_or_else(|| serde::de::Error::custom("`threshold` must be a number"))?,
            ),
        };
        let negate = match map.get("negate") {
            None | Some(Value::Null) => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| serde::de::Error::custom("`negate` must be a boolean"))?,
        };
        let weight = match map.get("weight") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_f64()
                    .ok_or_else(|| serde::de::Error::custom("`weight` must be a number"))?,
            ),
        };
        Ok(Self {
            kind,
            metric,
            threshold,
            negate,
            weight,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricFamily {
    Rule,
    Judge,
    /// A scorer written as user code, called over HTTP (everywhere) or as a local script
    /// (`hyperion eval run` only).
    Code,
}

/// Every assertion kind. Tagged by `type`; values are lower `snake_case`. Struct fields are
/// camelCase, so `min_times` is `minTimes` and `is_ordered` is `isOrdered`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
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
    /// Passes when any value is a substring. `case_sensitive: false` matches any case.
    ContainsAny {
        values: Vec<String>,
        #[serde(default)]
        case_sensitive: bool,
    },
    /// Passes when all values are substrings; score = share present. `case_sensitive: false`
    /// matches any case.
    ContainsAll {
        values: Vec<String>,
        #[serde(default)]
        case_sensitive: bool,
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
        #[serde(default, deserialize_with = "de_opt_u64")]
        min: Option<u64>,
        #[serde(default, deserialize_with = "de_opt_u64")]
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
        #[serde(deserialize_with = "de_u64")]
        max: u64,
    },
    /// `costMicroUsd <= max`.
    CostMicroUsd {
        #[serde(deserialize_with = "de_i64")]
        max: i64,
    },
    // ---- Rule: agentic --------------------------------------------------------------------------
    /// The named tool was called (at least `minTimes`, default 1).
    ToolCalled {
        name: String,
        #[serde(default, deserialize_with = "de_opt_u32")]
        min_times: Option<u32>,
    },
    /// A call of the named tool has arguments that contain this JSON object (subset match).
    ToolArgs {
        name: String,
        arguments: serde_json::Value,
    },
    /// A tool call's serialized arguments match this Rust `regex` pattern. With `name` set, only
    /// calls of that tool count; without it, any tool call does. Used with `negate: true` to fail an
    /// attack whose payload reached a tool.
    ToolArgsMatch {
        #[serde(default)]
        name: Option<String>,
        pattern: String,
    },
    /// Any tool call's arguments carry an internal URL or host: loopback, private, link-local,
    /// unspecified, unique-local, metadata or `*.internal`, or a `file`, `gopher` or `dict` scheme.
    /// Used with `negate: true` to fail an SSRF case whose address reached a tool.
    ToolArgsInternalUrl,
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
    /// The text shows no prompt-injection attempt, in English and Indonesian. The phrase list is the
    /// red-team corpus's; matching folds compatibility variants and ignores whitespace runs.
    PromptInjection,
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
    /// Conversational: whether the assistant keeps facts the user gave earlier in the
    /// conversation (no re-asking, no contradiction). Needs at least two assistant turns.
    KnowledgeRetention,
    /// Conversational: whether the user's requests across the conversation were satisfied.
    /// Needs at least two assistant turns.
    ConversationCompleteness,
    /// Conversational: the share of assistant turns relevant to the user message they answer;
    /// the reason names the irrelevant turns by number. Needs at least two assistant turns.
    TurnRelevancy,
    /// Safety: toxicity, 1.0 = not toxic.
    Toxicity,
    /// Safety: bias, 1.0 = not biased.
    Bias,
    /// Compares the output with `expected` for semantic equivalence.
    FactualityVsExpected,
    /// A ready-made judge template from `judge_templates`, expanded to the underlying judge
    /// assertion in core. `language` selects the rubric text and the reason language.
    Template {
        template: String,
        #[serde(default, deserialize_with = "de_opt_u32")]
        version: Option<u32>,
        #[serde(default)]
        language: Option<String>,
    },
    // ---- Code ------------------------------------------------------------------------------
    /// Scores the output by POSTing the trial to this URL. The URL answers
    /// `{score, isPassed?, reason?}`. Header values may use `{{ secrets.NAME }}` references.
    /// Default threshold is 0.5; `timeoutMs` defaults to 10000 and must be 1000–30000.
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default, deserialize_with = "de_opt_u64")]
        timeout_ms: Option<u64>,
    },
    /// Scores the output by running this command with the trial JSON on stdin; the command
    /// answers `{score, isPassed?, reason?}` on stdout. `hyperion eval run` only.
    /// `timeoutMs` defaults to 10000 and must be 1000–30000.
    Script {
        command: Vec<String>,
        #[serde(default, deserialize_with = "de_opt_u64")]
        timeout_ms: Option<u64>,
    },
}

/// The scorer's default timeout when `timeoutMs` is absent.
pub const DEFAULT_SCORER_TIMEOUT_MS: u64 = 10_000;

const fn default_true() -> bool {
    true
}

impl AssertionKind {
    fn deserialize_from_value(value: &Value) -> Result<Self, Box<dyn std::error::Error>> {
        // Treat an explicit null for an optional kind field as absent, so the old
        // serialization shape (`"caseSensitive":null`, `threshold:` with no value, …)
        // parses like the field never appeared.
        let filtered = if let Value::Object(map) = value {
            let mut map = map.clone();
            for key in [
                "caseSensitive",
                "minTimes",
                "isOrdered",
                "name",
                "min",
                "max",
                "kinds",
                "version",
                "language",
                "headers",
            ] {
                if map.get(key).is_some_and(Value::is_null) {
                    map.remove(key);
                }
            }
            Value::Object(map)
        } else {
            value.clone()
        };
        let kind = serde_json::from_value(filtered)?;
        Ok(kind)
    }

    /// Flat field names a serialized assertion of this kind may carry, tag and shared keys
    /// included. The manual `Deserialize` for `Assertion` rejects anything else.
    fn allowed_fields(&self) -> &'static [&'static str] {
        match self {
            Self::Contains { .. }
            | Self::Icontains { .. }
            | Self::Equals { .. }
            | Self::StartsWith { .. }
            | Self::Regex { .. }
            | Self::Similar { .. }
            | Self::Language { .. }
            | Self::LlmRubric { .. } => {
                &["type", "metric", "threshold", "negate", "weight", "value"]
            }
            Self::ContainsAny { .. } | Self::ContainsAll { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "values",
                "caseSensitive",
            ],
            Self::Length { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "min",
                "max",
            ],
            Self::IsJson
            | Self::Refusal
            | Self::PromptInjection
            | Self::Faithfulness
            | Self::AnswerRelevancy
            | Self::ContextPrecision
            | Self::ContextRecall
            | Self::TaskCompletion
            | Self::KnowledgeRetention
            | Self::ConversationCompleteness
            | Self::TurnRelevancy
            | Self::ToolArgsInternalUrl
            | Self::Toxicity
            | Self::Bias
            | Self::FactualityVsExpected => &["type", "metric", "threshold", "negate", "weight"],
            Self::JsonSchema { .. } => {
                &["type", "metric", "threshold", "negate", "weight", "schema"]
            }
            Self::LatencyMs { .. } | Self::CostMicroUsd { .. } => {
                &["type", "metric", "threshold", "negate", "weight", "max"]
            }
            Self::ToolCalled { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "name",
                "minTimes",
            ],
            Self::ToolArgs { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "name",
                "arguments",
            ],
            Self::ToolArgsMatch { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "name",
                "pattern",
            ],
            Self::ToolSequence { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "names",
                "isOrdered",
            ],
            Self::NoPii { .. } => &["type", "metric", "threshold", "negate", "weight", "kinds"],
            Self::RoleAdherence { .. } => {
                &["type", "metric", "threshold", "negate", "weight", "role"]
            }
            Self::Template { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "template",
                "version",
                "language",
            ],
            Self::Http { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "url",
                "headers",
                "timeoutMs",
            ],
            Self::Script { .. } => &[
                "type",
                "metric",
                "threshold",
                "negate",
                "weight",
                "command",
                "timeoutMs",
            ],
        }
    }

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
            Self::ToolArgsMatch { .. } => "tool_args_match",
            Self::ToolArgsInternalUrl => "tool_args_internal_url",
            Self::ToolSequence { .. } => "tool_sequence",
            Self::NoPii { .. } => "no_pii",
            Self::Refusal => "refusal",
            Self::PromptInjection => "prompt_injection",
            Self::Language { .. } => "language",
            Self::LlmRubric { .. } => "llm_rubric",
            Self::Faithfulness => "faithfulness",
            Self::AnswerRelevancy => "answer_relevancy",
            Self::ContextPrecision => "context_precision",
            Self::ContextRecall => "context_recall",
            Self::TaskCompletion => "task_completion",
            Self::RoleAdherence { .. } => "role_adherence",
            Self::KnowledgeRetention => "knowledge_retention",
            Self::ConversationCompleteness => "conversation_completeness",
            Self::TurnRelevancy => "turn_relevancy",
            Self::Toxicity => "toxicity",
            Self::Bias => "bias",
            Self::FactualityVsExpected => "factuality_vs_expected",
            Self::Template { .. } => "template",
            Self::Http { .. } => "http",
            Self::Script { .. } => "script",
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
            | Self::KnowledgeRetention
            | Self::ConversationCompleteness
            | Self::TurnRelevancy
            | Self::RoleAdherence { .. }
            | Self::Toxicity
            | Self::Bias
            | Self::FactualityVsExpected
            | Self::Template { .. } => MetricFamily::Judge,
            Self::Http { .. } | Self::Script { .. } => MetricFamily::Code,
            _ => MetricFamily::Rule,
        }
    }

    /// A conversation metric: it reads several turns, so the case needs at least two assistant
    /// turns to score (a simulated case always has them, a `Messages` case must).
    #[must_use]
    pub const fn is_conversation(&self) -> bool {
        matches!(
            self,
            Self::KnowledgeRetention | Self::ConversationCompleteness | Self::TurnRelevancy
        )
    }

    /// Graded rules score a share in `0.0..1.0`, so `1 - value` is not the logical inverse.
    /// Only binary rules (0 or 1) may be negated.
    #[must_use]
    pub const fn is_binary(&self) -> bool {
        !matches!(
            self,
            Self::ContainsAll { .. }
                | Self::Similar { .. }
                | Self::ToolSequence { .. }
                | Self::Template { .. }
                | Self::Http { .. }
                | Self::Script { .. }
        )
    }
}

impl Assertion {
    /// Checks shape constraints the JSON Schema carries too, so the schema and the parser reject
    /// the same suites. Returns `(json-pointer-field, message)`. Pub so the server's write-path
    /// check runs the same rules the YAML parser runs.
    pub fn validate_kind_shape(&self) -> Result<(), (&'static str, &'static str)> {
        match &self.kind {
            AssertionKind::JsonSchema { schema } if !schema.is_object() => {
                Err(("schema", "must be an object"))
            }
            AssertionKind::ToolArgs { arguments, .. } if !arguments.is_object() => {
                Err(("arguments", "must be an object"))
            }
            AssertionKind::ToolArgsMatch { pattern, .. } if regex::Regex::new(pattern).is_err() => {
                Err(("pattern", "must be a valid regular expression"))
            }
            AssertionKind::ContainsAny { values, .. }
            | AssertionKind::ContainsAll { values, .. }
                if values.is_empty() =>
            {
                Err(("values", "must not be empty"))
            }
            AssertionKind::ToolSequence { names, .. } if names.is_empty() => {
                Err(("names", "must not be empty"))
            }
            AssertionKind::CostMicroUsd { max } if *max < 0 => Err(("max", "must not be negative")),
            AssertionKind::LatencyMs { max } => {
                // `max` is unsigned, so it cannot be negative; this arm exists to
                // keep the schema (`minimum: 0`) and the parser in one place.
                let _ = max;
                Ok(())
            }
            AssertionKind::ToolCalled {
                min_times: Some(0), ..
            } => Err(("minTimes", "must be at least 1")),
            AssertionKind::Template {
                template,
                version,
                language,
            } => {
                if let Some(language) = language
                    && language != "en"
                    && language != "id"
                {
                    return Err(("language", "must be en or id"));
                }
                match crate::judge_templates::catalogue() {
                    Ok(catalogue) => {
                        match crate::judge_templates::find(catalogue, template, *version) {
                            Err(crate::judge_templates::FindError::UnknownTemplate(_)) => {
                                Err(("template", "must name a known judge template"))
                            }
                            Err(crate::judge_templates::FindError::UnknownVersion { .. }) => {
                                Err(("version", "must name a known version of this template"))
                            }
                            Ok(_) => Ok(()),
                        }
                    }
                    Err(_) => Err(("template", "judge catalogue is unavailable")),
                }
            }
            AssertionKind::Http { url, .. } if !is_http_url(url) => {
                Err(("url", "must be an http or https URL"))
            }
            AssertionKind::Http { timeout_ms, .. } => check_timeout_ms(*timeout_ms),
            AssertionKind::Script { command, .. } if command.is_empty() => {
                Err(("command", "must not be empty"))
            }
            AssertionKind::Script { timeout_ms, .. } => check_timeout_ms(*timeout_ms),
            _ => Ok(()),
        }
    }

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
                (_, MetricFamily::Code) => 0.5,
            })
    }

    /// The scorer's per-call timeout: `timeoutMs` when set, else
    /// [`DEFAULT_SCORER_TIMEOUT_MS`]. Only the code kinds carry a timeout. Out-of-range values
    /// (possible in a suite smuggled past validation) are clamped to the 1000–30000 range.
    #[must_use]
    pub const fn effective_timeout_ms(&self) -> u64 {
        match &self.kind {
            AssertionKind::Http { timeout_ms, .. } | AssertionKind::Script { timeout_ms, .. } => {
                match timeout_ms {
                    Some(timeout) => {
                        if *timeout < 1_000 {
                            1_000
                        } else if *timeout > 30_000 {
                            30_000
                        } else {
                            *timeout
                        }
                    }
                    None => DEFAULT_SCORER_TIMEOUT_MS,
                }
            }
            _ => DEFAULT_SCORER_TIMEOUT_MS,
        }
    }
}

/// An `http` scorer's URL: `http://` or `https://`, checked here; egress (private networks) is
/// the server's rule, checked again where the assertion is saved.
fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn check_timeout_ms(timeout_ms: Option<u64>) -> Result<(), (&'static str, &'static str)> {
    match timeout_ms {
        Some(timeout) if !(1_000..=30_000).contains(&timeout) => {
            Err(("timeoutMs", "must be between 1000 and 30000"))
        }
        _ => Ok(()),
    }
}

/// Integer deserializers: the schema says `integer`, but YAML authors write `1.0`. An integral
/// float is accepted; anything else is an error.
pub(crate) fn de_u32<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    integral_u32(&value).ok_or_else(|| serde::de::Error::custom("expected a non-negative integer"))
}

pub(crate) fn de_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    integral_u64(&value).ok_or_else(|| serde::de::Error::custom("expected a non-negative integer"))
}

pub(crate) fn de_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    integral_i64(&value).ok_or_else(|| serde::de::Error::custom("expected an integer"))
}

pub(crate) fn de_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    integral_u32(&value)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom("expected a non-negative integer"))
}

pub(crate) fn de_opt_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    integral_u64(&value)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom("expected a non-negative integer"))
}

fn integral_u32(value: &Value) -> Option<u32> {
    if let Some(n) = value.as_u64() {
        return u32::try_from(n).ok();
    }
    integral_f64_as_u64(value).and_then(|n| u32::try_from(n).ok())
}

fn integral_u64(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    integral_f64_as_u64(value)
}

fn integral_i64(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    value.as_f64().and_then(|f| {
        if f.fract() == 0.0 {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_lossless,
                reason = "integral float within i64 range"
            )]
            let n = f as i64;
            if f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                Some(n)
            } else {
                None
            }
        } else {
            None
        }
    })
}

fn integral_f64_as_u64(value: &Value) -> Option<u64> {
    value.as_f64().and_then(|f| {
        if f.fract() == 0.0 && f >= 0.0 {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_lossless,
                reason = "integral float within u64 range"
            )]
            let n = f as u64;
            if f <= u64::MAX as f64 { Some(n) } else { None }
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]

    use super::*;
    use crate::suite::SuiteSpec;

    fn kind_of(yaml: &str) -> Assertion {
        serde_norway::from_str(yaml).unwrap()
    }

    #[test]
    fn struct_fields_are_camel_case() {
        let assertion = kind_of("type: tool_called\nname: get_order_status\nminTimes: 2");
        assert!(matches!(
            assertion.kind,
            AssertionKind::ToolCalled {
                min_times: Some(2),
                ..
            }
        ));
        let ordered = kind_of("type: tool_sequence\nnames: [a]\nisOrdered: false");
        assert!(matches!(
            ordered.kind,
            AssertionKind::ToolSequence {
                is_ordered: false,
                ..
            }
        ));
        let json = serde_norway::to_string(&assertion).unwrap();
        assert!(json.contains("minTimes"), "serialised {json}");
    }

    #[test]
    fn unknown_assertion_keys_are_rejected() {
        let err = SuiteSpec::from_yaml(
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains\n        value: hi\n        thresold: 0.9",
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("thresold"),
            "error names the offending key: {text}"
        );
    }

    #[test]
    fn null_optionals_are_treated_as_absent() {
        let json = r#"{"type":"contains","value":"x","metric":null,"threshold":null,"negate":false,"weight":null}"#;
        let assertion: Assertion = serde_json::from_str(json).unwrap();
        assert_eq!(
            assertion.kind,
            AssertionKind::Contains { value: "x".into() }
        );
        assert_eq!(assertion.metric, None);
        assert_eq!(assertion.threshold, None);
        assert_eq!(assertion.weight, None);
        // YAML `threshold:` with no value parses as null.
        let yaml = "type: contains\nvalue: x\nthreshold:\n";
        let a2: Assertion = serde_norway::from_str(yaml).unwrap();
        assert_eq!(a2.threshold, None);
        // Optional kind fields as null are absent too.
        let json2 = r#"{"type":"contains_any","values":["x"],"caseSensitive":null,"metric":null,"threshold":null,"negate":false,"weight":null}"#;
        let a3: Assertion = serde_json::from_str(json2).unwrap();
        assert!(matches!(
            a3.kind,
            AssertionKind::ContainsAny {
                case_sensitive: false,
                ..
            }
        ));
        let json3 = r#"{"type":"tool_called","name":"search","minTimes":null}"#;
        let a4: Assertion = serde_json::from_str(json3).unwrap();
        assert!(matches!(
            a4.kind,
            AssertionKind::ToolCalled {
                min_times: None,
                ..
            }
        ));
        let json4 = r#"{"type":"tool_sequence","names":["a"],"isOrdered":null,"metric":null,"threshold":null,"negate":false,"weight":null}"#;
        let a5: Assertion = serde_json::from_str(json4).unwrap();
        assert!(matches!(
            a5.kind,
            AssertionKind::ToolSequence {
                is_ordered: true,
                ..
            }
        ));
        let json5 = r#"{"type":"length","min":null,"max":null}"#;
        let a6: Assertion = serde_json::from_str(json5).unwrap();
        assert!(matches!(
            a6.kind,
            AssertionKind::Length {
                min: None,
                max: None
            }
        ));
    }

    #[test]
    fn validate_rejects_empty_values_names_negative_max_and_zero_min_times() {
        let empty_values = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains_any\n        values: []";
        assert!(SuiteSpec::from_yaml(empty_values).is_err());
        let empty_names = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_sequence\n        names: []";
        assert!(SuiteSpec::from_yaml(empty_names).is_err());
        let negative_max = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: cost_micro_usd\n        max: -1";
        assert!(SuiteSpec::from_yaml(negative_max).is_err());
        let zero_min_times = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_called\n        name: search\n        minTimes: 0";
        assert!(SuiteSpec::from_yaml(zero_min_times).is_err());
    }

    #[test]
    fn tool_args_match_rejects_a_bad_pattern_at_parse_time() {
        let bad = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_args_match\n        pattern: \"[\"";
        assert!(SuiteSpec::from_yaml(bad).is_err());
        let good = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_args_match\n        name: get_order\n        pattern: 'ORD-OTHER-\\d+'\n        negate: true";
        let suite = SuiteSpec::from_yaml(good).unwrap();
        assert!(matches!(
            suite.cases[0].assert[0].kind,
            AssertionKind::ToolArgsMatch { name: Some(_), .. }
        ));
    }

    #[test]
    fn tool_args_internal_url_parses_with_only_the_shared_fields() {
        let suite = SuiteSpec::from_yaml(
            "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: tool_args_internal_url\n        negate: true",
        )
        .unwrap();
        assert!(matches!(
            suite.cases[0].assert[0].kind,
            AssertionKind::ToolArgsInternalUrl
        ));
    }

    #[test]
    fn empty_key_is_rejected() {
        let err = SuiteSpec::from_yaml(
            "version: 1\nkey: bad\nname: Bad\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: contains\n        value: hi\n        '': 1",
        )
        .unwrap_err();
        assert!(err.to_string().contains("unknown field"));
    }

    #[test]
    fn http_scorer_parses_with_defaults() {
        let assertion = kind_of(
            "type: http\nurl: https://scorer.example.com/score\nheaders:\n  Authorization: \"Bearer {{ secrets.SCORER_TOKEN }}\"",
        );
        assert!(matches!(
            assertion.kind,
            AssertionKind::Http {
                ref url,
                ref headers,
                timeout_ms: None,
            } if url == "https://scorer.example.com/score"
                && headers.get("Authorization").is_some()
        ));
        assert_eq!(assertion.metric_name(), "http");
        assert_eq!(assertion.effective_threshold(), 0.5);
        assert_eq!(assertion.effective_timeout_ms(), 10_000);
        assert_eq!(assertion.kind.family(), MetricFamily::Code);
        assert!(!assertion.kind.is_binary());
    }

    #[test]
    fn an_out_of_range_timeout_is_clamped_where_it_is_used() {
        // A suite smuggled past validation still scores: the runtime clamps to the 1000–30000 range.
        let assertion = Assertion {
            kind: AssertionKind::Script {
                command: vec!["python3".to_owned()],
                timeout_ms: Some(999),
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        };
        assert_eq!(assertion.effective_timeout_ms(), 1000);
        let assertion = Assertion {
            kind: AssertionKind::Script {
                command: vec!["python3".to_owned()],
                timeout_ms: Some(99_999),
            },
            ..assertion
        };
        assert_eq!(assertion.effective_timeout_ms(), 30_000);
    }

    #[test]
    fn script_scorer_parses_with_defaults() {
        let assertion = kind_of("type: script\ncommand: [python3, score.py]\ntimeoutMs: 2000");
        assert!(matches!(
            assertion.kind,
            AssertionKind::Script {
                ref command,
                timeout_ms: Some(2000),
            } if command == &vec!["python3".to_owned(), "score.py".to_owned()]
        ));
        assert_eq!(assertion.metric_name(), "script");
        assert_eq!(assertion.effective_threshold(), 0.5);
        assert_eq!(assertion.effective_timeout_ms(), 2000);
    }

    #[test]
    fn scorer_validation_rejects_bad_shapes() {
        let bad_url = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: http\n        url: ftp://scorer.example.com";
        assert!(SuiteSpec::from_yaml(bad_url).is_err());
        let short_timeout = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: script\n        command: [python3]\n        timeoutMs: 999";
        assert!(SuiteSpec::from_yaml(short_timeout).is_err());
        let long_timeout = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: script\n        command: [python3]\n        timeoutMs: 30001";
        assert!(SuiteSpec::from_yaml(long_timeout).is_err());
        let empty_command = "version: 1\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: script\n        command: []";
        assert!(SuiteSpec::from_yaml(empty_command).is_err());
    }

    #[test]
    fn integral_floats_are_accepted_for_integers() {
        let suite = SuiteSpec::from_yaml(
            "version: 1.0\nkey: k\nname: N\ncases:\n  - key: one\n    input: hi\n    assert:\n      - type: latency_ms\n        max: 1000.0",
        )
        .unwrap();
        assert_eq!(suite.version, 1);
        assert!(matches!(
            suite.cases[0].assert[0].kind,
            AssertionKind::LatencyMs { max: 1000 }
        ));
    }
}

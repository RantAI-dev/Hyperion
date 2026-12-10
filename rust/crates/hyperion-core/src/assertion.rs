//! Assertions: what a suite checks on each output. Rule kinds are evaluated in core without I/O;
//! judge kinds are executed by a judge adapter in `hyperion-providers`.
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
        let metric = map.get("metric").map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| serde::de::Error::custom("`metric` must be a string"))
        });
        let metric = match metric {
            None => None,
            Some(Ok(m)) => Some(m),
            Some(Err(e)) => return Err(e),
        };
        let threshold = map.get("threshold").map(|v| {
            v.as_f64()
                .ok_or_else(|| serde::de::Error::custom("`threshold` must be a number"))
        });
        let threshold = match threshold {
            None => None,
            Some(Ok(t)) => Some(t),
            Some(Err(e)) => return Err(e),
        };
        let negate = match map.get("negate") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| serde::de::Error::custom("`negate` must be a boolean"))?,
        };
        let weight = map.get("weight").map(|v| {
            v.as_f64()
                .ok_or_else(|| serde::de::Error::custom("`weight` must be a number"))
        });
        let weight = match weight {
            None => None,
            Some(Ok(w)) => Some(w),
            Some(Err(e)) => return Err(e),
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
    fn deserialize_from_value(value: &Value) -> Result<Self, Box<dyn std::error::Error>> {
        let kind = serde_json::from_value(value.clone())?;
        Ok(kind)
    }

    /// Flat field names a serialized assertion of this kind may carry, tag and shared keys
    /// included. The manual `Deserialize` for `Assertion` rejects anything else.
    fn allowed_fields(&self) -> [&'static str; 11] {
        let shared = ["type", "metric", "threshold", "negate", "weight"];
        match self {
            Self::Contains { .. }
            | Self::Icontains { .. }
            | Self::Equals { .. }
            | Self::StartsWith { .. }
            | Self::Regex { .. }
            | Self::Similar { .. }
            | Self::Language { .. }
            | Self::LlmRubric { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "value", "", "", "", "", "",
            ],
            Self::ContainsAny { .. } | Self::ContainsAll { .. } => [
                shared[0],
                shared[1],
                shared[2],
                shared[3],
                shared[4],
                "values",
                "caseSensitive",
                "",
                "",
                "",
                "",
            ],
            Self::Length { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "min", "max", "", "", "", "",
            ],
            Self::IsJson
            | Self::Refusal
            | Self::Faithfulness
            | Self::AnswerRelevancy
            | Self::ContextPrecision
            | Self::ContextRecall
            | Self::TaskCompletion
            | Self::Toxicity
            | Self::Bias
            | Self::FactualityVsExpected => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "", "", "", "", "", "",
            ],
            Self::JsonSchema { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "schema", "", "", "", "", "",
            ],
            Self::LatencyMs { .. } | Self::CostMicroUsd { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "max", "", "", "", "", "",
            ],
            Self::ToolCalled { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "name", "minTimes", "", "",
                "", "",
            ],
            Self::ToolArgs { .. } => [
                shared[0],
                shared[1],
                shared[2],
                shared[3],
                shared[4],
                "name",
                "arguments",
                "",
                "",
                "",
                "",
            ],
            Self::ToolSequence { .. } => [
                shared[0],
                shared[1],
                shared[2],
                shared[3],
                shared[4],
                "names",
                "isOrdered",
                "",
                "",
                "",
                "",
            ],
            Self::NoPii { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "kinds", "", "", "", "", "",
            ],
            Self::RoleAdherence { .. } => [
                shared[0], shared[1], shared[2], shared[3], shared[4], "role", "", "", "", "", "",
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

    /// Graded rules score a share in `0.0..1.0`, so `1 - value` is not the logical inverse.
    /// Only binary rules (0 or 1) may be negated.
    #[must_use]
    pub const fn is_binary(&self) -> bool {
        !matches!(
            self,
            Self::ContainsAll { .. } | Self::Similar { .. } | Self::ToolSequence { .. }
        )
    }
}

impl Assertion {
    /// Checks shape constraints the JSON Schema carries too, so the schema and the parser reject
    /// the same suites. Returns `(json-pointer-field, message)`.
    pub(crate) fn validate_kind_shape(&self) -> Result<(), (&'static str, &'static str)> {
        match &self.kind {
            AssertionKind::JsonSchema { schema } if !schema.is_object() => {
                Err(("schema", "must be an object"))
            }
            AssertionKind::ToolArgs { arguments, .. } if !arguments.is_object() => {
                Err(("arguments", "must be an object"))
            }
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
            })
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

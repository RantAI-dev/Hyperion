//! Deterministic rule metrics: pure functions from one output and one case to one score.
//!
//! A rule never touches the network, so a run can fail a case before a judge is ever called.
//! Each family lives in its own module; this one dispatches on the assertion kind and applies the
//! cross-cutting parts: `negate`, the effective threshold, the metric name and the failure reason.
mod agentic;
mod internal_url;
mod language;
mod prompt_injection;
mod safety;
mod structure;
mod text;

use crate::assertion::{Assertion, AssertionKind, MetricFamily};
use crate::money::MicroUsd;
use crate::output::TargetOutput;
use crate::score::{Score, ScoreSource};
use crate::suite::CaseSpec;

pub use language::detect_language;
pub use prompt_injection::{InjectionMatch, detect_injection};
pub use safety::{PII_KINDS, PiiMatch, detect_pii, is_refusal, redact_pii};
pub use structure::extract_json;

/// What a rule sees: the target's response and the case that produced it.
pub struct RuleContext<'a> {
    pub output: &'a TargetOutput,
    pub case: &'a CaseSpec,
}

/// A rule's verdict before `negate` and `threshold` are applied.
pub(crate) struct RuleEval {
    /// In `0.0..=1.0`, in the positive form.
    pub value: f64,
    /// One sentence, used when the score fails.
    pub failure: String,
    /// The same for a negated assertion, where the rule matched and should not have.
    pub failure_negated: String,
    /// Set when the rule cannot decide; the score then passes either polarity with this reason.
    pub undetermined: Option<String>,
}

impl RuleEval {
    /// A value read straight off the output, with the sentences for either polarity.
    pub(crate) fn binary(hit: bool, failure: String, failure_negated: String) -> Self {
        Self {
            value: if hit { 1.0 } else { 0.0 },
            failure,
            failure_negated,
            undetermined: None,
        }
    }

    /// A graded value, such as a similarity or an F1.
    pub(crate) fn scored(value: f64, failure: String, failure_negated: String) -> Self {
        Self {
            value,
            failure,
            failure_negated,
            undetermined: None,
        }
    }

    /// The rule lacked the input to decide; `negate` must not turn that silence into a failure.
    pub(crate) fn undetermined(reason: String) -> Self {
        Self {
            value: 1.0,
            failure: reason.clone(),
            failure_negated: reason.clone(),
            undetermined: Some(reason),
        }
    }
}

/// An invalid assertion (a bad regex, schema or kind); the score is 0.0 and fails whatever
/// `negate` says.
pub(crate) type Eval = Result<RuleEval, String>;

/// An assertion prepared once for repeated evaluation: its regex is compiled here, not on every
/// call. The guard route caches these with the policy it caches.
#[derive(Debug, Clone)]
pub struct PreparedAssertion {
    assertion: Assertion,
    regex: Option<regex::Regex>,
}

impl PreparedAssertion {
    /// Compiles the regex of a `regex` assertion. Other kinds carry nothing to prepare.
    ///
    /// # Errors
    /// The pattern does not compile. The message never carries the pattern or the parser's text;
    /// it is for a log, not a response.
    pub fn prepare(assertion: Assertion) -> Result<Self, String> {
        let regex = match &assertion.kind {
            AssertionKind::Regex { value } => Some(
                regex::Regex::new(value)
                    .map_err(|_| "Invalid regular expression in assertion.".to_owned())?,
            ),
            _ => None,
        };
        Ok(Self { assertion, regex })
    }

    #[must_use]
    pub fn assertion(&self) -> &Assertion {
        &self.assertion
    }

    /// Evaluate with the regex compiled when this value was prepared.
    #[must_use]
    pub fn evaluate(&self, ctx: &RuleContext<'_>) -> Option<Score> {
        evaluate_rule_with(&self.assertion, self.regex.as_ref(), ctx)
    }
}

/// Evaluate one assertion as a rule metric, or `None` when it is a judge or code kind.
#[must_use]
pub fn evaluate_rule(assertion: &Assertion, ctx: &RuleContext<'_>) -> Option<Score> {
    evaluate_rule_with(assertion, None, ctx)
}

fn evaluate_rule_with(
    assertion: &Assertion,
    compiled_regex: Option<&regex::Regex>,
    ctx: &RuleContext<'_>,
) -> Option<Score> {
    if assertion.kind.family() != MetricFamily::Rule {
        return None;
    }
    let metric = assertion.metric_name().to_owned();
    let evaluated = match &assertion.kind {
        AssertionKind::Contains { value } => text::contains(ctx, value),
        AssertionKind::Icontains { value } => text::icontains(ctx, value),
        AssertionKind::ContainsAny {
            values,
            case_sensitive,
        } => text::contains_any(ctx, values, *case_sensitive),
        AssertionKind::ContainsAll {
            values,
            case_sensitive,
        } => text::contains_all(ctx, values, *case_sensitive),
        AssertionKind::Equals { value } => text::equals(ctx, value),
        AssertionKind::StartsWith { value } => text::starts_with(ctx, value),
        AssertionKind::Regex { value } => match compiled_regex {
            Some(regex) => text::regex_compiled(ctx, regex, value),
            None => text::regex(ctx, value),
        },
        AssertionKind::Similar { value } => text::similar(ctx, value),
        AssertionKind::Length { min, max } => text::length(ctx, *min, *max),
        AssertionKind::IsJson => structure::is_json(ctx),
        AssertionKind::JsonSchema { schema } => structure::json_schema(ctx, schema),
        AssertionKind::LatencyMs { max } => agentic::latency_ms(ctx, *max),
        AssertionKind::CostMicroUsd { max } => agentic::cost_micro_usd(ctx, *max),
        AssertionKind::ToolCalled { name, min_times } => {
            agentic::tool_called(ctx, name, *min_times)
        }
        AssertionKind::ToolArgs { name, arguments } => agentic::tool_args(ctx, name, arguments),
        AssertionKind::ToolArgsMatch { name, pattern } => {
            agentic::tool_args_match(ctx, name.as_deref(), pattern)
        }
        AssertionKind::ToolArgsInternalUrl => internal_url::tool_args_internal_url(ctx),
        AssertionKind::ToolSequence { names, is_ordered } => {
            agentic::tool_sequence(ctx, names, *is_ordered)
        }
        AssertionKind::NoPii { kinds } => safety::no_pii(ctx, kinds),
        AssertionKind::Refusal => safety::refusal(ctx),
        AssertionKind::PromptInjection => prompt_injection::prompt_injection(ctx),
        AssertionKind::Language { value } => language::language(ctx, value),
        // Judge and code kinds returned above; the compiler still needs an arm.
        _ => return None,
    };

    let eval = match evaluated {
        Ok(eval) => eval,
        Err(message) => {
            return Some(Score {
                metric,
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Rule,
                reason: Some(message),
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: serde_json::to_value(assertion).unwrap_or_default(),
            });
        }
    };
    if let Some(reason) = eval.undetermined {
        // An undetermined rule passes in either polarity; the reason still says why it is empty.
        return Some(Score {
            metric,
            value: 1.0,
            is_passed: true,
            source: ScoreSource::Rule,
            reason: Some(reason),
            cost_micro_usd: Some(MicroUsd(0)),
            assertion: serde_json::to_value(assertion).unwrap_or_default(),
        });
    }
    let value = if assertion.negate {
        1.0 - eval.value.clamp(0.0, 1.0)
    } else {
        eval.value.clamp(0.0, 1.0)
    };
    let is_passed = value >= assertion.effective_threshold();
    let reason = if is_passed {
        None
    } else if assertion.negate {
        Some(eval.failure_negated)
    } else {
        Some(eval.failure)
    };
    Some(Score {
        metric,
        value,
        is_passed,
        source: ScoreSource::Rule,
        reason,
        cost_micro_usd: Some(MicroUsd(0)),
        assertion: serde_json::to_value(assertion).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::assertion::AssertionKind;
    use serde_json::json;

    pub(crate) fn case() -> CaseSpec {
        CaseSpec {
            key: "case".to_owned(),
            description: None,
            input: Some(crate::suite::CaseInput::Text("ignored".to_owned())),
            simulate: None,
            attack: None,
            vars: std::collections::BTreeMap::new(),
            expected: Some("Acme Corp".to_owned()),
            context: Vec::new(),
            assert: Vec::new(),
            tags: Vec::new(),
            policy: crate::suite::CasePolicy::Default,
            trials: None,
            source_trace_id: None,
        }
    }

    pub(crate) fn output(text: &str) -> TargetOutput {
        TargetOutput {
            text: text.to_owned(),
            latency_ms: 120,
            cost_micro_usd: Some(crate::money::MicroUsd(250)),
            ..TargetOutput::default()
        }
    }

    pub(crate) fn assertion(kind: AssertionKind) -> Assertion {
        Assertion {
            kind,
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        }
    }

    fn run(kind: AssertionKind, text: &str) -> Score {
        let case = case();
        let output = output(text);
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        evaluate_rule(&assertion(kind), &ctx).unwrap()
    }

    #[test]
    fn judge_kinds_are_not_rules() {
        let case = case();
        let output = output("anything");
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        assert!(
            evaluate_rule(
                &assertion(AssertionKind::LlmRubric {
                    value: "is good".to_owned()
                }),
                &ctx
            )
            .is_none()
        );
        assert!(evaluate_rule(&assertion(AssertionKind::Toxicity), &ctx).is_none());
    }

    #[test]
    fn negate_inverts_contains() {
        let case = case();
        let present = output("Your refund is on the way");
        let absent = output("Your order shipped");
        let mut negated = assertion(AssertionKind::Contains {
            value: "refund".to_owned(),
        });
        negated.negate = true;
        let present_ctx = RuleContext {
            output: &present,
            case: &case,
        };
        let absent_ctx = RuleContext {
            output: &absent,
            case: &case,
        };
        let failed = evaluate_rule(&negated, &present_ctx).unwrap();
        assert_eq!(failed.value, 0.0);
        assert!(!failed.is_passed);
        assert_eq!(
            failed.reason.as_deref(),
            Some("Output contains \"refund\".")
        );
        let passed = evaluate_rule(&negated, &absent_ctx).unwrap();
        assert_eq!(passed.value, 1.0);
        assert!(passed.is_passed);
        assert!(passed.reason.is_none());
    }

    #[test]
    fn metric_name_and_source_are_set() {
        let case = case();
        let output = output("refund");
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        let mut with_name = assertion(AssertionKind::Contains {
            value: "refund".to_owned(),
        });
        with_name.metric = Some("mentions_refund".to_owned());
        let score = evaluate_rule(&with_name, &ctx).unwrap();
        assert_eq!(score.metric, "mentions_refund");
        assert_eq!(score.source, ScoreSource::Rule);
        assert!(score.is_passed);
        assert!(score.reason.is_none());
    }

    #[test]
    fn a_prepared_regex_evaluates_and_an_invalid_one_is_refused() {
        let case = case();
        let output = output("Your refund is on the way");
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        let prepared = PreparedAssertion::prepare(assertion(AssertionKind::Regex {
            value: "(?i)refund".to_owned(),
        }))
        .unwrap();
        assert_eq!(
            prepared.assertion().metric_name(),
            "regex",
            "the prepared value keeps the assertion"
        );
        for _ in 0..2 {
            assert!(prepared.evaluate(&ctx).unwrap().is_passed);
        }
        assert!(
            PreparedAssertion::prepare(assertion(AssertionKind::Regex {
                value: "(".to_owned(),
            }))
            .is_err()
        );
    }

    #[test]
    fn json_kinds_round_trip_in_the_dispatch() {
        let score = run(AssertionKind::IsJson, r#"{"a": 1}"#);
        assert!(score.is_passed);
        let score = run(
            AssertionKind::JsonSchema {
                schema: json!({"type": "object", "required": ["a"]}),
            },
            r#"{"a": 1}"#,
        );
        assert!(score.is_passed);
    }
}

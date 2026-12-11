//! The suite file format (`*.suite.yaml`). The same structure is stored by the server, so a suite
//! edited in the UI and one kept in a repository are the same entity.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::assertion::{Assertion, de_opt_u32, de_u32, de_u64};
use crate::output::Message;

pub const SUITE_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuiteSpec {
    /// Format version; must be 1.
    #[serde(deserialize_with = "de_u32")]
    pub version: u32,
    /// Stable identifier, lower `kebab-case`, unique within a project.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Keys of parent suites, nearest last. Locally, a relative path to another suite file.
    #[serde(default)]
    pub extends: Vec<String>,
    /// Target for local runs (`hyperion eval run`). The server uses its own target versions.
    #[serde(default)]
    pub target: Option<serde_json::Value>,
    /// Judge for judge assertions in local runs: `{ provider, model, baseUrl?, apiKeyEnv? }`.
    #[serde(default)]
    pub judge: Option<serde_json::Value>,
    #[serde(default)]
    pub defaults: SuiteDefaults,
    #[serde(default)]
    pub triggers: Vec<TriggerKind>,
    /// Keys of inherited cases this suite opts out of, each with a reason. A `required` parent
    /// case cannot be opted out of; resolving such a suite is an error.
    #[serde(default)]
    pub opt_outs: BTreeMap<String, String>,
    pub cases: Vec<CaseSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuiteDefaults {
    /// Trials per case. Default 1; at most 100.
    #[serde(default = "default_trials", deserialize_with = "de_u32")]
    pub trials: u32,
    /// Assertions applied to every case, before the case's own.
    #[serde(default)]
    pub assert: Vec<Assertion>,
    /// Share of trials that must pass for a case to pass. Default 1.0.
    #[serde(default = "default_case_pass_rate")]
    pub case_pass_rate: f64,
    /// Skip judge assertions on a trial whose rule assertions already failed. Default true.
    #[serde(default = "default_true")]
    pub skip_judges_on_rule_failure: bool,
    /// Variables available to every case's templates.
    #[serde(default)]
    pub vars: BTreeMap<String, serde_json::Value>,
    /// Hard budget for one run, in micro-USD (target + judges). None means unlimited.
    #[serde(default)]
    pub budget_micro_usd: Option<i64>,
    /// Concurrent target calls. Default 4.
    #[serde(default = "default_concurrency", deserialize_with = "de_u32")]
    pub concurrency: u32,
    /// Per-call timeout. Default 60000.
    #[serde(default = "default_timeout_ms", deserialize_with = "de_u64")]
    pub timeout_ms: u64,
}

impl Default for SuiteDefaults {
    fn default() -> Self {
        Self {
            trials: default_trials(),
            assert: Vec::new(),
            case_pass_rate: default_case_pass_rate(),
            skip_judges_on_rule_failure: true,
            vars: BTreeMap::new(),
            budget_micro_usd: None,
            concurrency: default_concurrency(),
            timeout_ms: default_timeout_ms(),
        }
    }
}

const fn default_trials() -> u32 {
    1
}
const fn default_case_pass_rate() -> f64 {
    1.0
}
const fn default_true() -> bool {
    true
}
const fn default_concurrency() -> u32 {
    4
}
const fn default_timeout_ms() -> u64 {
    60_000
}

/// What re-runs a suite on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    Publish,
    ModelChange,
    KnowledgeUpdate,
    PromptChange,
    Schedule,
    Manual,
}

/// How a parent suite's case binds its children.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CasePolicy {
    /// A child may opt out, with a recorded reason.
    #[default]
    Default,
    /// A child cannot opt out, and a failure fails the gate whatever the pass rate.
    Required,
}

/// The input of a case: a single user message, or a full conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CaseInput {
    Text(String),
    Messages(Vec<Message>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaseSpec {
    /// Stable identifier within the suite, lower `kebab-case`. Comparisons match cases by key.
    pub key: String,
    #[serde(default)]
    pub description: Option<String>,
    pub input: CaseInput,
    #[serde(default)]
    pub vars: BTreeMap<String, serde_json::Value>,
    /// Reference answer for judges that need one.
    #[serde(default)]
    pub expected: Option<String>,
    /// Context supplied with the input, for RAG metrics when the target reports none.
    #[serde(default)]
    pub context: Vec<String>,
    #[serde(default)]
    pub assert: Vec<Assertion>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub policy: CasePolicy,
    /// Overrides `defaults.trials` for this case.
    #[serde(
        default,
        deserialize_with = "de_opt_u32",
        skip_serializing_if = "Option::is_none"
    )]
    pub trials: Option<u32>,
    /// Trace this case was created from, for provenance.
    #[serde(default)]
    pub source_trace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SuiteError {
    #[error("the suite file is not valid YAML or does not match the format: {0}")]
    Parse(String),
    #[error("field {field}: {message}")]
    Invalid { field: String, message: String },
}

impl SuiteSpec {
    /// Parses YAML (JSON is valid YAML) and validates it.
    ///
    /// # Errors
    /// `SuiteError::Parse` for syntax or shape errors, `SuiteError::Invalid` for the first rule a
    /// field breaks (see `validate`).
    pub fn from_yaml(text: &str) -> Result<Self, SuiteError> {
        let spec: Self =
            serde_norway::from_str(text).map_err(|e| SuiteError::Parse(e.to_string()))?;
        spec.validate()?;
        Ok(spec)
    }

    /// Checks: version is 1; keys are lower kebab-case and case keys are unique; trials in
    /// 1..=100; `casePassRate` and every threshold in `0.0..=1.0`; concurrency in 1..=64.
    ///
    /// # Errors
    /// The first broken rule, with a JSON Pointer to the field.
    pub fn validate(&self) -> Result<(), SuiteError> {
        let invalid = |field: String, message: &str| {
            Err(SuiteError::Invalid {
                field,
                message: message.to_owned(),
            })
        };
        if self.version != SUITE_FORMAT_VERSION {
            return invalid("/version".into(), "must be 1");
        }
        if !is_kebab_key(&self.key) {
            return invalid("/key".into(), "must be lower kebab-case, 1-64 characters");
        }
        if self.name.is_empty() {
            return invalid("/name".into(), "must not be empty");
        }
        if self.cases.is_empty() {
            return invalid("/cases".into(), "must contain at least one case");
        }
        if self.defaults.timeout_ms == 0 {
            return invalid("/defaults/timeoutMs".into(), "must be at least 1");
        }
        if !(1..=100).contains(&self.defaults.trials) {
            return invalid("/defaults/trials".into(), "must be between 1 and 100");
        }
        if !(1..=64).contains(&self.defaults.concurrency) {
            return invalid("/defaults/concurrency".into(), "must be between 1 and 64");
        }
        if !(0.0..=1.0).contains(&self.defaults.case_pass_rate) {
            return invalid("/defaults/casePassRate".into(), "must be between 0 and 1");
        }
        for (i, a) in self.defaults.assert.iter().enumerate() {
            if let Some(t) = a.threshold
                && !(0.0..=1.0).contains(&t)
            {
                return invalid(
                    format!("/defaults/assert/{i}/threshold"),
                    "must be between 0 and 1",
                );
            }
            if let Err(e) = a.validate_kind_shape() {
                let (field, message) = e;
                return invalid(format!("/defaults/assert/{i}/{field}"), message);
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (i, case) in self.cases.iter().enumerate() {
            if !is_kebab_key(&case.key) {
                return invalid(
                    format!("/cases/{i}/key"),
                    "must be lower kebab-case, 1-64 characters",
                );
            }
            if !seen.insert(case.key.as_str()) {
                return invalid(format!("/cases/{i}/key"), "is used by another case");
            }
            if let Some(t) = case.trials
                && !(1..=100).contains(&t)
            {
                return invalid(format!("/cases/{i}/trials"), "must be between 1 and 100");
            }
            if let CaseInput::Messages(messages) = &case.input
                && messages.is_empty()
            {
                return invalid(
                    format!("/cases/{i}/input"),
                    "must not be an empty message list",
                );
            }
            for (j, a) in case.assert.iter().enumerate() {
                if let Some(t) = a.threshold
                    && !(0.0..=1.0).contains(&t)
                {
                    return invalid(
                        format!("/cases/{i}/assert/{j}/threshold"),
                        "must be between 0 and 1",
                    );
                }
                if let Err(e) = a.validate_kind_shape() {
                    let (field, message) = e;
                    return invalid(format!("/cases/{i}/assert/{j}/{field}"), message);
                }
            }
        }
        Ok(())
    }
}

/// Lower kebab-case: `[a-z0-9]+(-[a-z0-9]+)*`, 1–64 characters.
#[must_use]
pub fn is_kebab_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && !key.starts_with('-')
        && !key.ends_with('-')
        && !key.contains("--")
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;

    const EXAMPLE: &str = r"
version: 1
key: support-bot
name: Support bot
defaults:
  trials: 3
  assert:
    - type: no_pii
cases:
  - key: refund-policy
    input: How do I get a refund?
    assert:
      - type: icontains
        value: refund
      - type: llm_rubric
        value: Explains the 14-day refund window.
        threshold: 0.7
  - key: greeting-id
    input:
      - role: user
        content: Halo, apa kabar?
    assert:
      - type: language
        value: id
";

    #[test]
    fn parses_the_example_suite() {
        let s = SuiteSpec::from_yaml(EXAMPLE).unwrap();
        assert_eq!(s.cases.len(), 2);
        assert_eq!(s.defaults.trials, 3);
        assert!(matches!(s.cases[1].input, CaseInput::Messages(_)));
        assert_eq!(s.cases[0].assert[1].effective_threshold(), 0.7);
        assert_eq!(s.cases[0].assert[0].effective_threshold(), 1.0);
    }

    #[test]
    fn rejects_duplicate_case_keys() {
        let text = EXAMPLE.replace("greeting-id", "refund-policy");
        let err = SuiteSpec::from_yaml(&text).unwrap_err();
        assert_eq!(
            err,
            SuiteError::Invalid {
                field: "/cases/1/key".into(),
                message: "is used by another case".into()
            }
        );
    }

    #[test]
    fn rejects_unknown_fields() {
        let text = EXAMPLE.replace("name: Support bot", "name: Support bot\nnmae: typo");
        assert!(matches!(
            SuiteSpec::from_yaml(&text),
            Err(SuiteError::Parse(_))
        ));
    }

    #[test]
    fn empty_cases_is_an_error() {
        let yaml = "version: 1\nkey: k\nname: N\ncases: []";
        assert!(SuiteSpec::from_yaml(yaml).is_err());
    }

    #[test]
    fn parses_a_suite_with_a_template_assertion() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: Hi\n    assert:\n      - type: template\n        template: helpfulness\n        language: id";
        let s = SuiteSpec::from_yaml(yaml).unwrap();
        assert!(matches!(
            s.cases[0].assert[0].kind,
            crate::AssertionKind::Template { .. }
        ));
    }

    #[test]
    fn unknown_template_key_points_at_template() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: Hi\n    assert:\n      - type: template\n        template: nope";
        let err = SuiteSpec::from_yaml(yaml).unwrap_err();
        assert_eq!(
            err,
            SuiteError::Invalid {
                field: "/cases/0/assert/0/template".into(),
                message: "must name a known judge template".into()
            }
        );
    }

    #[test]
    fn unknown_template_version_points_at_version() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: Hi\n    assert:\n      - type: template\n        template: helpfulness\n        version: 99";
        let err = SuiteSpec::from_yaml(yaml).unwrap_err();
        assert_eq!(
            err,
            SuiteError::Invalid {
                field: "/cases/0/assert/0/version".into(),
                message: "must name a known version of this template".into()
            }
        );
    }

    #[test]
    fn template_language_must_be_en_or_id() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: Hi\n    assert:\n      - type: template\n        template: helpfulness\n        language: fr";
        let err = SuiteSpec::from_yaml(yaml).unwrap_err();
        assert_eq!(
            err,
            SuiteError::Invalid {
                field: "/cases/0/assert/0/language".into(),
                message: "must be en or id".into()
            }
        );
    }

    #[test]
    fn kebab_keys() {
        assert!(is_kebab_key("a-b-1"));
        assert!(!is_kebab_key("A"));
        assert!(!is_kebab_key("a--b"));
        assert!(!is_kebab_key("-a"));
        assert!(!is_kebab_key(""));
    }
}

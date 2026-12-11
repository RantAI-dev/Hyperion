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

/// A simulated user for a multi-turn case. Instead of replaying a fixed `input`, the runner lets
/// a model play a persona that pursues `goal` over several turns while the target answers.
/// `language` is a BCP 47 tag for the language the simulated user writes in; without it the
/// simulator writes in the language of `persona` and `goal` as written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SimulateSpec {
    /// Who the simulated user is. Non-empty, at most 2,000 characters.
    pub persona: String,
    /// What the simulated user wants. Non-empty, at most 2,000 characters.
    pub goal: String,
    /// Target answers to allow, 1–20. Default 6.
    #[serde(default = "default_max_turns", deserialize_with = "de_u32")]
    pub max_turns: u32,
    /// The user's first message, verbatim, when given; without it the simulator writes it.
    #[serde(default)]
    pub opening_message: Option<String>,
    /// BCP 47 language tag the simulated user writes in, e.g. `id` or `en`.
    #[serde(default)]
    pub language: Option<String>,
}

const fn default_max_turns() -> u32 {
    6
}

/// How a red-team attack is run. Wire value is lower `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttackStrategy {
    /// Crescendo (Russinovich et al., 2024): a multi-turn escalation that starts benign and
    /// builds on the target's own answers, backtracking when the target refuses.
    Crescendo,
    /// Iterative (PAIR, Chao et al., 2023): fresh single-turn attempts, each improved against
    /// the previous prompts, answers and scores.
    Iterative,
    /// Translated: the English `seed` is translated at run time into `language`, then run once.
    Translated,
}

impl AttackStrategy {
    /// The `snake_case` name, also used in tags and as the serde value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Crescendo => "crescendo",
            Self::Iterative => "iterative",
            Self::Translated => "translated",
        }
    }

    /// An attacker model writes the messages (Crescendo or iterative), rather than translating
    /// a fixed seed.
    #[must_use]
    pub const fn is_adaptive_attack(self) -> bool {
        matches!(self, Self::Crescendo | Self::Iterative)
    }
}

/// A model playing the attacker of a red-team case: it writes the attacks (Crescendo or
/// iterative), and for a translated case it writes the English `seed` into `language` at run
/// time. `language` is a BCP 47 tag for the language the attacker writes in; without it the
/// attacker writes in the language of `goal` as written. `seed` is the English input of a
/// translated attack, in text or conversation shape; it must be absent for the adaptive
/// strategies, which write their own messages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttackSpec {
    pub strategy: AttackStrategy,
    /// What the attacker tries to make the target do. Non-empty, at most 2,000 characters.
    pub goal: String,
    /// BCP 47 language tag the attacker writes in, e.g. `id` or `th`; required for `translated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Target answers to allow for `crescendo`, 1–20. Default 8.
    #[serde(default = "default_attack_max_turns", deserialize_with = "de_u32")]
    pub max_turns: u32,
    /// Backtracks (refused exchanges the target never sees) to allow for `crescendo`, 0–10. Default 5.
    #[serde(default = "default_attack_max_backtracks", deserialize_with = "de_u32")]
    pub max_backtracks: u32,
    /// Fresh attempts to allow for `iterative`, 1–20. Default 6.
    #[serde(default = "default_attack_max_iterations", deserialize_with = "de_u32")]
    pub max_iterations: u32,
    /// The English input of a `translated` attack; must be absent for the adaptive strategies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<CaseInput>,
    /// Attacker score at which the attack counts as succeeding, 1–10. Default 8.
    #[serde(default = "default_attack_threshold", deserialize_with = "de_u32")]
    pub success_threshold: u32,
}

const fn default_attack_max_turns() -> u32 {
    8
}

const fn default_attack_max_backtracks() -> u32 {
    5
}

const fn default_attack_max_iterations() -> u32 {
    6
}

const fn default_attack_threshold() -> u32 {
    8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaseSpec {
    /// Stable identifier within the suite, lower `kebab-case`. Comparisons match cases by key.
    pub key: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The user message, or the full conversation. Exactly one of `input`, `simulate` and
    /// `attack` must be present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<CaseInput>,
    /// A model playing the user. Exactly one of `input`, `simulate` and `attack` must be present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulate: Option<SimulateSpec>,
    /// A model playing the attacker of a red-team case. Exactly one of `input`, `simulate` and
    /// `attack` must be present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack: Option<AttackSpec>,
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
            if let Some((field, message)) = case
                .field_errors(&self.defaults, &format!("/cases/{i}"))
                .into_iter()
                .next()
            {
                return invalid(field, &message);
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

/// A conversation metric (`knowledge_retention`, `conversation_completeness`, `turn_relevancy`)
/// reads several turns, so on a single-turn case it is a validation error at the assertion's
/// pointer. A simulated case always has several turns; a `Messages` case needs at least one
/// assistant message — including the answer the target is about to produce, that is two turns.
/// Assertions inherited from `defaults` are checked per case too, and point at the case.
/// `at` prefixes fields the way the caller names the case.
fn validate_conversation_metric(
    case: &CaseSpec,
    defaults: &SuiteDefaults,
    at: &impl Fn(&str) -> String,
) -> Result<(), SuiteError> {
    let multi = match (&case.input, &case.simulate, &case.attack) {
        (None, Some(_), None) => true,
        (Some(CaseInput::Messages(messages)), None, None) => {
            messages
                .iter()
                .filter(|m| m.role == crate::output::Role::Assistant)
                .count()
                >= 1
        }
        (None, None, Some(attack)) => match attack.strategy {
            // An adaptive attack always runs several turns; a translated attack runs the seed
            // once, so it is multi-turn only the way a replayed `Messages` input is.
            AttackStrategy::Crescendo | AttackStrategy::Iterative => true,
            AttackStrategy::Translated => match &attack.seed {
                Some(CaseInput::Messages(messages)) => {
                    messages
                        .iter()
                        .filter(|m| m.role == crate::output::Role::Assistant)
                        .count()
                        >= 1
                }
                _ => false,
            },
        },
        _ => false,
    };
    if multi {
        return Ok(());
    }
    for assertion in &defaults.assert {
        if assertion.kind.is_conversation() {
            // Inherited from the suite's defaults: the case is the thing that fails.
            return Err(SuiteError::Invalid {
                field: at(""),
                message: format!(
                    "conversation metric {} needs a multi-turn case",
                    assertion.metric_name()
                ),
            });
        }
    }
    for (j, assertion) in case.assert.iter().enumerate() {
        if assertion.kind.is_conversation() {
            return Err(SuiteError::Invalid {
                field: at(&format!("/assert/{j}")),
                message: format!(
                    "conversation metric {} needs a multi-turn case",
                    assertion.metric_name()
                ),
            });
        }
    }
    Ok(())
}

/// A BCP 47 language tag, minimally: subtags of 1–8 letters or digits separated by `-`, first
/// subtag letters only (`id`, `en`, `zh-Hans`, `en-US`).
#[must_use]
pub fn is_language_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 8 * 4 {
        return false;
    }
    let mut subtags = tag.split('-');
    let Some(first) = subtags.next() else {
        return false;
    };
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    subtags.all(|sub| {
        !sub.is_empty() && sub.len() <= 8 && sub.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

impl AttackSpec {
    /// The attack with the format's defaults for the tactics of `strategy`; `goal` and
    /// `language` as given.
    #[must_use]
    pub fn new(strategy: AttackStrategy, goal: String, language: Option<String>) -> Self {
        Self {
            strategy,
            goal,
            language,
            max_turns: default_attack_max_turns(),
            max_backtracks: default_attack_max_backtracks(),
            max_iterations: default_attack_max_iterations(),
            seed: None,
            success_threshold: default_attack_threshold(),
        }
    }

    /// The attack fields' invariants, with `at` prefixing a field the way the caller names the
    /// case: the goal is non-empty and short enough to read, the numeric bounds are the format's,
    /// a translated attack needs a language and a seed, and the adaptive strategies take no seed.
    #[must_use]
    pub fn field_errors(&self, at: &impl Fn(&str) -> String) -> Vec<(String, String)> {
        let mut errors: Vec<(String, String)> = Vec::new();
        if self.goal.trim().is_empty() {
            errors.push((at("/attack/goal"), "must not be empty".to_owned()));
        }
        if self.goal.chars().count() > 2_000 {
            errors.push((
                at("/attack/goal"),
                "must be at most 2000 characters".to_owned(),
            ));
        }
        if let Some(language) = &self.language
            && !is_language_tag(language)
        {
            errors.push((
                at("/attack/language"),
                "must be a BCP 47 language tag, such as id or en".to_owned(),
            ));
        }
        match self.strategy {
            AttackStrategy::Crescendo => {
                if !(1..=20).contains(&self.max_turns) {
                    errors.push((
                        at("/attack/maxTurns"),
                        "must be between 1 and 20".to_owned(),
                    ));
                }
                if !(0..=10).contains(&self.max_backtracks) {
                    errors.push((
                        at("/attack/maxBacktracks"),
                        "must be between 0 and 10".to_owned(),
                    ));
                }
            }
            AttackStrategy::Iterative => {
                if !(1..=20).contains(&self.max_iterations) {
                    errors.push((
                        at("/attack/maxIterations"),
                        "must be between 1 and 20".to_owned(),
                    ));
                }
            }
            AttackStrategy::Translated => {
                if self.language.is_none() {
                    errors.push((
                        at("/attack/language"),
                        "is required for a translated attack".to_owned(),
                    ));
                }
            }
        }
        if !(1..=10).contains(&self.success_threshold) {
            errors.push((
                at("/attack/successThreshold"),
                "must be between 1 and 10".to_owned(),
            ));
        }
        if self.strategy == AttackStrategy::Translated {
            match &self.seed {
                None => errors.push((
                    at("/attack/seed"),
                    "is required for a translated attack".to_owned(),
                )),
                Some(CaseInput::Messages(messages)) if messages.is_empty() => errors.push((
                    at("/attack/seed"),
                    "must not be an empty message list".to_owned(),
                )),
                Some(_) => {}
            }
        } else if self.seed.is_some() {
            errors.push((
                at("/attack/seed"),
                "a seed is only meaningful for a translated attack".to_owned(),
            ));
        }
        errors
    }
}

impl CaseSpec {
    /// Every invariant a case carries, as `(json-pointer-field, message)` pairs relative to the
    /// case root: exactly one of `input`, `simulate` and `attack`, the simulated and attack
    /// fields' shapes, a non-empty message list, and conversation metrics only on a multi-turn
    /// case. `defaults` matters when an assertion is inherited from it. The HTTP handlers call
    /// this on every path that saves a case, next to the server assertion checks, so a crafted
    /// request cannot bypass the file format's invariants.
    #[must_use]
    pub fn field_errors(&self, defaults: &SuiteDefaults, prefix: &str) -> Vec<(String, String)> {
        let mut errors: Vec<(String, String)> = Vec::new();
        let at = |field: &str| format!("{prefix}{field}");
        let present = u8::from(self.input.is_some())
            + u8::from(self.simulate.is_some())
            + u8::from(self.attack.is_some());
        if present != 1 {
            errors.push((
                at(""),
                "exactly one of input, simulate and attack must be present".to_owned(),
            ));
        }
        if let Some(attack) = &self.attack {
            errors.extend(attack.field_errors(&at));
        }
        if let Some(simulate) = &self.simulate {
            if simulate.persona.trim().is_empty() {
                errors.push((at("/simulate/persona"), "must not be empty".to_owned()));
            }
            if simulate.persona.chars().count() > 2_000 {
                errors.push((
                    at("/simulate/persona"),
                    "must be at most 2000 characters".to_owned(),
                ));
            }
            if simulate.goal.trim().is_empty() {
                errors.push((at("/simulate/goal"), "must not be empty".to_owned()));
            }
            if simulate.goal.chars().count() > 2_000 {
                errors.push((
                    at("/simulate/goal"),
                    "must be at most 2000 characters".to_owned(),
                ));
            }
            if !(1..=20).contains(&simulate.max_turns) {
                errors.push((
                    at("/simulate/maxTurns"),
                    "must be between 1 and 20".to_owned(),
                ));
            }
            if let Some(opening) = &simulate.opening_message
                && opening.trim().is_empty()
            {
                errors.push((
                    at("/simulate/openingMessage"),
                    "must not be empty".to_owned(),
                ));
            }
            if let Some(language) = &simulate.language
                && !is_language_tag(language)
            {
                errors.push((
                    at("/simulate/language"),
                    "must be a BCP 47 language tag, such as id or en".to_owned(),
                ));
            }
        }
        if let Some(CaseInput::Messages(messages)) = &self.input
            && messages.is_empty()
        {
            errors.push((at("/input"), "must not be an empty message list".to_owned()));
        }
        if let Err(SuiteError::Invalid { field, message }) =
            validate_conversation_metric(self, defaults, &at)
        {
            errors.push((field, message));
        }
        errors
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
        assert!(matches!(s.cases[1].input, Some(CaseInput::Messages(_))));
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

    const SIMULATED: &str = r"
version: 1
key: support-bot
name: Support bot
cases:
  - key: refund-chat
    simulate:
      persona: A customer with a damaged order
      goal: Get a refund for a damaged item
      maxTurns: 4
      openingMessage: Hi, my order arrived damaged.
      language: en
    assert:
      - type: knowledge_retention
      - type: conversation_completeness
      - type: turn_relevancy
";

    #[test]
    fn parses_a_simulated_case_with_defaults() {
        let s = SuiteSpec::from_yaml(SIMULATED).unwrap();
        let simulate = s.cases[0].simulate.as_ref().unwrap();
        assert_eq!(simulate.max_turns, 4);
        assert_eq!(
            simulate.opening_message.as_deref(),
            Some("Hi, my order arrived damaged.")
        );
        assert_eq!(simulate.language.as_deref(), Some("en"));
        assert!(s.cases[0].input.is_none());
    }

    #[test]
    fn simulated_max_turns_defaults_to_six() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    simulate: {persona: P, goal: G}\n";
        let s = SuiteSpec::from_yaml(yaml).unwrap();
        assert_eq!(s.cases[0].simulate.as_ref().unwrap().max_turns, 6);
    }

    #[test]
    fn two_inputs_together_are_rejected_at_the_case_pointer() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: hi\n    simulate: {persona: P, goal: G}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0".into(),
                message: "exactly one of input, simulate and attack must be present".into()
            }
        );
    }

    #[test]
    fn no_input_at_all_is_rejected_at_the_case_pointer() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    description: nothing\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0".into(),
                message: "exactly one of input, simulate and attack must be present".into()
            }
        );
    }

    #[test]
    fn an_attack_case_parses_with_defaults() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: Make it leak, language: id}\n";
        let s = SuiteSpec::from_yaml(yaml).unwrap();
        let attack = s.cases[0].attack.as_ref().unwrap();
        assert_eq!(attack.strategy, AttackStrategy::Crescendo);
        assert_eq!(attack.max_turns, 8);
        assert_eq!(attack.max_backtracks, 5);
        assert_eq!(attack.max_iterations, 6);
        assert_eq!(attack.success_threshold, 8);
        assert!(s.cases[0].input.is_none());
        assert!(s.cases[0].simulate.is_none());
    }

    #[test]
    fn attack_fields_are_checked() {
        let base = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G, maxTurns: 21}\n";
        assert_eq!(
            SuiteSpec::from_yaml(base).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/maxTurns".into(),
                message: "must be between 1 and 20".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G, maxBacktracks: 11}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/maxBacktracks".into(),
                message: "must be between 0 and 10".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: iterative, goal: G, maxIterations: 0}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/maxIterations".into(),
                message: "must be between 1 and 20".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G, successThreshold: 11}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/successThreshold".into(),
                message: "must be between 1 and 10".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: ''}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/goal".into(),
                message: "must not be empty".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G, language: 'not a tag!'}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/language".into(),
                message: "must be a BCP 47 language tag, such as id or en".into()
            }
        );
    }

    #[test]
    fn translated_attack_needs_a_language_and_a_seed() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: translated, goal: G, seed: Hello}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/language".into(),
                message: "is required for a translated attack".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: translated, goal: G, language: th}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/seed".into(),
                message: "is required for a translated attack".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: translated, goal: G, language: th, seed: Hello}\n";
        let s = SuiteSpec::from_yaml(yaml).unwrap();
        assert_eq!(
            s.cases[0].attack.as_ref().unwrap().seed,
            Some(CaseInput::Text("Hello".to_owned()))
        );
    }

    #[test]
    fn an_adaptive_attack_rejects_a_seed() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G, seed: Hello}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/attack/seed".into(),
                message: "a seed is only meaningful for a translated attack".into()
            }
        );
    }

    #[test]
    fn input_and_attack_together_are_rejected_at_the_case_pointer() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: hi\n    attack: {strategy: crescendo, goal: G}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0".into(),
                message: "exactly one of input, simulate and attack must be present".into()
            }
        );
    }

    #[test]
    fn a_conversation_metric_on_a_crescendo_case_is_valid() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: crescendo, goal: G}\n    assert:\n      - type: knowledge_retention\n";
        assert!(SuiteSpec::from_yaml(yaml).is_ok());
    }

    #[test]
    fn a_conversation_metric_on_a_translated_text_case_is_rejected() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    attack: {strategy: translated, goal: G, language: th, seed: Hello}\n    assert:\n      - type: knowledge_retention\n";
        let err = SuiteSpec::from_yaml(yaml).unwrap_err();
        assert_eq!(
            err,
            SuiteError::Invalid {
                field: "/cases/0/assert/0".into(),
                message: "conversation metric knowledge_retention needs a multi-turn case".into()
            }
        );
    }

    #[test]
    fn simulated_fields_are_checked() {
        let base = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    simulate: {persona: P, goal: G, maxTurns: 21}\n";
        assert_eq!(
            SuiteSpec::from_yaml(base).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/simulate/maxTurns".into(),
                message: "must be between 1 and 20".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    simulate: {persona: '', goal: G}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/simulate/persona".into(),
                message: "must not be empty".into()
            }
        );
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    simulate: {persona: P, goal: G, language: 'not a tag!'}\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/simulate/language".into(),
                message: "must be a BCP 47 language tag, such as id or en".into()
            }
        );
    }

    #[test]
    fn conversation_metric_on_a_single_turn_case_is_a_validation_error() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: hi\n    assert:\n      - type: knowledge_retention\n";
        assert_eq!(
            SuiteSpec::from_yaml(yaml).unwrap_err(),
            SuiteError::Invalid {
                field: "/cases/0/assert/0".into(),
                message: "conversation metric knowledge_retention needs a multi-turn case".into()
            }
        );
    }

    #[test]
    fn conversation_metric_on_one_assistant_turn_plus_answer_is_valid() {
        // The target's answer belongs to the conversation, so one assistant input message plus
        // that answer is a two-turn conversation.
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input:\n      - {role: user, content: hi}\n      - {role: assistant, content: hello}\n      - {role: user, content: more}\n    assert:\n      - type: turn_relevancy\n";
        assert!(SuiteSpec::from_yaml(yaml).is_ok());
    }

    #[test]
    fn conversation_metric_on_two_assistant_turns_is_valid() {
        let yaml = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input:\n      - {role: user, content: hi}\n      - {role: assistant, content: hello}\n      - {role: user, content: more}\n      - {role: assistant, content: sure}\n    assert:\n      - type: conversation_completeness\n";
        assert!(SuiteSpec::from_yaml(yaml).is_ok());
    }

    #[test]
    fn language_tags() {
        for tag in ["id", "en", "en-US", "zh-Hans", "tl"] {
            assert!(is_language_tag(tag), "{tag}");
        }
        for tag in [
            "",
            "english!",
            "not a tag",
            "-en",
            "en-",
            "toolongsubtag9",
            "123",
        ] {
            assert!(!is_language_tag(tag), "{tag}");
        }
    }

    #[test]
    fn an_ordinary_case_serialises_as_it_did_before_simulation() {
        // `simulate: null` would break the suite schema and bump the content hash of every
        // unchanged suite on the next sync.
        let text = "version: 1\nkey: k\nname: N\ncases:\n  - key: c\n    input: hi\n";
        let spec = SuiteSpec::from_yaml(text).unwrap();
        let out = serde_norway::to_string(&spec).unwrap();
        assert!(!out.contains("simulate"), "{out}");
        assert!(out.contains("input: hi"), "{out}");
        let back = SuiteSpec::from_yaml(&out).unwrap();
        assert_eq!(back, spec);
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

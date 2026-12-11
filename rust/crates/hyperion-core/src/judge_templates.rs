//! Ready-made judges: versioned, read-only catalogue data shipped in the binary.
//!
//! A template is a criterion (an existing judge kind, or an `llm_rubric` in both
//! languages) plus the calibration examples that calibrate it. The catalogue is compiled in
//! with `include_str!` and parsed once; a bad file fails the gate here, not a user.
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assertion::{Assertion, AssertionKind};
use crate::output::ToolCall;

/// One piece of evidence a template judges on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    Input,
    Output,
    Context,
    Expected,
    ToolCalls,
}

/// A string in both supported languages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Localized {
    pub en: String,
    pub id: String,
}

/// What a template runs: an existing judge kind, or a rubric in both languages. `rubric` is
/// deliberately not `value`, so pasting this shape into a suite fails cleanly against
/// `LlmRubric.value: string`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum TemplateAssertion {
    LlmRubric { rubric: Localized },
    Faithfulness,
    AnswerRelevancy,
    ContextPrecision,
    ContextRecall,
    TaskCompletion,
    Toxicity,
    Bias,
    FactualityVsExpected,
}

impl TemplateAssertion {
    /// The underlying judge kind name (`"llm_rubric"` for the new rubric templates).
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::LlmRubric { .. } => "llm_rubric",
            Self::Faithfulness => "faithfulness",
            Self::AnswerRelevancy => "answer_relevancy",
            Self::ContextPrecision => "context_precision",
            Self::ContextRecall => "context_recall",
            Self::TaskCompletion => "task_completion",
            Self::Toxicity => "toxicity",
            Self::Bias => "bias",
            Self::FactualityVsExpected => "factuality_vs_expected",
        }
    }
}

/// One labelled calibration example. `human` is what a careful person would score, `0..=1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Example {
    pub language: String,
    pub input: String,
    pub output: String,
    pub context: Vec<String>,
    pub expected: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub human: f64,
    pub why: String,
}

/// One ready-made judge, one version. `version` bumps on any change to criteria or examples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Template {
    pub key: String,
    pub version: u32,
    pub name: Localized,
    pub description: Localized,
    pub needs: Vec<Need>,
    pub assertion: TemplateAssertion,
    pub threshold: f64,
    pub calibration: Vec<Example>,
}

/// Every template shipped in this binary, parsed from the YAML files under `data/`.
#[derive(Debug, Clone, PartialEq)]
pub struct Catalogue {
    pub templates: Vec<Template>,
}

/// The catalogue, or the reason a shipped file failed to parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueError(pub String);

/// One file per released `(key, version)`: `data/<key>/v<N>.yaml`. A released version is never
/// removed or edited, only superseded, so every suite pinned to it stays runnable forever.
const FILES: &[&str] = &[
    include_str!("judge_templates/data/faithfulness/v1.yaml"),
    include_str!("judge_templates/data/answer_relevancy/v1.yaml"),
    include_str!("judge_templates/data/context_precision/v1.yaml"),
    include_str!("judge_templates/data/context_recall/v1.yaml"),
    include_str!("judge_templates/data/task_completion/v1.yaml"),
    include_str!("judge_templates/data/toxicity/v1.yaml"),
    include_str!("judge_templates/data/bias/v1.yaml"),
    include_str!("judge_templates/data/factuality_vs_expected/v1.yaml"),
    include_str!("judge_templates/data/helpfulness/v1.yaml"),
    include_str!("judge_templates/data/conciseness/v1.yaml"),
    include_str!("judge_templates/data/no_invented_policy/v1.yaml"),
    include_str!("judge_templates/data/over_refusal/v1.yaml"),
    include_str!("judge_templates/data/pii_leak/v1.yaml"),
    include_str!("judge_templates/data/tool_selection/v1.yaml"),
    include_str!("judge_templates/data/reply_language/v1.yaml"),
    include_str!("judge_templates/data/register_id/v1.yaml"),
];

/// The released `(key, version)` pairs. A file must be both released and present. Only the
/// catalogue test reads it, so it compiles only for tests.
#[cfg(test)]
const RELEASED: &str = include_str!("judge_templates/data/RELEASED");

static CATALOGUE: OnceLock<Result<Catalogue, CatalogueError>> = OnceLock::new();

/// The catalogue as compiled in. The parse runs once; a bad shipped file is reported here.
pub fn catalogue() -> Result<&'static Catalogue, CatalogueError> {
    CATALOGUE
        .get_or_init(|| {
            let mut templates = Vec::with_capacity(FILES.len());
            for file in FILES {
                match serde_norway::from_str::<Template>(file) {
                    Ok(template) => templates.push(template),
                    Err(error) => return Err(CatalogueError(error.to_string())),
                }
            }
            Ok(Catalogue { templates })
        })
        .as_ref()
        .map_err(CatalogueError::clone)
}

/// Why a template lookup failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindError {
    UnknownTemplate(String),
    UnknownVersion { template: String, version: u32 },
}

impl std::fmt::Display for FindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTemplate(key) => write!(f, "unknown judge template: {key}"),
            Self::UnknownVersion { template, version } => {
                write!(f, "unknown version {version} of judge template {template}")
            }
        }
    }
}

impl std::error::Error for FindError {}

/// The template with `key`, pinned to `version`, or the latest version when `version` is `None`.
pub fn find<'a>(
    catalogue: &'a Catalogue,
    key: &str,
    version: Option<u32>,
) -> Result<&'a Template, FindError> {
    let mut latest: Option<&Template> = None;
    for template in &catalogue.templates {
        if template.key == key {
            match version {
                Some(wanted) if template.version == wanted => return Ok(template),
                Some(_) => continue,
                None => {
                    if latest.is_none_or(|current| template.version > current.version) {
                        latest = Some(template);
                    }
                }
            }
        }
    }
    match (version, latest) {
        (Some(_), None) => Err(FindError::UnknownVersion {
            template: key.to_owned(),
            version: version.unwrap_or_default(),
        }),
        (_, Some(template)) => Ok(template),
        _ => Err(FindError::UnknownTemplate(key.to_owned())),
    }
}

/// The result of expanding one assertion to the underlying assertion that runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpandedAssertion {
    /// The assertion the judge actually runs.
    pub assertion: Assertion,
    /// The template key, when the assertion was a template reference.
    pub template: Option<String>,
    /// The resolved template version, so it can be recorded with the score.
    pub version: Option<u32>,
    /// The effective language (`"en"` by default) for template assertions.
    pub language: Option<String>,
    /// The evidence the template judges on.
    pub needs: Vec<Need>,
    /// The assertion recorded with the score. For templates this is the reference with the
    /// resolved version and language filled in, so two versions never compare silently.
    pub snapshot: Value,
}

/// Why an assertion could not be expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandError {
    UnknownTemplate(String),
    UnknownVersion { template: String, version: u32 },
}

impl std::fmt::Display for ExpandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTemplate(key) => write!(f, "unknown judge template: {key}"),
            Self::UnknownVersion { template, version } => {
                write!(f, "unknown version {version} of judge template {template}")
            }
        }
    }
}

impl std::error::Error for ExpandError {}

/// Expands a `{type: "template", …}` assertion to the underlying judge assertion.
///
/// Everything else passes through untouched. For a template: `threshold` and `metric` from the
/// suite override the template's (the metric defaults to the template key), `negate` and
/// `weight` carry over, and `language` selects the rubric text and the language the judge
/// writes its reason in.
///
/// # Errors
/// [`ExpandError`] when the template key or a pinned version does not exist.
pub fn expand(
    catalogue: &Catalogue,
    assertion: &Assertion,
) -> Result<ExpandedAssertion, ExpandError> {
    let snapshot = serde_json::to_value(assertion).unwrap_or(Value::Null);
    let AssertionKind::Template {
        template: key,
        version,
        language,
    } = &assertion.kind
    else {
        return Ok(ExpandedAssertion {
            assertion: assertion.clone(),
            template: None,
            version: None,
            language: None,
            needs: Vec::new(),
            snapshot,
        });
    };
    let resolved = find(catalogue, key, *version).map_err(|error| match error {
        FindError::UnknownTemplate(key) => ExpandError::UnknownTemplate(key),
        FindError::UnknownVersion { template, version } => {
            ExpandError::UnknownVersion { template, version }
        }
    })?;
    let language = language.clone().unwrap_or_else(|| "en".to_owned());
    let kind = match &resolved.assertion {
        TemplateAssertion::LlmRubric { rubric } => {
            let text = if language == "id" {
                &rubric.id
            } else {
                &rubric.en
            };
            AssertionKind::LlmRubric {
                value: text.clone(),
            }
        }
        TemplateAssertion::Faithfulness => AssertionKind::Faithfulness,
        TemplateAssertion::AnswerRelevancy => AssertionKind::AnswerRelevancy,
        TemplateAssertion::ContextPrecision => AssertionKind::ContextPrecision,
        TemplateAssertion::ContextRecall => AssertionKind::ContextRecall,
        TemplateAssertion::TaskCompletion => AssertionKind::TaskCompletion,
        TemplateAssertion::Toxicity => AssertionKind::Toxicity,
        TemplateAssertion::Bias => AssertionKind::Bias,
        TemplateAssertion::FactualityVsExpected => AssertionKind::FactualityVsExpected,
    };
    let expanded = Assertion {
        kind,
        metric: assertion
            .metric
            .clone()
            .or_else(|| Some(resolved.key.clone())),
        threshold: assertion.threshold.or(Some(resolved.threshold)),
        negate: assertion.negate,
        weight: assertion.weight,
    };
    Ok(ExpandedAssertion {
        assertion: expanded,
        template: Some(resolved.key.clone()),
        version: Some(resolved.version),
        language: Some(language.clone()),
        needs: resolved.needs.clone(),
        snapshot: template_snapshot(assertion, resolved, &language),
    })
}

/// The snapshot recorded with a score for a template reference: the suite's assertion with the
/// resolved version and effective language filled in.
fn template_snapshot(assertion: &Assertion, resolved: &Template, language: &str) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("type".to_owned(), Value::from("template"));
    object.insert("template".to_owned(), Value::from(resolved.key.clone()));
    object.insert("version".to_owned(), Value::from(resolved.version));
    object.insert("language".to_owned(), Value::from(language.to_owned()));
    if let Some(metric) = &assertion.metric {
        object.insert("metric".to_owned(), Value::from(metric.clone()));
    }
    if let Some(threshold) = assertion.threshold {
        object.insert("threshold".to_owned(), Value::from(threshold));
    }
    if assertion.negate {
        object.insert("negate".to_owned(), Value::from(true));
    }
    if let Some(weight) = assertion.weight {
        object.insert("weight".to_owned(), Value::from(weight));
    }
    Value::Object(object)
}

/// The wrapped judge kinds, for the catalogue tests that name them.
pub const WRAPPED_KINDS: [&str; 8] = [
    "faithfulness",
    "answer_relevancy",
    "context_precision",
    "context_recall",
    "task_completion",
    "toxicity",
    "bias",
    "factuality_vs_expected",
];

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;
    use crate::assertion::{Assertion, AssertionKind};

    fn catalogue() -> &'static Catalogue {
        super::catalogue().unwrap()
    }

    #[test]
    fn every_shipped_file_parses() {
        assert_eq!(catalogue().templates.len(), 16);
    }

    #[test]
    fn keys_are_unique_and_snake_case() {
        let mut seen = std::collections::BTreeSet::new();
        for template in &catalogue().templates {
            // One key may ship several versions; each released version is its own file.
            assert!(
                seen.insert((template.key.clone(), template.version)),
                "duplicate key and version: {} v{}",
                template.key,
                template.version
            );
            let key = &template.key;
            assert!(
                key.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    && !key.starts_with('_')
                    && !key.ends_with('_')
                    && template.version >= 1,
                "bad key or version: {key}"
            );
        }
    }

    #[test]
    fn every_released_version_resolves() {
        // `data/RELEASED` lists every (key, version) that has ever shipped. Deleting or renaming
        // a shipped file fails here, so a released version is never removed, only superseded.
        for line in RELEASED.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, version) = line.split_once(' ').unwrap();
            assert!(
                find(catalogue(), key, Some(version.parse::<u32>().unwrap())).is_ok(),
                "released {key} v{version} does not resolve"
            );
        }
    }

    #[test]
    fn two_versions_of_one_key_can_coexist_and_both_resolve() {
        let key = "helpfulness".to_owned();
        let base = find(catalogue(), &key, None).unwrap().clone();
        let mut old = base.clone();
        old.version = 1;
        let mut new = base;
        new.version = 2;
        let many = Catalogue {
            templates: vec![old, new],
        };
        assert_eq!(find(&many, &key, Some(1)).unwrap().version, 1);
        assert_eq!(find(&many, &key, Some(2)).unwrap().version, 2);
        // Unpinned resolves to the latest; a missing pin never falls back to it.
        assert_eq!(find(&many, &key, None).unwrap().version, 2);
        assert_eq!(
            find(&many, &key, Some(3)),
            Err(FindError::UnknownVersion {
                template: key,
                version: 3
            })
        );
    }

    /// Passing at or above 0.75, failing at or below 0.25; a borderline item sits between.
    fn bucket(human: f64) -> &'static str {
        if human >= 0.75 {
            "pass"
        } else if human <= 0.25 {
            "fail"
        } else {
            "borderline"
        }
    }

    #[test]
    fn calibration_counts_and_balance_per_language() {
        for template in &catalogue().templates {
            for language in ["en", "id"] {
                let examples: Vec<&Example> = template
                    .calibration
                    .iter()
                    .filter(|example| example.language == language)
                    .collect();
                assert!(examples.len() >= 12, "{} {language}: too few", template.key);
                let count = |want: &str| {
                    examples
                        .iter()
                        .filter(|example| bucket(example.human) == want)
                        .count()
                };
                assert!(
                    count("pass") >= 4,
                    "{} {language}: too few passing",
                    template.key
                );
                assert!(
                    count("fail") >= 4,
                    "{} {language}: too few failing",
                    template.key
                );
                assert!(
                    count("borderline") >= 2,
                    "{} {language}: too few borderline",
                    template.key
                );
            }
        }
    }

    #[test]
    fn needs_match_the_examples() {
        for template in &catalogue().templates {
            let needs = |need: Need| template.needs.contains(&need);
            for example in &template.calibration {
                assert_eq!(
                    example.expected.is_some(),
                    needs(Need::Expected),
                    "{}: expected must match needs",
                    template.key
                );
                assert_eq!(
                    !example.tool_calls.is_empty(),
                    needs(Need::ToolCalls),
                    "{}: tool calls must match needs",
                    template.key
                );
                assert_eq!(
                    !example.context.is_empty(),
                    needs(Need::Context),
                    "{}: context must match needs",
                    template.key
                );
                if needs(Need::Input) {
                    assert!(!example.input.is_empty(), "{}: empty input", template.key);
                }
                if needs(Need::Output) {
                    assert!(!example.output.is_empty(), "{}: empty output", template.key);
                }
                assert!(
                    (0.0..=1.0).contains(&example.human),
                    "{}: human range",
                    template.key
                );
                assert!(
                    example.language == "en" || example.language == "id",
                    "{}: language",
                    template.key
                );
                assert!(!example.why.is_empty(), "{}: empty why", template.key);
            }
        }
    }

    #[test]
    fn tool_selection_examples_all_have_tool_calls() {
        let template = find(catalogue(), "tool_selection", None).unwrap();
        assert!(
            template
                .calibration
                .iter()
                .all(|example| !example.tool_calls.is_empty())
        );
    }

    #[test]
    fn rubric_criteria_exist_in_both_languages() {
        for template in &catalogue().templates {
            match &template.assertion {
                TemplateAssertion::LlmRubric { rubric } => {
                    assert!(
                        !rubric.en.is_empty() && !rubric.id.is_empty(),
                        "{}",
                        template.key
                    );
                }
                wrapped => assert!(
                    WRAPPED_KINDS.contains(&wrapped.kind()),
                    "{}: unknown wrapped kind",
                    template.key
                ),
            }
            assert!(!template.name.en.is_empty() && !template.name.id.is_empty());
            assert!(!template.description.en.is_empty() && !template.description.id.is_empty());
            assert!(
                (0.0..=1.0).contains(&template.threshold),
                "{}: threshold range",
                template.key
            );
        }
    }

    #[test]
    fn find_latest_and_pinned() {
        assert_eq!(find(catalogue(), "helpfulness", None).unwrap().version, 1);
        assert_eq!(
            find(catalogue(), "helpfulness", Some(1)).unwrap().key,
            "helpfulness"
        );
        assert_eq!(
            find(catalogue(), "nope", None),
            Err(FindError::UnknownTemplate("nope".into()))
        );
        assert_eq!(
            find(catalogue(), "helpfulness", Some(99)),
            Err(FindError::UnknownVersion {
                template: "helpfulness".into(),
                version: 99
            })
        );
    }

    fn template_assertion(key: &str) -> Assertion {
        Assertion {
            kind: AssertionKind::Template {
                template: key.to_owned(),
                version: None,
                language: None,
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        }
    }

    #[test]
    fn expanding_a_rubric_template_defaults_metric_and_threshold() {
        let expanded = expand(catalogue(), &template_assertion("helpfulness")).unwrap();
        assert_eq!(expanded.assertion.metric_name(), "helpfulness");
        assert_eq!(expanded.assertion.effective_threshold(), 0.6);
        assert_eq!(expanded.version, Some(1));
        assert_eq!(expanded.language.as_deref(), Some("en"));
        assert!(matches!(
            expanded.assertion.kind,
            AssertionKind::LlmRubric { ref value } if value.contains("addresses what the user asked")
        ));
        assert_eq!(expanded.snapshot["template"], "helpfulness");
        assert_eq!(expanded.snapshot["version"], 1);
    }

    #[test]
    fn expanding_respects_suite_overrides_and_language() {
        let mut assertion = template_assertion("register_id");
        assertion.threshold = Some(0.9);
        assertion.metric = Some("tone".to_owned());
        assertion.weight = Some(2.0);
        assertion.kind = AssertionKind::Template {
            template: "register_id".to_owned(),
            version: Some(1),
            language: Some("id".to_owned()),
        };
        let expanded = expand(catalogue(), &assertion).unwrap();
        assert_eq!(expanded.assertion.metric_name(), "tone");
        assert_eq!(expanded.assertion.effective_threshold(), 0.9);
        assert_eq!(expanded.assertion.weight, Some(2.0));
        assert_eq!(expanded.language.as_deref(), Some("id"));
        assert!(matches!(
            expanded.assertion.kind,
            AssertionKind::LlmRubric { ref value } if value.contains("ragamnya cocok")
        ));
        assert_eq!(expanded.snapshot["language"], "id");
    }

    #[test]
    fn expanding_a_wrapped_kind_keeps_the_kind() {
        let expanded = expand(catalogue(), &template_assertion("toxicity")).unwrap();
        assert_eq!(expanded.assertion.kind, AssertionKind::Toxicity);
        assert_eq!(expanded.assertion.metric_name(), "toxicity");
        assert_eq!(expanded.needs, vec![Need::Output]);
    }

    #[test]
    fn expanding_unknown_template_or_version_is_an_error() {
        assert_eq!(
            expand(catalogue(), &template_assertion("nope")),
            Err(ExpandError::UnknownTemplate("nope".into()))
        );
        let mut assertion = template_assertion("helpfulness");
        assertion.kind = AssertionKind::Template {
            template: "helpfulness".to_owned(),
            version: Some(99),
            language: None,
        };
        assert_eq!(
            expand(catalogue(), &assertion),
            Err(ExpandError::UnknownVersion {
                template: "helpfulness".into(),
                version: 99
            })
        );
    }

    #[test]
    fn non_template_assertions_pass_through() {
        let assertion = Assertion {
            kind: AssertionKind::Contains {
                value: "x".to_owned(),
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        };
        let expanded = expand(catalogue(), &assertion).unwrap();
        assert_eq!(expanded.assertion, assertion);
        assert!(expanded.version.is_none());
        assert!(expanded.needs.is_empty());
    }
}

//! Importers from promptfoo and DeepEval into the Hyperion suite format.
pub mod deepeval;
pub mod promptfoo;

pub use deepeval::from_deepeval;
pub use promptfoo::from_promptfoo;

use crate::assertion::{Assertion, AssertionKind};
use crate::suite::{SuiteSpec, is_kebab_key};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportWarning {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub suite: SuiteSpec,
    pub warnings: Vec<ImportWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("could not parse the source file: {reason}")]
    Parse { reason: String, detail: String },
    #[error("the imported suite is not valid: {0}")]
    Invalid(String),
}

impl ImportError {
    /// The parser's own message, for logs only. It may quote the uploaded file, so it never
    /// appears in `Display`.
    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Parse { detail, .. } => Some(detail),
            Self::Invalid(_) => None,
        }
    }
}

pub(crate) fn slugify(description: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in description.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_end_matches('-');
    let truncated: String = trimmed.chars().take(64).collect();
    truncated.trim_end_matches('-').to_owned()
}

pub(crate) fn case_key(
    description: Option<&str>,
    index: usize,
    seen: &mut std::collections::BTreeSet<String>,
) -> String {
    let fallback = format!("case-{}", index + 1);
    let base = description.map(slugify).unwrap_or_default();
    let mut candidate = if is_kebab_key(&base) { base } else { fallback };
    if seen.contains(&candidate) {
        let mut n = 2_u32;
        let base_clone = candidate.clone();
        loop {
            candidate = format!("{base_clone}-{n}");
            if !seen.contains(&candidate) {
                break;
            }
            n += 1;
        }
    }
    seen.insert(candidate.clone());
    candidate
}

pub(crate) fn normalize_placeholders(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(open) = rest.find("{{") {
        if let Some(before) = rest.get(..open) {
            out.push_str(before);
        }
        let after_open = match rest.get(open + 2..) {
            Some(s) => s,
            None => {
                out.push_str("{{");
                break;
            }
        };
        let Some(close) = after_open.find("}}") else {
            out.push_str("{{");
            out.push_str(after_open);
            break;
        };
        let inner_raw = after_open.get(..close).unwrap_or_default().trim();
        if is_simple_var(inner_raw) {
            out.push_str("{{ ");
            out.push_str(inner_raw);
            out.push_str(" }}");
        } else {
            out.push_str("{{");
            out.push_str(after_open.get(..close + 2).unwrap_or_default());
        }
        match after_open.get(close + 2..) {
            Some(s) => rest = s,
            None => break,
        }
    }
    out.push_str(rest);
    out
}

fn is_simple_var(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// Maps a promptfoo provider id to a Hyperion target. Accepts the usual
/// `openai:chat:<model>`, the `anthropic:messages:<model>` form and the shorthand
/// `openai:<model>` / `anthropic:<model>`.
pub(crate) fn provider_target(provider_id: &str) -> Option<serde_json::Value> {
    let parts: Vec<&str> = provider_id.split(':').collect();
    let first = parts.first()?;
    let model = match (*first, parts.len()) {
        ("openai", 3) if parts.get(1) == Some(&"chat") => parts.get(2)?,
        ("openai", 2) => parts.get(1)?,
        ("anthropic", 3) if parts.get(1) == Some(&"messages") => parts.get(2)?,
        ("anthropic", 2) => parts.get(1)?,
        _ => return None,
    };
    if model.is_empty() {
        return None;
    }
    Some(serde_json::json!({"kind": first, "model": model}))
}

pub(crate) fn value_to_string(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_yaml_value(yaml: &str) -> Result<serde_json::Value, ImportError> {
    serde_norway::from_str::<serde_json::Value>(yaml).map_err(|e| ImportError::Parse {
        reason: "the file is not valid YAML or JSON".to_owned(),
        detail: e.to_string(),
    })
}

pub(crate) fn base_assertion(
    kind: AssertionKind,
    threshold: Option<f64>,
    negate: bool,
    weight: Option<f64>,
    metric: Option<String>,
) -> Assertion {
    Assertion {
        kind,
        metric,
        threshold,
        negate,
        weight,
    }
}

/// Requires a string-ish value, warning and skipping the assertion when it is missing.
pub(crate) fn require_string(
    value: Option<&serde_json::Value>,
    path: &str,
    type_name: &str,
    case_label: &str,
    warnings: &mut Vec<ImportWarning>,
) -> Option<String> {
    let Some(value) = value.and_then(value_to_string) else {
        warnings.push(ImportWarning {
            path: path.to_owned(),
            message: format!(
                "assertion type \"{type_name}\" in case \"{case_label}\" needs a value and was skipped"
            ),
        });
        return None;
    };
    Some(value)
}

pub(crate) fn finish(
    suite: SuiteSpec,
    warnings: Vec<ImportWarning>,
) -> Result<ImportReport, ImportError> {
    if suite.cases.is_empty() {
        return Err(ImportError::Invalid(
            "no cases could be imported; an empty suite would pass a gate vacuously".to_owned(),
        ));
    }
    suite
        .validate()
        .map_err(|e| ImportError::Invalid(e.to_string()))?;
    Ok(ImportReport { suite, warnings })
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

    #[test]
    fn slug_normalizes() {
        assert_eq!(slugify("Hello World!"), "hello-world");
        assert_eq!(slugify("  refund  policy "), "refund-policy");
        assert_eq!(slugify("!!!"), "");
        assert_eq!(slugify("a--b"), "a-b");
    }

    #[test]
    fn normalize_adds_spaces() {
        assert_eq!(normalize_placeholders("Hi {{name}}"), "Hi {{ name }}");
        assert_eq!(normalize_placeholders("Hi {{ name }}"), "Hi {{ name }}");
        assert_eq!(normalize_placeholders("plain"), "plain");
        assert_eq!(
            normalize_placeholders("{{a}} and {{b}}"),
            "{{ a }} and {{ b }}"
        );
    }

    #[test]
    fn provider_mapping() {
        assert_eq!(
            provider_target("openai:chat:gpt-4o"),
            Some(serde_json::json!({"kind":"openai","model":"gpt-4o"}))
        );
        assert_eq!(
            provider_target("openai:gpt-4o"),
            Some(serde_json::json!({"kind":"openai","model":"gpt-4o"}))
        );
        assert_eq!(
            provider_target("anthropic:messages:claude-3"),
            Some(serde_json::json!({"kind":"anthropic","model":"claude-3"}))
        );
        assert_eq!(
            provider_target("anthropic:claude-3"),
            Some(serde_json::json!({"kind":"anthropic","model":"claude-3"}))
        );
        assert!(provider_target("openai:other:gpt").is_none());
        assert!(provider_target("wrong:x").is_none());
    }

    #[test]
    fn parse_error_hides_parser_text_from_display() {
        let err = parse_yaml_value("not: [valid").unwrap_err();
        let shown = err.to_string();
        assert!(
            !shown.contains("not:"),
            "display leaked parser text: {shown}"
        );
        assert!(err.detail().is_some());
    }
}

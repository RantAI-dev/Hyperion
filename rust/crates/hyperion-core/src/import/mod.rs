//! Importers from promptfoo and DeepEval into the Hyperion suite format.
pub mod deepeval;
pub mod promptfoo;

pub use deepeval::from_deepeval;
pub use promptfoo::from_promptfoo;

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
    #[error("could not parse the source file: {0}")]
    Parse(String),
    #[error("the imported suite is not valid: {0}")]
    Invalid(String),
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

pub(crate) fn provider_target(provider_id: &str) -> Option<serde_json::Value> {
    let parts: Vec<&str> = provider_id.split(':').collect();
    let first = parts.first()?;
    if *first == "openai" {
        if parts.len() == 3 && parts.get(1) == Some(&"chat") {
            let model = parts.get(2)?;
            if model.is_empty() {
                return None;
            }
            return Some(serde_json::json!({"kind": "openai", "model": model}));
        }
        if parts.len() == 2 {
            let model = parts.get(1)?;
            if model.is_empty() {
                return None;
            }
            return Some(serde_json::json!({"kind": "openai", "model": model}));
        }
        return None;
    }
    if *first == "anthropic" {
        if parts.len() == 3 && parts.get(1) == Some(&"messages") {
            let model = parts.get(2)?;
            if model.is_empty() {
                return None;
            }
            return Some(serde_json::json!({"kind": "anthropic", "model": model}));
        }
        return None;
    }
    None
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
    serde_norway::from_str::<serde_json::Value>(yaml).map_err(|e| ImportError::Parse(e.to_string()))
}

pub(crate) fn finish(
    suite: SuiteSpec,
    warnings: Vec<ImportWarning>,
) -> Result<ImportReport, ImportError> {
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
        assert!(provider_target("anthropic:claude-3").is_none());
        assert!(provider_target("openai:other:gpt").is_none());
        assert!(provider_target("wrong:x").is_none());
    }
}

//! Template rendering and secret resolution.
//!
//! Secrets are referenced only through templates as `{{ secrets.NAME }}`. A config
//! is scanned for the names it references and resolved up front, so a missing
//! secret fails at build time instead of mid-trial. Secret values are kept in a
//! separate map that is never written to cache keys, errors, or logs.
use std::collections::{BTreeMap, BTreeSet};

use crate::error::ProviderError;

/// Reads secret values by name. Implementations must never log the values.
pub trait SecretResolver: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
}

/// Reads secrets from process environment variables.
pub struct EnvSecrets;

impl SecretResolver for EnvSecrets {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// Reads secrets from an in-memory map, for tests and embedded use.
#[derive(Clone, Default)]
pub struct MapSecrets(pub BTreeMap<String, String>);

// Never print values: a Debug leak would land in logs and test output.
impl std::fmt::Debug for MapSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapSecrets")
            .field("keys", &self.0.keys().collect::<Vec<_>>())
            .field("values", &"<redacted>")
            .finish()
    }
}

impl SecretResolver for MapSecrets {
    fn get(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}

/// Collects `secrets.NAME` names referenced in a template string. Mirrors the
/// regex `secrets\.([A-Z0-9_]+)`: any ASCII-uppercase, digit, underscore run
/// after `secrets.`.
pub fn scan_secret_names(template: &str, out: &mut BTreeSet<String>) {
    for (start, _) in template.match_indices("secrets.") {
        let rest = template.get(start + "secrets.".len()..).unwrap_or_default();
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        if !name.is_empty() {
            out.insert(name);
        }
    }
}

/// Collects secret names referenced by every string leaf inside a JSON value.
pub fn scan_secret_names_in_value(value: &serde_json::Value, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(s) => scan_secret_names(s, out),
        serde_json::Value::Array(items) => {
            for item in items {
                scan_secret_names_in_value(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (_, v) in map {
                scan_secret_names_in_value(v, out);
            }
        }
        _ => {}
    }
}

/// Resolves every referenced secret up front. Fails with `MissingSecret(name)`.
pub fn resolve_secrets(
    names: &BTreeSet<String>,
    secrets: &dyn SecretResolver,
) -> Result<BTreeMap<String, String>, ProviderError> {
    let mut resolved = BTreeMap::new();
    for name in names {
        match secrets.get(name) {
            Some(value) => {
                resolved.insert(name.clone(), value);
            }
            None => return Err(ProviderError::MissingSecret(name.clone())),
        }
    }
    Ok(resolved)
}

/// Renders a template string with the given context. Undefined behaviour is
/// strict: referencing an unknown variable is a template error.
pub fn render_str(template: &str, ctx: &serde_json::Value) -> Result<String, ProviderError> {
    let value = to_mini(ctx);
    let env = environment();
    env.render_str(template, value)
        .map_err(|e| ProviderError::Template(e.to_string()))
}

/// Renders every string leaf of a JSON value. A leaf that is exactly one
/// `{{ expr }}` block whose expression evaluates to a non-string JSON value
/// (array, object, number, bool) is replaced by that value rather than its
/// string form; all other leaves are rendered as strings.
pub fn render_json(
    template: &serde_json::Value,
    ctx: &serde_json::Value,
) -> Result<serde_json::Value, ProviderError> {
    match template {
        serde_json::Value::String(s) => render_leaf(s, ctx),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(render_json(item, ctx)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, v) in map {
                out.insert(key.clone(), render_json(v, ctx)?);
            }
            Ok(serde_json::Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

fn render_leaf(leaf: &str, ctx: &serde_json::Value) -> Result<serde_json::Value, ProviderError> {
    if let Some(expr) = sole_template_expr(leaf) {
        let rendered = render_str(&format!("{{{{ {expr} | tojson }}}}"), ctx)?;
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&rendered) {
            return Ok(parsed);
        }
        // `null` / undefined render as `null` via tojson but mean "not set";
        // fall through to the plain string render.
        let plain = render_str(leaf, ctx)?;
        return Ok(serde_json::Value::String(plain));
    }
    Ok(serde_json::Value::String(render_str(leaf, ctx)?))
}

/// If `leaf` is exactly one `{{ expr }}` block (ignoring surrounding
/// whitespace), returns `expr`. Otherwise returns `None`.
fn sole_template_expr(leaf: &str) -> Option<String> {
    let trimmed = leaf.trim();
    if !trimmed.starts_with("{{") || !trimmed.ends_with("}}") {
        return None;
    }
    if trimmed.matches("{{").count() != 1 || trimmed.matches("}}").count() != 1 {
        return None;
    }
    let inner = trimmed.get(2..trimmed.len() - 2)?;
    let expr = inner.trim();
    if expr.is_empty() {
        return None;
    }
    Some(expr.to_string())
}

fn environment() -> minijinja::Environment<'static> {
    let mut env = minijinja::Environment::new();
    // Strict undefined turns a missing `{{ secrets.X }}` into an error here,
    // but secrets are resolved up front so this only fires on typos.
    env.set_undefined_behavior(minijinja::UndefinedBehavior::Strict);
    // minijinja prints bools Python-style (True/False); templates here
    // interpolate into JSON-shaped bodies, so print them JSON-style.
    env.set_formatter(|out, state, value| {
        if value.kind() == minijinja::value::ValueKind::Bool {
            let s = minijinja::Value::from(if value.is_true() { "true" } else { "false" });
            return minijinja::escape_formatter(out, state, &s);
        }
        minijinja::escape_formatter(out, state, value)
    });
    env
}

fn to_mini(value: &serde_json::Value) -> minijinja::Value {
    match value {
        // Null renders as an empty string; minijinja would print "none" for
        // its unit value, which would leak into mixed strings.
        serde_json::Value::Null => minijinja::Value::from(""),
        serde_json::Value::Bool(b) => minijinja::Value::from(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                minijinja::Value::from(i)
            } else if let Some(u) = n.as_u64() {
                minijinja::Value::from(u)
            } else if let Some(f) = n.as_f64() {
                minijinja::Value::from(f)
            } else {
                minijinja::Value::from(())
            }
        }
        serde_json::Value::String(s) => minijinja::Value::from(s.clone()),
        serde_json::Value::Array(items) => {
            let converted: Vec<minijinja::Value> = items.iter().map(to_mini).collect();
            minijinja::Value::from(converted.as_slice())
        }
        serde_json::Value::Object(map) => {
            let pairs: Vec<(String, minijinja::Value)> =
                map.iter().map(|(k, v)| (k.clone(), to_mini(v))).collect();
            minijinja::Value::from_pairs(pairs)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{MapSecrets, render_json, render_str, resolve_secrets, scan_secret_names};
    use serde_json::json;
    use std::collections::BTreeSet;

    fn ctx() -> serde_json::Value {
        json!({
            "input": "hello",
            "messages": [{"role": "user", "content": "hello"}],
            "vars": {"name": "world", "count": 3, "items": [1, 2]},
            "secrets": {"KEY": "s3cr3t-value"},
            "trialIndex": 2
        })
    }

    #[test]
    fn renders_input_and_vars() {
        assert_eq!(render_str("{{ input }}", &ctx()).unwrap(), "hello");
        assert_eq!(
            render_str("Hi {{ vars.name }}", &ctx()).unwrap(),
            "Hi world"
        );
        assert_eq!(
            render_str("trial {{ trialIndex }}", &ctx()).unwrap(),
            "trial 2"
        );
    }

    #[test]
    fn renders_secret_and_messages() {
        assert_eq!(
            render_str("{{ secrets.KEY }}", &ctx()).unwrap(),
            "s3cr3t-value"
        );
        assert_eq!(
            render_str(
                "{% for m in messages %}{{ m.role }}:{{ m.content }}{% endfor %}",
                &ctx()
            )
            .unwrap(),
            "user:hello"
        );
    }

    #[test]
    fn json_leaf_passthrough() {
        let out = render_json(
            &json!({"n": "{{ vars.count }}", "list": "{{ vars.items }}", "msg": "say {{ input }}"}),
            &ctx(),
        )
        .unwrap();
        assert_eq!(out["n"], json!(3));
        assert_eq!(out["list"], json!([1, 2]));
        assert_eq!(out["msg"], json!("say hello"));
    }

    #[test]
    fn json_leaf_bool_and_object() {
        let mut c = ctx();
        c["vars"]["flag"] = json!(true);
        c["vars"]["obj"] = json!({"a": 1});
        let out = render_json(&json!({"f": "{{ vars.flag }}", "o": "{{ vars.obj }}"}), &c).unwrap();
        assert_eq!(out["f"], json!(true));
        assert_eq!(out["o"], json!({"a": 1}));
    }

    #[test]
    fn undefined_is_error() {
        assert!(render_str("{{ missing }}", &ctx()).is_err());
    }

    #[test]
    fn scan_finds_names() {
        let mut out = BTreeSet::new();
        scan_secret_names(
            "Bearer {{ secrets.OPENAI_API_KEY }} and {{ secrets.X1 }} secrets.lower",
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert!(out.contains("OPENAI_API_KEY"));
        assert!(out.contains("X1"));
    }

    #[test]
    fn debug_redacts_values() {
        let mut map = std::collections::BTreeMap::new();
        map.insert("KEY".to_string(), "s3cr3t-value".to_string());
        let debug = format!("{:?}", MapSecrets(map));
        assert!(!debug.contains("s3cr3t-value"));
        assert!(debug.contains("KEY"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn null_and_bool_render_json_style() {
        let c = serde_json::json!({
            "nothing": null, "flag": true, "off": false
        });
        assert_eq!(render_str("a{{ nothing }}b", &c).unwrap(), "ab");
        assert_eq!(
            render_str("{{ flag }}/{{ off }}", &c).unwrap(),
            "true/false"
        );
    }

    #[test]
    fn resolve_missing_fails() {
        let mut names = BTreeSet::new();
        names.insert("NOPE".to_string());
        let err = resolve_secrets(&names, &MapSecrets::default()).unwrap_err();
        assert_eq!(err.to_string(), "secret NOPE is not set");
    }
}

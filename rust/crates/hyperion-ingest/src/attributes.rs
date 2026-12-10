//! Reading one field from a span's attributes, then from its resource's.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::value::text_of;

/// The two attribute maps a field may live in. A span attribute wins over a resource attribute,
/// even when the resource has the better-named key: the producer that set it on the span meant it
/// for this span, while the resource describes every span of the process.
pub(crate) struct Mapper<'a> {
    span: &'a BTreeMap<String, Value>,
    resource: &'a BTreeMap<String, Value>,
}

impl<'a> Mapper<'a> {
    pub(crate) fn new(
        span: &'a BTreeMap<String, Value>,
        resource: &'a BTreeMap<String, Value>,
    ) -> Self {
        Self { span, resource }
    }

    /// The value of the first listed key that is present, span attributes first.
    pub(crate) fn value(&self, keys: &[&str]) -> Option<&Value> {
        keys.iter()
            .find_map(|key| self.span.get(*key))
            .or_else(|| keys.iter().find_map(|key| self.resource.get(*key)))
    }

    /// The first listed key, as text.
    pub(crate) fn string(&self, keys: &[&str]) -> Option<String> {
        self.value(keys).and_then(text_of)
    }

    /// The first listed key, as an integer. Producers send token counts as numbers, but old
    /// exporters sent them as strings, and a double still means the same count, so all parse.
    pub(crate) fn integer(&self, keys: &[&str]) -> Option<i64> {
        match self.value(keys)? {
            Value::Number(number) => number
                .as_i64()
                .or_else(|| number.as_u64().and_then(|n| i64::try_from(n).ok()))
                .or_else(|| number.as_f64().map(|n| n as i64)),
            Value::String(text) => text.trim().parse().ok(),
            Value::Bool(flag) => Some(i64::from(*flag)),
            _ => None,
        }
    }

    /// The first listed key, as text.
    pub(crate) fn text(&self, keys: &[&str]) -> Option<String> {
        self.value(keys).and_then(text_of)
    }

    /// The highest-numbered span attribute named `<prefix><n><suffix>`, as text. OpenLLMetry
    /// sends a prompt as `gen_ai.prompt.0.content`, `gen_ai.prompt.1.content`, and so on, with the
    /// last index holding the turn that was just sent.
    pub(crate) fn indexed_text(&self, prefix: &str, suffix: &str) -> Option<String> {
        let mut best: Option<(u64, &Value)> = None;
        for (key, value) in self.span {
            let Some(rest) = key.strip_prefix(prefix) else {
                continue;
            };
            let Some(index) = rest.strip_suffix(suffix) else {
                continue;
            };
            let Ok(index) = index.parse::<u64>() else {
                continue;
            };
            if best.is_none_or(|(current, _)| index >= current) {
                best = Some((index, value));
            }
        }
        best.and_then(|(_, value)| text_of(value))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use serde_json::json;

    fn map(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect()
    }

    #[test]
    fn a_span_attribute_is_found() {
        let span = map(&[("model", json!("gpt-4o"))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.string(&["model"]).as_deref(), Some("gpt-4o"));
    }

    #[test]
    fn a_resource_attribute_is_the_fallback() {
        let span = BTreeMap::new();
        let resource = map(&[("deployment.environment", json!("staging"))]);
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(
            mapper.string(&["deployment.environment"]).as_deref(),
            Some("staging")
        );
    }

    #[test]
    fn a_span_attribute_beats_a_resource_attribute() {
        let span = map(&[("gen_ai.system", json!("span"))]);
        let resource = map(&[("gen_ai.provider.name", json!("resource"))]);
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(
            mapper
                .string(&["gen_ai.provider.name", "gen_ai.system"])
                .as_deref(),
            Some("span")
        );
    }

    #[test]
    fn keys_are_tried_in_order() {
        let span = map(&[("b", json!("second")), ("a", json!("first"))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.string(&["a", "b"]).as_deref(), Some("first"));
    }

    #[test]
    fn integers_parse_from_numbers_and_strings() {
        let span = map(&[("n", json!(7)), ("s", json!("8"))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.integer(&["n"]), Some(7));
        assert_eq!(mapper.integer(&["s"]), Some(8));
        assert_eq!(mapper.integer(&["missing"]), None);
    }

    #[test]
    fn an_integer_sent_as_a_double_keeps_its_value() {
        let span = map(&[("d", json!(37.0))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.integer(&["d"]), Some(37));
    }
}

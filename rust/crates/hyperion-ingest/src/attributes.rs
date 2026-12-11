//! Reading one field from a span's attributes, then from its resource's.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::text::role_name_matches;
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

    /// The first listed key, as a non-negative integer. Producers send token counts as numbers,
    /// and old exporters sent them as strings; both parse. A double must be a finite whole number,
    /// and a boolean is never a count: a flag that looks like `true` once reached the database as
    /// one token.
    pub(crate) fn integer(&self, keys: &[&str]) -> Option<i64> {
        let number = match self.value(keys)? {
            Value::Number(number) => {
                if let Some(value) = number.as_i64() {
                    value
                } else if let Some(value) = number.as_u64() {
                    i64::try_from(value).ok()?
                } else {
                    let value = number.as_f64()?;
                    if !value.is_finite() || value.fract() != 0.0 {
                        return None;
                    }
                    if !(i64::MIN as f64..=i64::MAX as f64).contains(&value) {
                        return None;
                    }
                    value as i64
                }
            }
            Value::String(text) => text.trim().parse().ok()?,
            _ => return None,
        };
        (number >= 0).then_some(number)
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

    /// The text of the highest-numbered OpenInference message for `role`, from
    /// `llm.input_messages.<n>.message.role` and its `.message.content` or
    /// `.message.contents.<part>.message_content.text`.
    ///
    /// OpenInference sends one attribute per field rather than one document, so the message
    /// cannot be read as JSON; the last matching role is the turn the producer just sent.
    pub(crate) fn indexed_message(&self, prefix: &str, role: &str) -> Option<String> {
        let mut roles: Vec<u64> = Vec::new();
        for (key, value) in self.span {
            let Some(rest) = key.strip_prefix(prefix) else {
                continue;
            };
            let Some(index) = rest.strip_suffix(".message.role") else {
                continue;
            };
            let Ok(index) = index.parse::<u64>() else {
                continue;
            };
            if let Some(written) = value.as_str()
                && role_name_matches(written, role)
            {
                roles.push(index);
            }
        }
        roles.sort_unstable_by(|left, right| right.cmp(left));
        roles.into_iter().find_map(|index| {
            let content_key = format!("{prefix}{index}.message.content");
            if let Some(text) = self.span.get(&content_key).and_then(text_of)
                && !text.trim().is_empty()
            {
                return Some(text);
            }
            self.message_contents(prefix, index)
        })
    }

    /// Joins every text part of `<prefix><n>.message.contents.*.message_content.text`, in part
    /// order. A part without text (a tool call, an image) contributes nothing.
    fn message_contents(&self, prefix: &str, index: u64) -> Option<String> {
        let stem = format!("{prefix}{index}.message.contents.");
        let mut parts: Vec<(u64, &Value)> = Vec::new();
        for (key, value) in self.span {
            let Some(rest) = key.strip_prefix(stem.as_str()) else {
                continue;
            };
            let Some(part) = rest.strip_suffix(".message_content.text") else {
                continue;
            };
            let Ok(part) = part.parse::<u64>() else {
                continue;
            };
            parts.push((part, value));
        }
        parts.sort_unstable_by_key(|(part, _)| *part);
        let texts: Vec<String> = parts
            .into_iter()
            .filter_map(|(_, value)| text_of(value))
            .filter(|text| !text.trim().is_empty())
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n"))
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
    fn an_integer_sent_as_a_whole_double_keeps_its_value() {
        let span = map(&[("d", json!(37.0))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.integer(&["d"]), Some(37));
    }

    #[test]
    fn a_negative_or_fractional_value_is_absent() {
        let span = map(&[
            ("negative", json!(-5)),
            ("fraction", json!(7.5)),
            ("negative-string", json!("-2")),
        ]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.integer(&["negative"]), None);
        assert_eq!(mapper.integer(&["fraction"]), None);
        assert_eq!(mapper.integer(&["negative-string"]), None);
    }

    #[test]
    fn a_boolean_is_not_a_count() {
        let span = map(&[("flag", json!(true))]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(mapper.integer(&["flag"]), None);
    }

    #[test]
    fn the_last_indexed_message_for_a_role_wins() {
        let span = map(&[
            ("llm.input_messages.0.message.role", json!("user")),
            ("llm.input_messages.0.message.content", json!("first")),
            ("llm.input_messages.1.message.role", json!("assistant")),
            ("llm.input_messages.2.message.role", json!("user")),
            ("llm.input_messages.2.message.content", json!("second")),
        ]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(
            mapper
                .indexed_message("llm.input_messages.", "user")
                .as_deref(),
            Some("second")
        );
        assert_eq!(
            mapper.indexed_message("llm.input_messages.", "assistant"),
            None
        );
    }

    #[test]
    fn indexed_message_parts_are_joined_when_there_is_no_content() {
        let span = map(&[
            ("llm.output_messages.0.message.role", json!("assistant")),
            (
                "llm.output_messages.0.message.contents.0.message_content.text",
                json!("one"),
            ),
            (
                "llm.output_messages.0.message.contents.1.message_content.text",
                json!("two"),
            ),
        ]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(
            mapper
                .indexed_message("llm.output_messages.", "assistant")
                .as_deref(),
            Some("one\ntwo")
        );
    }

    #[test]
    fn an_empty_tool_call_message_falls_back_to_the_previous_one_with_text() {
        let span = map(&[
            ("llm.output_messages.0.message.role", json!("assistant")),
            ("llm.output_messages.0.message.content", json!("earlier")),
            ("llm.output_messages.1.message.role", json!("assistant")),
            (
                "llm.output_messages.1.message.contents.0.message_content.type",
                json!("tool_call"),
            ),
        ]);
        let resource = BTreeMap::new();
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(
            mapper
                .indexed_message("llm.output_messages.", "assistant")
                .as_deref(),
            Some("earlier")
        );
    }
}

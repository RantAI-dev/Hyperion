//! OTLP attribute values as JSON, which is what the `attributes` and `events` columns hold.

use std::collections::BTreeMap;

use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
use serde_json::{Map, Number, Value};

use crate::truncate::truncate;

/// The deepest nesting this crate renders. A hostile body can build a linked list of arrays far
/// deeper than the stack allows, so anything at this depth becomes [`DEPTH_MARKER`] instead.
pub(crate) const MAX_DEPTH: usize = 64;

/// What replaces a value below [`MAX_DEPTH`].
pub(crate) const DEPTH_MARKER: &str = "[truncated: depth]";

/// Flattens OTLP attributes into one map. A duplicated key keeps the last value, since the
/// protocol leaves duplicates undefined and the last is the most recently written.
#[must_use]
pub(crate) fn attributes_map(attributes: &[KeyValue]) -> BTreeMap<String, Value> {
    attributes_map_at(attributes, 0)
}

fn attributes_map_at(attributes: &[KeyValue], depth: usize) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    for item in attributes {
        let value = item
            .value
            .as_ref()
            .map(|value| to_json(value, depth))
            .unwrap_or(Value::Null);
        map.insert(item.key.clone(), value);
    }
    map
}

/// One OTLP value as JSON. A double that is not a finite number becomes `null`, because JSON has
/// no NaN or infinity and refusing the whole span would lose the rest of its data. A value at
/// `depth` >= [`MAX_DEPTH`] becomes [`DEPTH_MARKER`] without recursing further.
#[must_use]
pub(crate) fn to_json(value: &AnyValue, depth: usize) -> Value {
    if depth >= MAX_DEPTH {
        return Value::String(DEPTH_MARKER.to_owned());
    }
    match &value.value {
        None | Some(any_value::Value::StringValueStrindex(_)) => Value::Null,
        Some(any_value::Value::StringValue(text)) => Value::String(text.clone()),
        Some(any_value::Value::BoolValue(flag)) => Value::Bool(*flag),
        Some(any_value::Value::IntValue(number)) => Value::Number(Number::from(*number)),
        Some(any_value::Value::DoubleValue(number)) => {
            Number::from_f64(*number).map_or(Value::Null, Value::Number)
        }
        Some(any_value::Value::ArrayValue(array)) => Value::Array(
            array
                .values
                .iter()
                .map(|item| to_json(item, depth + 1))
                .collect(),
        ),
        Some(any_value::Value::KvlistValue(list)) => {
            let map: Map<String, Value> = attributes_map_at(&list.values, depth + 1)
                .into_iter()
                .collect();
            Value::Object(map)
        }
        Some(any_value::Value::BytesValue(bytes)) => Value::String(hex::encode(bytes)),
    }
}

/// A value as text. A string is itself; anything else is its compact JSON, so a caller that asked
/// for text gets a faithful rendering instead of a dropped attribute.
#[must_use]
pub(crate) fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => serde_json::to_string(other).ok(),
    }
}

/// Cuts every string inside `value`, at any depth, to `max_bytes`. One long document must not
/// make the whole row huge, wherever in a nested attribute it sits. A value nested deeper than
/// [`MAX_DEPTH`] is replaced by [`DEPTH_MARKER`], so a hostile chain of arrays cannot overflow the
/// stack.
pub(crate) fn truncate_strings(value: &mut Value, max_bytes: usize) {
    truncate_strings_at(value, max_bytes, 0);
}

fn truncate_strings_at(value: &mut Value, max_bytes: usize, depth: usize) {
    if depth >= MAX_DEPTH {
        *value = Value::String(DEPTH_MARKER.to_owned());
        return;
    }
    match value {
        Value::String(text) if text.len() > max_bytes => *text = truncate(text, max_bytes),
        Value::Array(items) => {
            for item in items {
                truncate_strings_at(item, max_bytes, depth + 1);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                truncate_strings_at(item, max_bytes, depth + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests")]

    use super::*;
    use serde_json::json;

    fn value(inner: any_value::Value) -> AnyValue {
        AnyValue { value: Some(inner) }
    }

    #[test]
    fn a_string_stays_a_string() {
        let json = to_json(&value(any_value::Value::StringValue("hello".into())), 0);
        assert_eq!(json, json!("hello"));
    }

    #[test]
    fn numbers_and_booleans_keep_their_type() {
        assert_eq!(
            to_json(&value(any_value::Value::IntValue(42)), 0),
            json!(42)
        );
        assert_eq!(
            to_json(&value(any_value::Value::DoubleValue(1.5)), 0),
            json!(1.5)
        );
        assert_eq!(
            to_json(&value(any_value::Value::BoolValue(true)), 0),
            json!(true)
        );
    }

    #[test]
    fn a_non_finite_double_becomes_null() {
        assert_eq!(
            to_json(&value(any_value::Value::DoubleValue(f64::NAN)), 0),
            Value::Null
        );
    }

    #[test]
    fn bytes_become_hex() {
        let json = to_json(&value(any_value::Value::BytesValue(vec![0x0a, 0xff])), 0);
        assert_eq!(json, json!("0aff"));
    }

    #[test]
    fn arrays_and_key_values_nest() {
        let array =
            any_value::Value::ArrayValue(opentelemetry_proto::tonic::common::v1::ArrayValue {
                values: vec![value(any_value::Value::IntValue(1))],
            });
        assert_eq!(to_json(&value(array), 0), json!([1]));

        let list =
            any_value::Value::KvlistValue(opentelemetry_proto::tonic::common::v1::KeyValueList {
                values: vec![KeyValue {
                    key: "inner".into(),
                    value: Some(value(any_value::Value::StringValue("x".into()))),
                    key_strindex: 0,
                }],
            });
        assert_eq!(to_json(&value(list), 0), json!({"inner": "x"}));
    }

    #[test]
    fn an_unset_value_is_null() {
        assert_eq!(to_json(&AnyValue { value: None }, 0), Value::Null);
    }

    #[test]
    fn duplicate_keys_keep_the_last() {
        let attributes = vec![
            KeyValue {
                key: "k".into(),
                value: Some(value(any_value::Value::StringValue("first".into()))),
                key_strindex: 0,
            },
            KeyValue {
                key: "k".into(),
                value: Some(value(any_value::Value::StringValue("last".into()))),
                key_strindex: 0,
            },
        ];
        assert_eq!(attributes_map(&attributes).get("k"), Some(&json!("last")));
    }

    #[test]
    fn truncation_reaches_nested_strings() {
        let mut attribute = json!({"outer": ["short", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]});
        truncate_strings(&mut attribute, 15);
        assert_eq!(attribute, json!({"outer": ["short", "a…[truncated]"]}));
    }

    #[test]
    fn a_value_nested_a_hundred_thousand_deep_does_not_overflow_the_stack() {
        let mut value = value(any_value::Value::StringValue("leaf".into()));
        for _ in 0..100_000 {
            value = AnyValue {
                value: Some(any_value::Value::ArrayValue(
                    opentelemetry_proto::tonic::common::v1::ArrayValue {
                        values: vec![value],
                    },
                )),
            };
        }

        let json = to_json(&value, 0);
        // The input's recursive Drop would overflow the test's stack; the leak is the point.
        std::mem::forget(value);

        let mut current = &json;
        for _ in 0..MAX_DEPTH {
            current = current.get(0).expect("one array level");
        }
        assert_eq!(current, &json!(DEPTH_MARKER));
    }

    #[test]
    fn truncation_replaces_a_value_nested_past_the_cap() {
        let mut nested = json!("leaf");
        for _ in 0..(MAX_DEPTH + 10) {
            nested = json!([nested]);
        }
        truncate_strings(&mut nested, 1);

        let mut current = &nested;
        for _ in 0..MAX_DEPTH {
            current = current.get(0).expect("one array level");
        }
        assert_eq!(current, &json!(DEPTH_MARKER));
    }
}

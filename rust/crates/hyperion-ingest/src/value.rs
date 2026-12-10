//! OTLP attribute values as JSON, which is what the `attributes` and `events` columns hold.

use std::collections::BTreeMap;

use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
use serde_json::{Map, Number, Value};

use crate::truncate::truncate;

/// Flattens OTLP attributes into one map. A duplicated key keeps the last value, since the
/// protocol leaves duplicates undefined and the last is the most recently written.
#[must_use]
pub(crate) fn attributes_map(attributes: &[KeyValue]) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    for item in attributes {
        let value = item.value.as_ref().map(to_json).unwrap_or(Value::Null);
        map.insert(item.key.clone(), value);
    }
    map
}

/// One OTLP value as JSON. A double that is not a finite number becomes `null`, because JSON has
/// no NaN or infinity and refusing the whole span would lose the rest of its data.
#[must_use]
pub(crate) fn to_json(value: &AnyValue) -> Value {
    match &value.value {
        None | Some(any_value::Value::StringValueStrindex(_)) => Value::Null,
        Some(any_value::Value::StringValue(text)) => Value::String(text.clone()),
        Some(any_value::Value::BoolValue(flag)) => Value::Bool(*flag),
        Some(any_value::Value::IntValue(number)) => Value::Number(Number::from(*number)),
        Some(any_value::Value::DoubleValue(number)) => {
            Number::from_f64(*number).map_or(Value::Null, Value::Number)
        }
        Some(any_value::Value::ArrayValue(array)) => {
            Value::Array(array.values.iter().map(to_json).collect())
        }
        Some(any_value::Value::KvlistValue(list)) => {
            let map: Map<String, Value> = attributes_map(&list.values).into_iter().collect();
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
/// make the whole row huge, wherever in a nested attribute it sits.
pub(crate) fn truncate_strings(value: &mut Value, max_bytes: usize) {
    match value {
        Value::String(text) if text.len() > max_bytes => *text = truncate(text, max_bytes),
        Value::Array(items) => {
            for item in items {
                truncate_strings(item, max_bytes);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                truncate_strings(item, max_bytes);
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
        let json = to_json(&value(any_value::Value::StringValue("hello".into())));
        assert_eq!(json, json!("hello"));
    }

    #[test]
    fn numbers_and_booleans_keep_their_type() {
        assert_eq!(to_json(&value(any_value::Value::IntValue(42))), json!(42));
        assert_eq!(
            to_json(&value(any_value::Value::DoubleValue(1.5))),
            json!(1.5)
        );
        assert_eq!(
            to_json(&value(any_value::Value::BoolValue(true))),
            json!(true)
        );
    }

    #[test]
    fn a_non_finite_double_becomes_null() {
        assert_eq!(
            to_json(&value(any_value::Value::DoubleValue(f64::NAN))),
            Value::Null
        );
    }

    #[test]
    fn bytes_become_hex() {
        let json = to_json(&value(any_value::Value::BytesValue(vec![0x0a, 0xff])));
        assert_eq!(json, json!("0aff"));
    }

    #[test]
    fn arrays_and_key_values_nest() {
        let array =
            any_value::Value::ArrayValue(opentelemetry_proto::tonic::common::v1::ArrayValue {
                values: vec![value(any_value::Value::IntValue(1))],
            });
        assert_eq!(to_json(&value(array)), json!([1]));

        let list =
            any_value::Value::KvlistValue(opentelemetry_proto::tonic::common::v1::KeyValueList {
                values: vec![KeyValue {
                    key: "inner".into(),
                    value: Some(value(any_value::Value::StringValue("x".into()))),
                    key_strindex: 0,
                }],
            });
        assert_eq!(to_json(&value(list)), json!({"inner": "x"}));
    }

    #[test]
    fn an_unset_value_is_null() {
        assert_eq!(to_json(&AnyValue { value: None }), Value::Null);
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
}

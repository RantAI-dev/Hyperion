//! Pulling readable prompt and completion text out of the shapes instrumentations use.
//!
//! Every producer sends messages its own way: a JSON string, an array of `{role, content}`, the
//! newer `{role, parts: [{type, content}]}`, or a plain string. The column holds one text for the
//! span, so this module picks the message a person would look for (the last user turn for input,
//! the last assistant turn for output) and renders its text parts.

use opentelemetry_proto::tonic::trace::v1::span::Event;
use serde_json::Value;

use crate::value::{DEPTH_MARKER, MAX_DEPTH, attributes_map, text_of};

/// The text of the last message a role wrote, from a value that is a messages array, a
/// `{ "messages": [...] }` document, one message object, a JSON string of any of those, or plain
/// text.
#[must_use]
pub(crate) fn message_text(raw: &Value, role: &str) -> Option<String> {
    let owned;
    let value = match raw {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(parsed) => {
                owned = parsed;
                &owned
            }
            Err(_) => return Some(text.clone()),
        },
        other => other,
    };
    messages_text(value, role, 0)
}

/// The text of the last event named `gen_ai.user.message` (OpenTelemetry's older events), or of
/// the prompt event OpenLLMetry sent. The event's `content` attribute holds the text.
#[must_use]
pub(crate) fn user_event_text(events: &[Event]) -> Option<String> {
    let event = events.iter().rev().find(|event| {
        event.name == "gen_ai.user.message" || event.name == "gen_ai.content.prompt"
    })?;
    let attributes = attributes_map(&event.attributes);
    attributes
        .get("content")
        .or_else(|| attributes.get("gen_ai.prompt"))
        .and_then(text_of)
}

/// The text of the last event named `gen_ai.choice`. Its `message` attribute is a JSON message in
/// the older convention; `content` is the plain form.
#[must_use]
pub(crate) fn choice_event_text(events: &[Event]) -> Option<String> {
    let event = events
        .iter()
        .rev()
        .find(|event| event.name == "gen_ai.choice")?;
    let attributes = attributes_map(&event.attributes);
    attributes
        .get("message")
        .and_then(|message| message_text(message, "assistant"))
        .or_else(|| attributes.get("content").and_then(text_of))
}

fn messages_text(value: &Value, role: &str, depth: usize) -> Option<String> {
    if depth >= MAX_DEPTH {
        return Some(DEPTH_MARKER.to_owned());
    }
    if let Value::Array(messages) = value {
        return best_message(messages, role, depth + 1);
    }
    if let Value::Object(map) = value {
        if !has_message_shape(map)
            && let Some(messages) = map.get("messages").and_then(Value::as_array)
        {
            return best_message(messages, role, depth + 1);
        }
        return message_content(value, depth + 1);
    }
    text_of(value)
}

fn has_message_shape(map: &serde_json::Map<String, Value>) -> bool {
    map.contains_key("role") || map.contains_key("content") || map.contains_key("parts")
}

fn best_message(messages: &[Value], role: &str, depth: usize) -> Option<String> {
    messages
        .iter()
        .rev()
        .find(|message| role_matches(message, role))
        .or_else(|| messages.last())
        .and_then(|message| message_content(message, depth))
}

fn role_matches(message: &Value, role: &str) -> bool {
    let Some(written) = message.get("role").and_then(Value::as_str) else {
        return false;
    };
    role_name_matches(written, role)
}

/// Whether a written role means `role`. Google's `model` and a few producers' `human` are the
/// assistant and user turns under another name.
pub(crate) fn role_name_matches(written: &str, role: &str) -> bool {
    let written = written.to_ascii_lowercase();
    written == role
        || (role == "assistant" && written == "model")
        || (role == "user" && written == "human")
}

fn message_content(message: &Value, depth: usize) -> Option<String> {
    if depth >= MAX_DEPTH {
        return Some(DEPTH_MARKER.to_owned());
    }
    if let Value::String(text) = message {
        return Some(text.clone());
    }
    if !message.is_object() {
        return text_of(message);
    }
    if let Some(parts) = message.get("parts").and_then(Value::as_array) {
        return join_parts(parts, depth + 1);
    }
    match message.get("content") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Array(parts)) => join_parts(parts, depth + 1),
        Some(other) => message_content(other, depth + 1),
        None => message
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

fn join_parts(parts: &[Value], depth: usize) -> Option<String> {
    let texts: Vec<String> = parts
        .iter()
        .filter_map(|part| part_text(part, depth))
        .collect();
    if texts.is_empty() {
        None
    } else {
        Some(texts.join("\n"))
    }
}

fn part_text(part: &Value, depth: usize) -> Option<String> {
    match part {
        Value::String(text) => Some(text.clone()),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                return Some(text.to_owned());
            }
            match map.get("content") {
                Some(Value::String(text)) => Some(text.clone()),
                Some(other) => message_content(other, depth + 1),
                None => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
    use serde_json::json;

    fn event(name: &str, pairs: &[(&str, &str)]) -> Event {
        Event {
            time_unix_nano: 0,
            name: name.to_owned(),
            attributes: pairs
                .iter()
                .map(|(key, text)| KeyValue {
                    key: (*key).to_owned(),
                    value: Some(AnyValue {
                        value: Some(any_value::Value::StringValue((*text).to_owned())),
                    }),
                    key_strindex: 0,
                })
                .collect(),
            dropped_attributes_count: 0,
        }
    }

    #[test]
    fn the_last_user_message_is_rendered() {
        let raw = json!([
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "First"},
            {"role": "user", "content": "Second"}
        ]);
        assert_eq!(message_text(&raw, "user").as_deref(), Some("Second"));
    }

    #[test]
    fn parts_are_joined() {
        let raw = json!([{"role": "user", "parts": [
            {"type": "text", "content": "one"},
            {"type": "text", "text": "two"}
        ]}]);
        assert_eq!(message_text(&raw, "user").as_deref(), Some("one\ntwo"));
    }

    #[test]
    fn model_is_assistant() {
        let raw = json!([{"role": "user", "content": "hi"}, {"role": "model", "content": "hello"}]);
        assert_eq!(message_text(&raw, "assistant").as_deref(), Some("hello"));
    }

    #[test]
    fn a_json_string_is_parsed() {
        let raw = json!(r#"[{"role": "user", "content": "wrapped"}]"#);
        assert_eq!(message_text(&raw, "user").as_deref(), Some("wrapped"));
    }

    #[test]
    fn a_plain_string_is_its_own_text() {
        let raw = json!("not json at all");
        assert_eq!(
            message_text(&raw, "user").as_deref(),
            Some("not json at all")
        );
    }

    #[test]
    fn one_message_object_is_accepted() {
        let raw = json!({"role": "assistant", "content": "single"});
        assert_eq!(message_text(&raw, "assistant").as_deref(), Some("single"));
    }

    #[test]
    fn a_messages_document_is_accepted() {
        let raw = json!({"messages": [{"role": "user", "content": "doc"}]});
        assert_eq!(message_text(&raw, "user").as_deref(), Some("doc"));
    }

    #[test]
    fn without_the_role_the_last_message_is_used() {
        let raw = json!([{"role": "system", "content": "only"}]);
        assert_eq!(message_text(&raw, "user").as_deref(), Some("only"));
    }

    #[test]
    fn an_empty_array_has_no_text() {
        assert_eq!(message_text(&json!([]), "user"), None);
    }

    #[test]
    fn user_events_supply_prompt_text() {
        let events = vec![event("gen_ai.user.message", &[("content", "from event")])];
        assert_eq!(user_event_text(&events).as_deref(), Some("from event"));
    }

    #[test]
    fn choice_events_supply_completion_text() {
        let events = vec![event(
            "gen_ai.choice",
            &[("message", r#"{"role":"assistant","content":"chosen"}"#)],
        )];
        assert_eq!(choice_event_text(&events).as_deref(), Some("chosen"));
    }

    #[test]
    fn unrelated_events_are_ignored() {
        let events = vec![event("other", &[("content", "no")])];
        assert_eq!(user_event_text(&events), None);
        assert_eq!(choice_event_text(&events), None);
    }
}

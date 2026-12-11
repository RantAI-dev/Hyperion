//! Redaction of personal data before a trace-shaped row is written.
//!
//! Projects store `settings.redaction.kinds`; `hyperion_core::redact_pii` turns each match into a
//! `[REDACTED:<kind>]` marker. An empty or missing list means the project asked for no redaction.

use hyperion_core::{PII_KINDS, redact_pii};
use hyperion_db::models::project::Project;
use hyperion_ingest::{Batch, SpanRow, TraceDelta};
use serde_json::Value;

use crate::resources::common::Validation;

/// Checks each configured kind at its index under `prefix` and returns the known names in their
/// configured order, without repeats; `None` is a value that is not a string. The guard policy
/// validator and a project's `settings.redaction.kinds` share this one rule, so a name one accepts
/// the other accepts, and neither stores a kind that would redact nothing.
pub fn checked_kinds<'a>(
    check: &mut Validation,
    prefix: &str,
    kinds: impl IntoIterator<Item = (usize, Option<&'a str>)>,
) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for (index, kind) in kinds {
        let Some(kind) = kind else {
            check.push(&format!("{prefix}/{index}"), "Use a redaction kind name.");
            continue;
        };
        if !PII_KINDS.contains(&kind) {
            check.push(
                &format!("{prefix}/{index}"),
                &format!("Use one of: {}.", PII_KINDS.join(", ")),
            );
        } else if !kept.iter().any(|seen| seen == kind) {
            kept.push(kind.to_owned());
        }
    }
    kept
}

/// The redaction kinds a project's settings name, in their configured order.
#[must_use]
pub fn kinds_from(project: &Project) -> Vec<String> {
    project
        .settings
        .get("redaction")
        .and_then(|redaction| redaction.get("kinds"))
        .and_then(Value::as_array)
        .map(|kinds| {
            kinds
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Applies the project's kinds to everything in `batch` before it reaches a table.
pub fn apply(batch: &mut Batch, kinds: &[String]) {
    if kinds.is_empty() {
        return;
    }
    for span in &mut batch.spans {
        redact_span(span, kinds);
    }
    for trace in &mut batch.traces {
        redact_trace(trace, kinds);
    }
}

fn redact_span(span: &mut SpanRow, kinds: &[String]) {
    redact_option(&mut span.input, kinds);
    redact_option(&mut span.output, kinds);
    redact_option(&mut span.status_message, kinds);
    redact_json(&mut span.attributes, kinds);
    redact_event_attributes(&mut span.events, kinds);
}

fn redact_trace(trace: &mut TraceDelta, kinds: &[String]) {
    redact_option(&mut trace.input, kinds);
    redact_option(&mut trace.output, kinds);
}

/// Redacts a user-supplied comment (feedback) before it is stored.
#[must_use]
pub fn redact_comment(comment: Option<String>, kinds: &[String]) -> Option<String> {
    comment.map(|text| redact_text(text, kinds))
}

#[must_use]
pub fn redact_text(text: String, kinds: &[String]) -> String {
    if kinds.is_empty() {
        text
    } else {
        redact_pii(&text, kinds)
    }
}

fn redact_option(value: &mut Option<String>, kinds: &[String]) {
    if let Some(text) = value
        && !text.is_empty()
    {
        *text = redact_pii(text, kinds);
    }
}

/// Every string in a JSON value, recursively: attribute maps can nest objects and arrays.
fn redact_json(value: &mut Value, kinds: &[String]) {
    match value {
        Value::String(text) => *text = redact_pii(text, kinds),
        Value::Array(items) => {
            for item in items {
                redact_json(item, kinds);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                redact_json(item, kinds);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Span events are `[{ name, time, attributes }]`; only their attributes are user text here.
fn redact_event_attributes(events: &mut Value, kinds: &[String]) {
    let Some(items) = events.as_array_mut() else {
        return;
    };
    for event in items {
        if let Some(attributes) = event.get_mut("attributes") {
            redact_json(attributes, kinds);
        }
    }
}

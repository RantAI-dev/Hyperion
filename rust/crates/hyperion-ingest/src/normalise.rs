//! Validation and mapping of one request into rows and trace deltas.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::trace::v1::{ResourceSpans, Span, Status, span, status};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::attributes::Mapper;
use crate::cost::CostFn;
use crate::error::RejectReason;
use crate::limits::Limits;
use crate::mapping;
use crate::model::{Batch, Rejection, SpanKind, SpanRow, SpanStatus, TraceDelta};
use crate::time::{format, from_unix_nanos};
use crate::totals::{Totals, totals_for};
use crate::truncate::truncate;
use crate::value::{attributes_map, truncate_strings};

/// The attribute key that reports how many span attributes a limit dropped.
const DROPPED_ATTRIBUTES: &str = "hyperion.dropped_attributes";

/// One accepted span, with the parts of it only a [`TraceDelta`] needs.
struct ParsedSpan {
    row: SpanRow,
    session_id: Option<String>,
    external_user_id: Option<String>,
    target_key: Option<String>,
    target_version: Option<i32>,
    environment: Option<String>,
    tags: Vec<String>,
    run_id: Option<Uuid>,
    has_error: bool,
}

/// Validates every span in `request`, maps the accepted ones, and folds them into one delta per
/// trace. A span that fails validation is dropped and reported in `rejected`; the rest of the
/// request is kept, because one broken span in a batch must not lose the others.
#[must_use]
pub fn normalise(request: &ExportTraceServiceRequest, limits: &Limits, cost: &dyn CostFn) -> Batch {
    let mut accepted: Vec<ParsedSpan> = Vec::new();
    let mut rejected: Vec<Rejection> = Vec::new();
    let mut seen = 0usize;
    let mut seen_ids: BTreeSet<(String, String)> = BTreeSet::new();

    for resource_spans in &request.resource_spans {
        let resource = resource_attributes(resource_spans, limits.max_key_bytes);
        for scope_spans in &resource_spans.scope_spans {
            for span in &scope_spans.spans {
                seen += 1;
                if seen > limits.max_spans {
                    rejected.push(rejection(span, RejectReason::TooManySpans));
                    continue;
                }
                // Duplicates are judged among valid spans only: an invalid first copy must not
                // cost a valid second copy its place.
                match parsed_span(span, &resource, limits, cost) {
                    Ok(parsed) => {
                        let key = (parsed.row.trace_id.clone(), parsed.row.span_id.clone());
                        if seen_ids.insert(key) {
                            accepted.push(parsed);
                        } else {
                            rejected.push(rejection(span, RejectReason::Duplicate));
                        }
                    }
                    Err(reason) => rejected.push(rejection(span, reason)),
                }
            }
        }
    }

    let traces = trace_deltas(&accepted);
    let spans = accepted.into_iter().map(|parsed| parsed.row).collect();
    Batch {
        spans,
        traces,
        rejected,
    }
}

fn resource_attributes(
    resource_spans: &ResourceSpans,
    max_key_bytes: usize,
) -> BTreeMap<String, Value> {
    let mut attributes = resource_spans
        .resource
        .as_ref()
        .map(|resource| attributes_map(&resource.attributes))
        .unwrap_or_default();
    attributes.retain(|key, _| key.len() <= max_key_bytes);
    attributes
}

fn rejection(span: &Span, reason: RejectReason) -> Rejection {
    Rejection {
        trace_id: hex_id(&span.trace_id),
        span_id: hex_id(&span.span_id),
        reason,
    }
}

fn hex_id(bytes: &[u8]) -> Option<String> {
    (!bytes.is_empty()).then(|| hex::encode(bytes))
}

/// An id is valid when it has the protocol's length and is not all zeroes, which W3C reserves for
/// "no id".
fn valid_id(bytes: &[u8], length: usize) -> bool {
    bytes.len() == length && bytes.iter().any(|byte| *byte != 0)
}

fn parsed_span(
    span: &Span,
    resource: &BTreeMap<String, Value>,
    limits: &Limits,
    cost: &dyn CostFn,
) -> Result<ParsedSpan, RejectReason> {
    if !valid_id(&span.trace_id, 16) {
        return Err(RejectReason::InvalidTraceId);
    }
    if !valid_id(&span.span_id, 8) {
        return Err(RejectReason::InvalidSpanId);
    }
    // OTLP says zero means "unset", so a zero is not 1970 and has no place in a time column.
    if span.start_time_unix_nano == 0 || span.end_time_unix_nano == 0 {
        return Err(RejectReason::MissingTimestamp);
    }
    let started_at = from_unix_nanos(span.start_time_unix_nano).ok_or(RejectReason::InvalidTime)?;
    let ended_at = from_unix_nanos(span.end_time_unix_nano).ok_or(RejectReason::InvalidTime)?;
    if ended_at < started_at {
        return Err(RejectReason::EndBeforeStart);
    }

    if !span.parent_span_id.is_empty() && !valid_id(&span.parent_span_id, 8) {
        return Err(RejectReason::InvalidParentSpanId);
    }

    let mut span_attributes = attributes_map(&span.attributes);
    let mut dropped_attributes = 0usize;
    span_attributes.retain(|key, _| {
        let keep = key.len() <= limits.max_key_bytes;
        if !keep {
            dropped_attributes += 1;
        }
        keep
    });
    // Columns read every attribute; the per-span cap applies only to what is stored as JSON, so
    // a flood of custom keys cannot evict the model, token or cost keys.
    let mapper =
        Mapper::with_max_message_index(&span_attributes, resource, limits.max_message_index);

    // Attribute-derived column values are capped like any other attribute; prompt and completion
    // text gets the larger text limit because it is what a person reads.
    let max_attribute_bytes = limits.max_attribute_bytes;
    let capped = |text: String| truncate(&text, max_attribute_bytes);
    let operation = mapping::operation(&mapper).map(capped);
    let model = mapping::model(&mapper);
    let provider = mapping::provider(&mapper);
    let tokens_input = mapping::tokens_input(&mapper);
    let tokens_output = mapping::tokens_output(&mapper);
    let is_tool = operation.as_deref() == Some("execute_tool");
    let input = mapping::input(&mapper, &span.events, is_tool)
        .map(|text| truncate(&text, limits.max_text_bytes));
    let output = mapping::output(&mapper, &span.events, is_tool)
        .map(|text| truncate(&text, limits.max_text_bytes));

    // Pricing sees the model string as the producer sent it, not the stored, capped copy. A
    // negative price is not a credit; it is treated as no price at all.
    // No price row means the cost is unknown, not free: the column stays NULL.
    let cost_micro_usd = mapping::cost_micro_usd(&mapper)
        .or_else(|| {
            priced(
                cost,
                provider.as_deref(),
                model.as_deref(),
                tokens_input,
                tokens_output,
            )
        })
        .filter(|cost| *cost >= 0);
    let stored_model = model.map(capped);
    let stored_provider = provider.map(capped);

    let session_id = mapping::session_id(&mapper).map(capped);
    let external_user_id = mapping::external_user_id(&mapper).map(capped);
    let target_key = mapping::target_key(&mapper).map(capped);
    let target_version = mapping::target_version(&mapper);
    let prompt_key = mapping::prompt_key(&mapper).map(capped);
    let prompt_version = mapping::prompt_version(&mapper);
    let environment = mapping::environment(&mapper).map(capped);
    let tags = mapping::tags(&mapper).into_iter().map(capped).collect();
    let run_id = mapping::run_id(&mapper);

    // A tool span is named for the tool it calls, whatever the producer called its span: an
    // OpenInference or LlamaIndex wrapper name ("FunctionTool.acall", "get_order_status.run")
    // hides the one thing a person filters by.
    let tool_name = mapping::tool_name(&mapper);
    let raw_name = if is_tool {
        tool_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .map_or_else(|| span.name.clone(), str::to_owned)
    } else if span.name.is_empty() {
        tool_name.unwrap_or_default()
    } else {
        span.name.clone()
    };
    let name = truncate(&raw_name, limits.max_text_bytes);

    let kind = kind_of(span.kind);
    let (status, status_message) = status_of(span.status.as_ref(), limits.max_text_bytes);
    // Validated above: empty is a root, anything else is a well-formed parent.
    let parent_span_id =
        valid_id(&span.parent_span_id, 8).then(|| hex::encode(&span.parent_span_id));

    let row = SpanRow {
        trace_id: hex::encode(&span.trace_id),
        span_id: hex::encode(&span.span_id),
        parent_span_id,
        name,
        kind,
        operation,
        model: stored_model,
        provider: stored_provider,
        prompt_key,
        prompt_version,
        status,
        status_message,
        input,
        output,
        tokens_input: tokens_input.unwrap_or(0),
        tokens_output: tokens_output.unwrap_or(0),
        cost_micro_usd,
        attributes: remaining_attributes(&span_attributes, resource, limits, dropped_attributes),
        events: event_rows(&span.events, limits),
        started_at,
        ended_at: Some(ended_at),
        duration_ms: Some((ended_at - started_at).num_milliseconds()),
    };

    Ok(ParsedSpan {
        session_id,
        external_user_id,
        target_key,
        target_version,
        environment,
        tags,
        run_id,
        has_error: status == SpanStatus::Error,
        row,
    })
}

fn priced(
    cost: &dyn CostFn,
    provider: Option<&str>,
    model: Option<&str>,
    tokens_input: Option<i64>,
    tokens_output: Option<i64>,
) -> Option<i64> {
    let (Some(model), Some(_)) = (model, tokens_input.or(tokens_output)) else {
        return None;
    };
    cost.cost_micro_usd(
        provider,
        model,
        tokens_input.unwrap_or(0),
        tokens_output.unwrap_or(0),
    )
}

fn kind_of(kind: i32) -> SpanKind {
    match span::SpanKind::try_from(kind) {
        Ok(span::SpanKind::Server) => SpanKind::Server,
        Ok(span::SpanKind::Client) => SpanKind::Client,
        Ok(span::SpanKind::Producer) => SpanKind::Producer,
        Ok(span::SpanKind::Consumer) => SpanKind::Consumer,
        Ok(span::SpanKind::Internal | span::SpanKind::Unspecified) | Err(_) => SpanKind::Internal,
    }
}

fn status_of(status: Option<&Status>, max_text_bytes: usize) -> (SpanStatus, Option<String>) {
    let Some(status) = status else {
        return (SpanStatus::Unset, None);
    };
    let state = match status::StatusCode::try_from(status.code) {
        Ok(status::StatusCode::Ok) => SpanStatus::Ok,
        Ok(status::StatusCode::Error) => SpanStatus::Error,
        Ok(status::StatusCode::Unset) | Err(_) => SpanStatus::Unset,
    };
    let message = status.message.trim();
    let message = (!message.is_empty()).then(|| truncate(message, max_text_bytes));
    (state, message)
}

/// The span's attributes that no column holds, plus the resource's attributes under `"resource"`.
/// A mapped key is not repeated here: the column already has it, and prompt text would otherwise
/// be stored twice. At most `max_attributes_per_span` unmapped keys are kept, in key order, so the
/// survivors do not depend on the order the producer sent; the rest are counted.
fn remaining_attributes(
    span: &BTreeMap<String, Value>,
    resource: &BTreeMap<String, Value>,
    limits: &Limits,
    mut dropped: usize,
) -> Value {
    let max_bytes = limits.max_attribute_bytes;
    let mut map = Map::new();
    for (key, value) in span {
        if mapping::is_mapped_key(key) {
            continue;
        }
        if map.len() >= limits.max_attributes_per_span {
            dropped += 1;
            continue;
        }
        let mut value = value.clone();
        truncate_strings(&mut value, max_bytes);
        map.insert(key.clone(), value);
    }
    if !resource.is_empty() {
        let mut nested = Map::new();
        for (key, value) in resource {
            // A resource key that fills a column is not repeated in the JSON either; otherwise
            // the column and the attribute would disagree after the API rewrites one of them.
            if mapping::is_mapped_key(key) {
                continue;
            }
            let mut value = value.clone();
            truncate_strings(&mut value, max_bytes);
            nested.insert(key.clone(), value);
        }
        map.insert("resource".to_owned(), Value::Object(nested));
    }
    if dropped > 0 {
        map.insert(DROPPED_ATTRIBUTES.to_owned(), Value::from(dropped));
    }
    Value::Object(map)
}

fn event_rows(events: &[span::Event], limits: &Limits) -> Value {
    let rows = events
        .iter()
        .take(limits.max_events_per_span)
        .map(|event| {
            let mut attributes = Map::new();
            for (key, mut value) in attributes_map(&event.attributes) {
                if key.len() > limits.max_key_bytes {
                    continue;
                }
                truncate_strings(&mut value, limits.max_attribute_bytes);
                attributes.insert(key, value);
            }
            // A zero event time is the producer saying "unset", not 1970.
            let time = if event.time_unix_nano == 0 {
                None
            } else {
                from_unix_nanos(event.time_unix_nano).map(|instant| format(&instant))
            };
            json!({
                "name": truncate(&event.name, limits.max_text_bytes),
                "time": time,
                "attributes": Value::Object(attributes),
            })
        })
        .collect();
    Value::Array(rows)
}

fn trace_deltas(accepted: &[ParsedSpan]) -> Vec<TraceDelta> {
    let mut by_trace: BTreeMap<&str, Vec<&ParsedSpan>> = BTreeMap::new();
    for parsed in accepted {
        by_trace
            .entry(parsed.row.trace_id.as_str())
            .or_default()
            .push(parsed);
    }
    by_trace
        .into_iter()
        .map(|(trace_id, spans)| {
            // The parent set is per trace: a span id in another trace must not hide this trace's
            // topmost span.
            let trace_span_ids: BTreeSet<&str> = spans
                .iter()
                .map(|parsed| parsed.row.span_id.as_str())
                .collect();
            let rows: Vec<&SpanRow> = spans.iter().map(|parsed| &parsed.row).collect();
            delta(trace_id, &spans, &trace_span_ids, totals_for(&rows))
        })
        .collect()
}

fn delta(
    trace_id: &str,
    spans: &[&ParsedSpan],
    span_ids: &BTreeSet<&str>,
    totals: Totals,
) -> TraceDelta {
    let Some(first) = spans.first() else {
        return empty_delta(trace_id);
    };
    // Root fields come only from a span with an empty parent id. The context root may fall back
    // to the topmost span so a child-only request still carries its session and environment.
    let root = root_fields(spans);
    let context = root.or_else(|| root_span(spans, span_ids));

    let mut tags: Vec<String> = Vec::new();
    for parsed in spans {
        for tag in &parsed.tags {
            if !tags.contains(tag) {
                tags.push(tag.clone());
            }
        }
    }

    let started_at = spans
        .iter()
        .map(|parsed| parsed.row.started_at)
        .min()
        .unwrap_or(first.row.started_at);
    let ended_at = spans.iter().filter_map(|parsed| parsed.row.ended_at).max();

    // A root's own text wins and is explicit. Without it, the turn is described by its model
    // calls: the earliest one holds the user's question, the latest-ending one holds the answer.
    // The times travel with the delta so the store can keep the best candidate across batches.
    let input = match root.and_then(|parsed| parsed.row.input.clone()) {
        Some(text) => (Some(text), None),
        None => match derived_input(spans) {
            Some((text, at)) => (Some(text), Some(at)),
            None => (None, None),
        },
    };
    let output = match root.and_then(|parsed| parsed.row.output.clone()) {
        Some(text) => (Some(text), None),
        None => match derived_output(spans) {
            Some((text, at)) => (Some(text), Some(at)),
            None => (None, None),
        },
    };

    TraceDelta {
        trace_id: trace_id.to_owned(),
        has_root_span: root.is_some(),
        name: root
            .map(|parsed| parsed.row.name.clone())
            .filter(|name| !name.is_empty()),
        input: input.0,
        input_derived_at: input.1,
        output: output.0,
        output_derived_at: output.1,
        model: root.and_then(|parsed| parsed.row.model.clone()),
        session_id: pick(context, spans, |parsed| parsed.session_id.clone()),
        external_user_id: pick(context, spans, |parsed| parsed.external_user_id.clone()),
        target_key: pick(context, spans, |parsed| parsed.target_key.clone()),
        target_version: pick(context, spans, |parsed| parsed.target_version),
        environment: pick(context, spans, |parsed| parsed.environment.clone()),
        tags,
        run_id: pick(context, spans, |parsed| parsed.run_id),
        has_error: spans.iter().any(|parsed| parsed.has_error),
        tokens_input: totals.tokens_input,
        tokens_output: totals.tokens_output,
        cost_micro_usd: totals.cost_micro_usd,
        span_count: u32::try_from(spans.len()).unwrap_or(u32::MAX),
        started_at,
        ended_at,
    }
}

fn empty_delta(trace_id: &str) -> TraceDelta {
    TraceDelta {
        trace_id: trace_id.to_owned(),
        has_root_span: false,
        name: None,
        input: None,
        input_derived_at: None,
        output: None,
        output_derived_at: None,
        model: None,
        session_id: None,
        external_user_id: None,
        target_key: None,
        target_version: None,
        environment: None,
        tags: Vec::new(),
        run_id: None,
        has_error: false,
        tokens_input: 0,
        tokens_output: 0,
        cost_micro_usd: None,
        span_count: 0,
        started_at: DateTime::<Utc>::UNIX_EPOCH,
        ended_at: None,
    }
}

/// The root that may set root text: only a span with an empty parent id. When several qualify, the
/// earliest started wins, then the smallest span id, so the choice is stable.
fn root_fields<'a>(spans: &[&'a ParsedSpan]) -> Option<&'a ParsedSpan> {
    choose(spans, |parsed| parsed.row.parent_span_id.is_none())
}

/// A span that can describe the turn: a model call or an agent invocation.
fn is_conversation_span(parsed: &ParsedSpan) -> bool {
    matches!(
        parsed.row.operation.as_deref(),
        Some("chat" | "text_completion" | "invoke_agent")
    )
}

/// The user's question from the earliest model-call or agent span that has one. Its stored input
/// is already the latest user message of that span, so a long conversation does not leak an
/// earlier turn into the trace.
fn derived_input(spans: &[&ParsedSpan]) -> Option<(String, DateTime<Utc>)> {
    choose(spans, |parsed| {
        is_conversation_span(parsed) && parsed.row.input.is_some()
    })
    .and_then(|parsed| {
        parsed
            .row
            .input
            .clone()
            .map(|text| (text, parsed.row.started_at))
    })
}

/// The final answer from the latest-ending model-call or agent span that has one. A tool-call
/// turn has no text output, so it cannot become the trace's answer.
fn derived_output(spans: &[&ParsedSpan]) -> Option<(String, DateTime<Utc>)> {
    spans
        .iter()
        .copied()
        .filter(|parsed| is_conversation_span(parsed) && parsed.row.output.is_some())
        .max_by(|left, right| {
            left.row
                .ended_at
                .cmp(&right.row.ended_at)
                .then_with(|| right.row.span_id.cmp(&left.row.span_id))
        })
        .and_then(|parsed| {
            let ended_at = parsed.row.ended_at.unwrap_or(parsed.row.started_at);
            parsed.row.output.clone().map(|text| (text, ended_at))
        })
}

/// The topmost span of this request, used for trace context (session, environment and the like).
/// Prefer a span with no parent, then one whose parent is not in this trace: a trace may be split
/// across requests, and the parent can arrive in another one. When several qualify, the earliest
/// started wins, then the smallest span id, so the choice is stable.
fn root_span<'a>(spans: &[&'a ParsedSpan], span_ids: &BTreeSet<&str>) -> Option<&'a ParsedSpan> {
    root_fields(spans).or_else(|| {
        choose(spans, |parsed| {
            parsed
                .row
                .parent_span_id
                .as_deref()
                .is_some_and(|parent| !span_ids.contains(parent))
        })
    })
}

fn choose<'a>(
    spans: &[&'a ParsedSpan],
    predicate: impl Fn(&ParsedSpan) -> bool,
) -> Option<&'a ParsedSpan> {
    spans
        .iter()
        .copied()
        .filter(|parsed| predicate(parsed))
        .min_by(|left, right| {
            left.row
                .started_at
                .cmp(&right.row.started_at)
                .then_with(|| left.row.span_id.cmp(&right.row.span_id))
        })
}

/// A trace-level field from the root span, or from the first span that has it when the root does
/// not.
fn pick<T>(
    root: Option<&ParsedSpan>,
    spans: &[&ParsedSpan],
    field: impl Fn(&ParsedSpan) -> Option<T>,
) -> Option<T> {
    if let Some(value) = root.and_then(&field) {
        return Some(value);
    }
    spans.iter().find_map(|parsed| field(parsed))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, reason = "tests")]

    use super::*;
    use crate::model::Encoding;
    use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
    use opentelemetry_proto::tonic::resource::v1::Resource;
    use opentelemetry_proto::tonic::trace::v1::ScopeSpans;

    const TRACE_HEX: &str = "01010101010101010101010101010101";
    const SPAN_HEX: &str = "0202020202020202";

    struct NoPrice;

    impl CostFn for NoPrice {
        fn cost_micro_usd(
            &self,
            _provider: Option<&str>,
            _model: &str,
            _tokens_in: i64,
            _tokens_out: i64,
        ) -> Option<i64> {
            None
        }
    }

    struct Price(i64);

    impl CostFn for Price {
        fn cost_micro_usd(
            &self,
            _provider: Option<&str>,
            _model: &str,
            _tokens_in: i64,
            _tokens_out: i64,
        ) -> Option<i64> {
            Some(self.0)
        }
    }

    fn string(value: &str) -> AnyValue {
        AnyValue {
            value: Some(any_value::Value::StringValue(value.to_owned())),
        }
    }

    fn integer(value: i64) -> AnyValue {
        AnyValue {
            value: Some(any_value::Value::IntValue(value)),
        }
    }

    fn attribute(key: &str, value: AnyValue) -> KeyValue {
        KeyValue {
            key: key.to_owned(),
            value: Some(value),
            key_strindex: 0,
        }
    }

    fn span() -> Span {
        Span {
            trace_id: vec![1; 16],
            span_id: vec![2; 8],
            trace_state: String::new(),
            parent_span_id: Vec::new(),
            flags: 0,
            name: "chat gpt-4o-mini".to_owned(),
            kind: 3,
            start_time_unix_nano: 1_544_712_660_000_000_000,
            end_time_unix_nano: 1_544_712_661_500_000_000,
            attributes: Vec::new(),
            dropped_attributes_count: 0,
            events: Vec::new(),
            dropped_events_count: 0,
            links: Vec::new(),
            dropped_links_count: 0,
            status: None,
        }
    }

    fn request(spans: Vec<Span>) -> ExportTraceServiceRequest {
        ExportTraceServiceRequest {
            resource_spans: vec![ResourceSpans {
                resource: Some(Resource {
                    attributes: vec![attribute("service.name", string("support-bot"))],
                    dropped_attributes_count: 0,
                    entity_refs: Vec::new(),
                }),
                scope_spans: vec![ScopeSpans {
                    scope: None,
                    spans,
                    schema_url: String::new(),
                }],
                schema_url: String::new(),
            }],
        }
    }

    fn one(span: Span) -> Batch {
        normalise(&request(vec![span]), &Limits::default(), &NoPrice)
    }

    #[test]
    fn an_empty_request_produces_an_empty_batch() {
        let batch = normalise(
            &ExportTraceServiceRequest::default(),
            &Limits::default(),
            &NoPrice,
        );
        assert_eq!(batch, Batch::default());
    }

    #[test]
    fn a_span_becomes_a_row() {
        let mut span = span();
        span.status = Some(Status {
            message: String::new(),
            code: 1,
        });
        let batch = one(span);

        assert!(batch.rejected.is_empty());
        let row = batch.spans.first().expect("one row");
        assert_eq!(row.trace_id, TRACE_HEX);
        assert_eq!(row.span_id, SPAN_HEX);
        assert_eq!(row.parent_span_id, None);
        assert_eq!(row.name, "chat gpt-4o-mini");
        assert_eq!(row.kind, SpanKind::Client);
        assert_eq!(row.status, SpanStatus::Ok);
        assert_eq!(
            row.started_at,
            from_unix_nanos(1_544_712_660_000_000_000).unwrap()
        );
        assert_eq!(row.duration_ms, Some(1500));
        assert_eq!(row.tokens_input, 0);
        assert_eq!(row.cost_micro_usd, None);
    }

    #[test]
    fn every_kind_maps_to_the_column_vocabulary() {
        for (raw, expected) in [
            (0, SpanKind::Internal),
            (1, SpanKind::Internal),
            (2, SpanKind::Server),
            (3, SpanKind::Client),
            (4, SpanKind::Producer),
            (5, SpanKind::Consumer),
            (99, SpanKind::Internal),
        ] {
            let mut span = span();
            span.kind = raw;
            let batch = one(span);
            assert_eq!(batch.spans.first().unwrap().kind, expected, "kind {raw}");
        }
    }

    #[test]
    fn every_status_maps_to_the_column_vocabulary() {
        for (raw, expected) in [
            (0, SpanStatus::Unset),
            (1, SpanStatus::Ok),
            (2, SpanStatus::Error),
            (9, SpanStatus::Unset),
        ] {
            let mut span = span();
            span.status = Some(Status {
                message: String::new(),
                code: raw,
            });
            let batch = one(span);
            assert_eq!(
                batch.spans.first().unwrap().status,
                expected,
                "status {raw}"
            );
        }
        let batch = one(span());
        assert_eq!(batch.spans.first().unwrap().status, SpanStatus::Unset);
    }

    #[test]
    fn a_status_message_is_kept() {
        let mut span = span();
        span.status = Some(Status {
            message: "rate limited".to_owned(),
            code: 2,
        });
        let batch = one(span);
        let row = batch.spans.first().unwrap();
        assert_eq!(row.status_message.as_deref(), Some("rate limited"));
        assert!(batch.traces.first().unwrap().has_error);
    }

    #[test]
    fn an_invalid_trace_id_is_rejected() {
        for bytes in [vec![1; 8], vec![1; 17], vec![0; 16], Vec::new()] {
            let mut span = span();
            span.trace_id = bytes;
            let batch = one(span);
            assert!(batch.spans.is_empty());
            assert_eq!(
                batch.rejected.first().map(|item| item.reason),
                Some(RejectReason::InvalidTraceId)
            );
        }
    }

    #[test]
    fn an_invalid_span_id_is_rejected() {
        for bytes in [vec![2; 4], vec![2; 9], vec![0; 8]] {
            let mut span = span();
            span.span_id = bytes;
            let batch = one(span);
            assert_eq!(
                batch.rejected.first().map(|item| item.reason),
                Some(RejectReason::InvalidSpanId)
            );
        }
    }

    #[test]
    fn a_span_that_ends_before_it_starts_is_rejected() {
        let mut span = span();
        span.start_time_unix_nano = 2_000_000_000;
        span.end_time_unix_nano = 1_000_000_000;
        let batch = one(span);
        assert_eq!(
            batch.rejected.first().map(|item| item.reason),
            Some(RejectReason::EndBeforeStart)
        );
    }

    #[test]
    fn a_zero_timestamp_is_missing_not_1970() {
        for (start, end) in [
            (0, 1_544_712_661_000_000_000),
            (1_544_712_660_000_000_000, 0),
            (0, 0),
        ] {
            let mut span = span();
            span.start_time_unix_nano = start;
            span.end_time_unix_nano = end;
            let batch = one(span);
            assert!(batch.spans.is_empty());
            assert_eq!(
                batch.rejected.first().map(|item| item.reason),
                Some(RejectReason::MissingTimestamp),
                "{start}..{end}"
            );
        }
    }

    #[test]
    fn a_rejection_names_the_ids_it_can() {
        let mut span = span();
        span.span_id = vec![0; 8];
        let batch = one(span);
        let rejected = batch.rejected.first().unwrap();
        assert_eq!(rejected.trace_id.as_deref(), Some(TRACE_HEX));
        assert_eq!(rejected.span_id.as_deref(), Some("0000000000000000"));
    }

    #[test]
    fn spans_beyond_the_limit_are_rejected() {
        let limits = Limits {
            max_spans: 1,
            ..Limits::default()
        };
        let mut second = span();
        second.span_id = vec![3; 8];
        let batch = normalise(&request(vec![span(), second]), &limits, &NoPrice);
        assert_eq!(batch.spans.len(), 1);
        assert_eq!(batch.rejected.len(), 1);
        assert_eq!(
            batch.rejected.first().unwrap().reason,
            RejectReason::TooManySpans
        );
    }

    #[test]
    fn a_malformed_parent_is_rejected_rather_than_promoted_to_root() {
        for parent in [vec![9; 4], vec![0; 8]] {
            let mut child = span();
            child.name = "child-tool".to_owned();
            child.parent_span_id = parent;
            let batch = one(child);
            assert!(batch.spans.is_empty());
            assert!(batch.traces.is_empty());
            assert_eq!(
                batch.rejected.first().unwrap().reason,
                RejectReason::InvalidParentSpanId
            );
        }
    }

    #[test]
    fn a_flood_of_custom_attributes_cannot_evict_the_column_keys() {
        let limits = Limits {
            max_attributes_per_span: 3,
            ..Limits::default()
        };
        let mut span = span();
        span.attributes = (0..10)
            .map(|n| attribute(&format!("custom.k{n:02}"), string("x")))
            .collect();
        span.attributes
            .push(attribute("gen_ai.request.model", string("kept-model")));
        span.attributes
            .push(attribute("gen_ai.usage.input_tokens", integer(40)));
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let row = batch.spans.first().unwrap();
        assert_eq!(row.model.as_deref(), Some("kept-model"));
        assert_eq!(row.tokens_input, 40);
        assert_eq!(
            row.attributes.get("hyperion.dropped_attributes"),
            Some(&json!(7))
        );
    }

    #[test]
    fn an_invalid_first_copy_does_not_reject_a_valid_second_copy() {
        let mut broken = span();
        broken.end_time_unix_nano = broken.start_time_unix_nano - 1;
        let batch = normalise(&request(vec![broken, span()]), &Limits::default(), &NoPrice);
        assert_eq!(batch.spans.len(), 1);
        let reasons: Vec<_> = batch.rejected.iter().map(|r| r.reason).collect();
        assert_eq!(reasons, vec![RejectReason::EndBeforeStart]);
    }

    #[test]
    fn a_repeated_span_id_keeps_the_first_and_rejects_the_rest() {
        let first = span();
        let mut repeated = span();
        repeated.name = "second".to_owned();
        let batch = normalise(
            &request(vec![first, repeated]),
            &Limits::default(),
            &NoPrice,
        );
        assert_eq!(batch.spans.len(), 1);
        assert_eq!(batch.spans.first().unwrap().name, "chat gpt-4o-mini");
        assert_eq!(batch.rejected.len(), 1);
        assert_eq!(
            batch.rejected.first().unwrap().reason,
            RejectReason::Duplicate
        );
    }

    #[test]
    fn a_valid_parent_is_kept_as_hex() {
        let mut span = span();
        span.parent_span_id = vec![3; 8];
        let batch = one(span);
        assert_eq!(
            batch.spans.first().unwrap().parent_span_id.as_deref(),
            Some("0303030303030303")
        );
    }

    #[test]
    fn text_is_truncated_at_the_limit() {
        let limits = Limits {
            max_text_bytes: 20,
            ..Limits::default()
        };
        let mut span = span();
        span.name = "n".repeat(100);
        span.attributes = vec![attribute("hyperion.input", string(&"i".repeat(100)))];
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let row = batch.spans.first().unwrap();
        assert!(row.name.ends_with("…[truncated]"));
        assert!(row.name.len() <= 20);
        assert!(row.input.as_deref().unwrap().len() <= 20);
    }

    #[test]
    fn an_attribute_derived_column_is_capped_at_the_attribute_limit() {
        let limits = Limits {
            max_attribute_bytes: 15,
            ..Limits::default()
        };
        let mut span = span();
        span.attributes = vec![
            attribute("gen_ai.request.model", string(&"m".repeat(50))),
            attribute("gen_ai.operation.name", string(&"o".repeat(50))),
            attribute("hyperion.session.id", string(&"s".repeat(50))),
        ];
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let row = batch.spans.first().unwrap();
        for value in [
            row.model.as_deref().unwrap(),
            row.operation.as_deref().unwrap(),
        ] {
            assert!(value.ends_with("…[truncated]"), "{value}");
            assert!(value.len() <= 15, "{value}");
        }
        let trace = batch.traces.first().unwrap();
        assert!(trace.session_id.as_deref().unwrap().len() <= 15);
    }

    #[test]
    fn attributes_keep_what_no_column_holds() {
        let mut span = span();
        span.attributes = vec![
            attribute("gen_ai.operation.name", string("chat")),
            attribute("gen_ai.request.temperature", integer(0)),
            attribute("custom.flag", string("kept")),
        ];
        let batch = one(span);
        let attributes = &batch.spans.first().unwrap().attributes;
        assert_eq!(attributes.get("custom.flag"), Some(&json!("kept")));
        assert_eq!(
            attributes.get("gen_ai.request.temperature"),
            Some(&json!(0))
        );
        assert_eq!(attributes.get("gen_ai.operation.name"), None);
        assert_eq!(
            attributes
                .get("resource")
                .and_then(|r| r.get("service.name")),
            Some(&json!("support-bot"))
        );
    }

    #[test]
    fn attributes_beyond_the_cap_are_dropped_and_counted() {
        let limits = Limits {
            max_attributes_per_span: 2,
            ..Limits::default()
        };
        let mut span = span();
        span.attributes = vec![
            attribute("d", string("4")),
            attribute("a", string("1")),
            attribute("c", string("3")),
            attribute("b", string("2")),
        ];
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let attributes = &batch.spans.first().unwrap().attributes;
        assert_eq!(attributes.get("a"), Some(&json!("1")));
        assert_eq!(attributes.get("b"), Some(&json!("2")));
        assert_eq!(attributes.get("c"), None);
        assert_eq!(attributes.get("d"), None);
        assert_eq!(
            attributes.get("hyperion.dropped_attributes"),
            Some(&json!(2))
        );
    }

    #[test]
    fn a_key_longer_than_the_limit_is_dropped() {
        let limits = Limits {
            max_key_bytes: 5,
            ..Limits::default()
        };
        let mut span = span();
        span.attributes = vec![
            attribute("short", string("kept")),
            attribute("much-too-long", string("dropped")),
        ];
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let attributes = &batch.spans.first().unwrap().attributes;
        assert_eq!(attributes.get("short"), Some(&json!("kept")));
        assert_eq!(attributes.get("much-too-long"), None);
        assert_eq!(
            attributes.get("hyperion.dropped_attributes"),
            Some(&json!(1))
        );
    }

    #[test]
    fn events_beyond_the_cap_are_dropped() {
        let limits = Limits {
            max_events_per_span: 2,
            ..Limits::default()
        };
        let mut span = span();
        span.events = (0..4u64)
            .map(|index| span::Event {
                time_unix_nano: index + 1,
                name: format!("event-{index}"),
                attributes: Vec::new(),
                dropped_attributes_count: 0,
            })
            .collect();
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let events = batch.spans.first().unwrap().events.as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events.first().unwrap().get("name"), Some(&json!("event-0")));
        assert_eq!(events.get(1).unwrap().get("name"), Some(&json!("event-1")));
    }

    #[test]
    fn a_resource_key_that_fills_a_column_is_not_repeated_in_attributes() {
        let mut span = span();
        span.trace_id = vec![1; 16];
        let mut request = request(vec![span]);
        if let Some(resource) = request
            .resource_spans
            .first_mut()
            .and_then(|spans| spans.resource.as_mut())
        {
            resource
                .attributes
                .push(attribute("deployment.environment", string("production")));
        }
        let batch = normalise(&request, &Limits::default(), &NoPrice);
        let row = batch.spans.first().unwrap();
        let resource = row.attributes.get("resource").unwrap();
        assert_eq!(resource.get("deployment.environment"), None);
        assert_eq!(resource.get("service.name"), Some(&json!("support-bot")));
        assert_eq!(
            batch.traces.first().unwrap().environment.as_deref(),
            Some("production")
        );
    }

    #[test]
    fn a_long_attribute_is_truncated_at_any_depth() {
        let limits = Limits {
            max_attribute_bytes: 10,
            ..Limits::default()
        };
        let mut span = span();
        span.attributes = vec![attribute(
            "custom.document",
            AnyValue {
                value: Some(any_value::Value::KvlistValue(
                    opentelemetry_proto::tonic::common::v1::KeyValueList {
                        values: vec![attribute("body", string(&"x".repeat(50)))],
                    },
                )),
            },
        )];
        let batch = normalise(&request(vec![span]), &limits, &NoPrice);
        let body = batch
            .spans
            .first()
            .unwrap()
            .attributes
            .get("custom.document")
            .and_then(|document| document.get("body"))
            .and_then(|body| body.as_str())
            .unwrap();
        assert!(body.ends_with("…[truncated]"));
    }

    #[test]
    fn events_become_rows_with_a_time_and_attributes() {
        let mut span = span();
        span.events = vec![span::Event {
            time_unix_nano: 1_544_712_660_500_000_000,
            name: "gen_ai.choice".to_owned(),
            attributes: vec![attribute("content", string("hello"))],
            dropped_attributes_count: 0,
        }];
        let batch = one(span);
        let events = batch.spans.first().unwrap().events.as_array().unwrap();
        let event = events.first().unwrap();
        assert_eq!(event.get("name"), Some(&json!("gen_ai.choice")));
        assert_eq!(event.get("time"), Some(&json!("2018-12-13T14:51:00.500Z")));
        assert_eq!(
            event.get("attributes").and_then(|a| a.get("content")),
            Some(&json!("hello"))
        );
    }

    #[test]
    fn an_event_without_a_time_has_null() {
        let mut span = span();
        span.events = vec![span::Event {
            time_unix_nano: 0,
            name: "something".to_owned(),
            attributes: Vec::new(),
            dropped_attributes_count: 0,
        }];
        let batch = one(span);
        let events = batch.spans.first().unwrap().events.as_array().unwrap();
        assert_eq!(events.first().unwrap().get("time"), Some(&Value::Null));
    }

    #[test]
    fn a_tool_name_names_an_unnamed_span() {
        let mut span = span();
        span.name = String::new();
        span.attributes = vec![attribute("gen_ai.tool.name", string("get_weather"))];
        let batch = one(span);
        assert_eq!(batch.spans.first().unwrap().name, "get_weather");
    }

    #[test]
    fn a_tool_span_is_named_for_the_tool_even_when_the_producer_wrapped_it() {
        let mut span = span();
        span.name = "FunctionTool.acall".to_owned();
        span.attributes = vec![
            attribute("openinference.span.kind", string("TOOL")),
            attribute("tool.name", string("get_order_status")),
        ];
        let batch = one(span);
        assert_eq!(batch.spans.first().unwrap().name, "get_order_status");
    }

    #[test]
    fn the_producer_price_wins_over_the_cost_function() {
        let mut span = span();
        span.attributes = vec![attribute("hyperion.cost_micro_usd", integer(999))];
        let batch = normalise(&request(vec![span]), &Limits::default(), &Price(1));
        assert_eq!(batch.spans.first().unwrap().cost_micro_usd, Some(999));
    }

    #[test]
    fn the_cost_function_prices_a_model_call() {
        let mut span = span();
        span.attributes = vec![
            attribute("gen_ai.request.model", string("gpt-4o-mini")),
            attribute("gen_ai.usage.input_tokens", integer(10)),
        ];
        let batch = normalise(&request(vec![span]), &Limits::default(), &Price(250));
        assert_eq!(batch.spans.first().unwrap().cost_micro_usd, Some(250));
    }

    #[test]
    fn a_span_without_a_model_has_an_unknown_cost() {
        let mut span = span();
        span.attributes = vec![attribute("gen_ai.usage.input_tokens", integer(10))];
        let batch = normalise(&request(vec![span]), &Limits::default(), &Price(250));
        assert_eq!(batch.spans.first().unwrap().cost_micro_usd, None);
        assert!(
            batch.traces.first().unwrap().cost_micro_usd.is_none(),
            "a usage span with no price makes the trace total unknown"
        );
    }

    #[test]
    fn a_span_without_tokens_has_an_unknown_cost() {
        let mut span = span();
        span.attributes = vec![attribute("gen_ai.request.model", string("gpt-4o-mini"))];
        let batch = normalise(&request(vec![span]), &Limits::default(), &Price(250));
        assert_eq!(batch.spans.first().unwrap().cost_micro_usd, None);
    }

    #[test]
    fn a_negative_price_from_the_table_is_not_a_credit() {
        let mut span = span();
        span.attributes = vec![
            attribute("gen_ai.request.model", string("gpt-4o-mini")),
            attribute("gen_ai.usage.input_tokens", integer(10)),
        ];
        let batch = normalise(&request(vec![span]), &Limits::default(), &Price(-250));
        assert_eq!(batch.spans.first().unwrap().cost_micro_usd, None);
        assert_eq!(batch.traces.first().unwrap().cost_micro_usd, None);
    }

    #[test]
    fn a_child_only_request_counts_its_own_usage() {
        let mut child = span();
        child.parent_span_id = vec![9; 8];
        child.attributes = vec![
            attribute("gen_ai.usage.input_tokens", integer(40)),
            attribute("gen_ai.usage.output_tokens", integer(8)),
            attribute("hyperion.cost_micro_usd", integer(12)),
        ];
        let batch = one(child);
        let trace = batch.traces.first().unwrap();
        assert!(!trace.has_root_span);
        assert_eq!(trace.tokens_input, 40);
        assert_eq!(trace.tokens_output, 8);
        assert_eq!(trace.cost_micro_usd, Some(12));
    }

    fn root_with_child() -> Vec<Span> {
        let mut root = span();
        root.attributes = vec![
            attribute("hyperion.session.id", string("sess_1")),
            attribute("hyperion.user.id", string("user_1")),
            attribute("hyperion.environment", string("production")),
            attribute(
                "hyperion.tags",
                AnyValue {
                    value: Some(any_value::Value::ArrayValue(
                        opentelemetry_proto::tonic::common::v1::ArrayValue {
                            values: vec![string("support"), string("vip")],
                        },
                    )),
                },
            ),
            attribute("gen_ai.usage.input_tokens", integer(10)),
            attribute("hyperion.input", string("prompt")),
        ];

        let mut child = span();
        child.span_id = vec![3; 8];
        child.parent_span_id = vec![2; 8];
        child.name = "execute_tool".to_owned();
        child.start_time_unix_nano = 1_544_712_660_200_000_000;
        child.end_time_unix_nano = 1_544_712_661_000_000_000;
        child.attributes = vec![
            attribute("gen_ai.usage.output_tokens", integer(5)),
            attribute("hyperion.cost_micro_usd", integer(70)),
        ];
        vec![root, child]
    }

    #[test]
    fn one_delta_per_trace_counts_only_leaf_usage() {
        let batch = normalise(&request(root_with_child()), &Limits::default(), &NoPrice);
        assert_eq!(batch.spans.len(), 2);
        let trace = batch.traces.first().unwrap();
        assert_eq!(trace.trace_id, TRACE_HEX);
        assert!(trace.has_root_span);
        assert_eq!(trace.name.as_deref(), Some("chat gpt-4o-mini"));
        assert_eq!(trace.input.as_deref(), Some("prompt"));
        assert_eq!(trace.session_id.as_deref(), Some("sess_1"));
        assert_eq!(trace.external_user_id.as_deref(), Some("user_1"));
        assert_eq!(trace.environment.as_deref(), Some("production"));
        assert_eq!(trace.tags, vec!["support", "vip"]);
        assert_eq!(trace.span_count, 2);
        // The root's usage is skipped because the child also carries usage; only the leaf counts.
        assert_eq!(trace.tokens_input, 0);
        assert_eq!(trace.tokens_output, 5);
        assert_eq!(trace.cost_micro_usd, Some(70));
        assert_eq!(
            trace.started_at,
            from_unix_nanos(1_544_712_660_000_000_000).unwrap()
        );
        assert_eq!(
            trace.ended_at,
            Some(from_unix_nanos(1_544_712_661_500_000_000).unwrap())
        );
    }

    #[test]
    fn a_child_only_delta_has_no_root_span_and_sets_no_root_text() {
        let mut child_only = span();
        child_only.parent_span_id = vec![9; 8];
        child_only.name = "retriever".to_owned();
        child_only.attributes = vec![
            attribute("hyperion.input", string("child prompt")),
            attribute("gen_ai.request.model", string("gpt-4o")),
        ];
        let batch = one(child_only);
        let trace = batch.traces.first().unwrap();
        // Its parent is not in this request. That makes it the topmost span, but not a root: the
        // real root may arrive later, and this delta must not overwrite the root's fields.
        assert!(!trace.has_root_span);
        assert_eq!(trace.name, None);
        assert_eq!(trace.input, None);
        assert_eq!(trace.model, None);

        let mut child = span();
        child.parent_span_id = vec![2; 8];
        let batch = normalise(&request(vec![child]), &Limits::default(), &NoPrice);
        let trace = batch.traces.first().unwrap();
        assert!(!trace.has_root_span);
        assert_eq!(trace.name, None);
    }

    #[test]
    fn the_context_root_is_chosen_inside_its_own_trace() {
        // Trace A's earliest span parents a span that lives in trace B. Before the parent set was
        // per trace, that foreign span hid A's topmost span; A then fell back to its later span.
        let mut trace_a_early = span();
        trace_a_early.span_id = vec![0x21; 8];
        trace_a_early.parent_span_id = vec![0x99; 8];
        trace_a_early.attributes = vec![attribute("hyperion.session.id", string("from-a-early"))];

        let mut trace_a_late = span();
        trace_a_late.span_id = vec![0x22; 8];
        trace_a_late.parent_span_id = vec![0x77; 8];
        trace_a_late.start_time_unix_nano = 1_544_712_660_100_000_000;
        trace_a_late.attributes = vec![attribute("hyperion.session.id", string("from-a-late"))];

        let mut trace_b_parent = span();
        trace_b_parent.trace_id = vec![3; 16];
        trace_b_parent.span_id = vec![0x99; 8];
        trace_b_parent.attributes = vec![attribute("hyperion.session.id", string("from-b"))];

        let batch = normalise(
            &request(vec![trace_a_early, trace_a_late, trace_b_parent]),
            &Limits::default(),
            &NoPrice,
        );
        let trace_a = batch
            .traces
            .iter()
            .find(|trace| trace.trace_id == TRACE_HEX)
            .unwrap();
        assert!(!trace_a.has_root_span);
        assert_eq!(trace_a.session_id.as_deref(), Some("from-a-early"));
    }

    #[test]
    fn two_traces_make_two_deltas() {
        let mut other = span();
        other.trace_id = vec![4; 16];
        other.span_id = vec![5; 8];
        let batch = normalise(&request(vec![span(), other]), &Limits::default(), &NoPrice);
        assert_eq!(batch.traces.len(), 2);
        assert!(batch.traces.iter().all(|trace| trace.span_count == 1));
    }

    #[test]
    fn an_error_in_any_span_marks_the_trace() {
        let mut spans = root_with_child();
        if let Some(child) = spans.get_mut(1) {
            child.status = Some(Status {
                message: String::new(),
                code: 2,
            });
        }
        let batch = normalise(&request(spans), &Limits::default(), &NoPrice);
        assert!(batch.traces.first().unwrap().has_error);
    }

    #[test]
    fn a_json_body_decodes_and_normalises() {
        let body = br#"{"resourceSpans":[{"scopeSpans":[{"spans":[{
            "traceId":"5b8efff798038103d269b633813fc60c",
            "spanId":"eee19b7ec3c1b174",
            "name":"chat",
            "kind":3,
            "startTimeUnixNano":"1544712660000000000",
            "endTimeUnixNano":"1544712661000000000",
            "attributes":[{"key":"gen_ai.operation.name","value":{"stringValue":"chat"}}]
        }]}]}]}"#;
        let request = crate::decode(body, Encoding::Json).unwrap();
        let batch = normalise(&request, &Limits::default(), &NoPrice);
        let row = batch.spans.first().unwrap();
        assert_eq!(row.operation.as_deref(), Some("chat"));
        assert_eq!(batch.traces.first().unwrap().span_count, 1);
    }
}

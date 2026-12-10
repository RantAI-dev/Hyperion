#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "tests"
)]
//! End-to-end: a real OTLP body in, the rows the API writes out.

use hyperion_ingest::{
    Encoding, ExportTraceServiceRequest, Limits, RejectReason, SpanKind, SpanStatus, decode,
    normalise, trace_totals,
};
use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
use opentelemetry_proto::tonic::resource::v1::Resource;
use opentelemetry_proto::tonic::trace::v1::{
    ResourceSpans, ScopeSpans, Span, Status, span, status,
};
use prost::Message as _;
use serde_json::json;

const OPENAI: &str = include_str!("fixtures/openai_chat_with_tool.json");
const OPENINFERENCE: &str = include_str!("fixtures/openinference_rag.json");
const VERCEL: &str = include_str!("fixtures/vercel_ai_sdk.json");
const HALF_INVALID: &str = include_str!("fixtures/half_invalid.json");

struct NoCost;

impl hyperion_ingest::CostFn for NoCost {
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

impl hyperion_ingest::CostFn for Price {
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

fn fixture(body: &str) -> ExportTraceServiceRequest {
    decode(body.as_bytes(), Encoding::Json).expect("the fixture is valid OTLP/JSON")
}

fn text(value: &str) -> AnyValue {
    AnyValue {
        value: Some(any_value::Value::StringValue(value.to_owned())),
    }
}

fn number(value: i64) -> AnyValue {
    AnyValue {
        value: Some(any_value::Value::IntValue(value)),
    }
}

fn key_value(key: &str, value: AnyValue) -> KeyValue {
    KeyValue {
        key: key.to_owned(),
        value: Some(value),
        key_strindex: 0,
    }
}

#[test]
fn an_openai_chat_span_with_a_tool_call_becomes_rows_and_a_delta() {
    let batch = normalise(&fixture(OPENAI), &Limits::default(), &NoCost);

    assert!(batch.rejected.is_empty());
    assert_eq!(batch.spans.len(), 2);
    assert_eq!(batch.traces.len(), 1);

    let chat = &batch.spans[0];
    assert_eq!(chat.operation.as_deref(), Some("chat"));
    assert_eq!(chat.kind, SpanKind::Client);
    assert_eq!(chat.status, SpanStatus::Ok);
    assert_eq!(chat.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
    assert_eq!(chat.provider.as_deref(), Some("openai"));
    assert_eq!((chat.tokens_input, chat.tokens_output), (37, 12));
    assert_eq!(chat.cost_micro_usd, Some(120));
    assert_eq!(
        chat.input.as_deref(),
        Some("What is the weather in Jakarta?")
    );
    assert_eq!(chat.output.as_deref(), Some("Let me check the weather."));
    assert_eq!(chat.parent_span_id, None);
    assert_eq!(chat.duration_ms, Some(432));

    // A key that becomes a column is not repeated in `attributes`; the rest is kept, with the
    // resource's attributes nested under `"resource"`.
    assert!(chat.attributes.get("gen_ai.input.messages").is_none());
    assert_eq!(chat.attributes["gen_ai.request.temperature"], json!(0.2));
    assert_eq!(
        chat.attributes["resource"]["service.name"],
        json!("support-agent")
    );

    let tool = &batch.spans[1];
    assert_eq!(tool.operation.as_deref(), Some("execute_tool"));
    assert_eq!(tool.name, "execute_tool get_weather");
    assert_eq!(tool.parent_span_id.as_deref(), Some(chat.span_id.as_str()));
    assert_eq!(tool.input.as_deref(), Some(r#"{"city":"Jakarta"}"#));
    assert_eq!(tool.output.as_deref(), Some(r#"{"tempC":31}"#));
    assert_eq!(tool.model, None);

    let trace = &batch.traces[0];
    assert!(trace.has_root_span);
    assert_eq!(trace.name.as_deref(), Some("chat gpt-4o-mini"));
    assert_eq!(
        trace.input.as_deref(),
        Some("What is the weather in Jakarta?")
    );
    assert_eq!(trace.output.as_deref(), Some("Let me check the weather."));
    assert_eq!(trace.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
    assert_eq!(trace.session_id.as_deref(), Some("conv_01"));
    assert_eq!(trace.external_user_id.as_deref(), Some("user_42"));
    assert_eq!(trace.environment.as_deref(), Some("production"));
    assert_eq!(trace.tags, vec!["support", "vip"]);
    assert_eq!((trace.tokens_input, trace.tokens_output), (37, 12));
    assert_eq!(trace.cost_micro_usd, Some(120));
    assert_eq!(trace.span_count, 2);
    assert!(!trace.has_error);
    assert_eq!(trace.started_at, chat.started_at);
    assert_eq!(trace.ended_at, chat.ended_at);
    assert_eq!(trace.run_id, None);
    assert_eq!(trace.target_key, None);
}

#[test]
fn an_openinference_rag_trace_maps_agent_retriever_and_llm() {
    let batch = normalise(&fixture(OPENINFERENCE), &Limits::default(), &NoCost);

    assert!(batch.rejected.is_empty());
    assert_eq!(batch.spans.len(), 3);
    let operations: Vec<Option<&str>> = batch
        .spans
        .iter()
        .map(|row| row.operation.as_deref())
        .collect();
    assert_eq!(
        operations,
        vec![Some("invoke_agent"), Some("retrieval"), Some("chat")]
    );

    let llm = &batch.spans[2];
    assert_eq!(llm.model.as_deref(), Some("gpt-4o"));
    assert_eq!(llm.provider.as_deref(), Some("openai"));
    assert_eq!((llm.tokens_input, llm.tokens_output), (120, 40));
    assert_eq!(llm.parent_span_id.as_deref(), Some("b2b2b2b2b2b2b2b2"));

    let trace = &batch.traces[0];
    assert!(trace.has_root_span);
    assert_eq!(trace.name.as_deref(), Some("agent"));
    assert_eq!(trace.input.as_deref(), Some("How do I get a refund?"));
    assert_eq!(trace.output.as_deref(), Some("A refund takes 30 days."));
    // Only the root fills the root fields, and the agent span carried no model.
    assert_eq!(trace.model, None);
    assert_eq!(trace.session_id.as_deref(), Some("sess_rag"));
    assert_eq!(trace.external_user_id.as_deref(), Some("u_9"));
    assert_eq!(trace.environment.as_deref(), Some("staging"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (120, 40));
    assert_eq!(trace.span_count, 3);
}

#[test]
fn a_vercel_ai_sdk_span_maps_its_operation_model_and_tokens() {
    let batch = normalise(&fixture(VERCEL), &Limits::default(), &NoCost);

    assert!(batch.rejected.is_empty());
    assert_eq!(batch.spans.len(), 1);
    let row = &batch.spans[0];
    assert_eq!(row.operation.as_deref(), Some("chat"));
    assert_eq!(row.model.as_deref(), Some("gpt-4o-mini"));
    assert_eq!(row.provider.as_deref(), Some("openai"));
    assert_eq!((row.tokens_input, row.tokens_output), (10, 5));
    assert_eq!(row.input.as_deref(), Some("Summarize this paragraph."));
    assert_eq!(row.output.as_deref(), Some("A short summary."));

    let trace = &batch.traces[0];
    assert!(trace.has_root_span);
    assert_eq!(trace.name.as_deref(), Some("ai.generateText"));
    assert_eq!(trace.tokens_input, 10);
    assert_eq!(trace.tokens_output, 5);
    assert_eq!(trace.cost_micro_usd, None);
}

#[test]
fn half_a_batch_of_invalid_spans_is_rejected_without_losing_the_rest() {
    let batch = normalise(&fixture(HALF_INVALID), &Limits::default(), &NoCost);

    assert_eq!(batch.spans.len(), 3);
    assert_eq!(batch.traces.len(), 1);
    let reasons: Vec<RejectReason> = batch.rejected.iter().map(|item| item.reason).collect();
    assert_eq!(
        reasons,
        vec![
            RejectReason::InvalidTraceId,
            RejectReason::InvalidSpanId,
            RejectReason::EndBeforeStart,
        ]
    );
    assert_eq!(
        batch.rejected[0].trace_id.as_deref(),
        Some("2222222222222222")
    );
    assert_eq!(
        batch.rejected[1].span_id.as_deref(),
        Some("0000000000000000")
    );
    assert_eq!(batch.traces[0].span_count, 3);
}

#[test]
fn spans_beyond_the_limit_are_rejected_as_excess() {
    let limits = Limits {
        max_spans: 2,
        ..Limits::default()
    };
    let batch = normalise(&fixture(HALF_INVALID), &limits, &NoCost);

    assert_eq!(batch.spans.len(), 1);
    assert_eq!(batch.rejected.len(), 5);
    assert_eq!(
        batch.rejected[0].reason,
        RejectReason::InvalidTraceId,
        "the second span is validated before the limit is hit"
    );
    assert!(
        batch.rejected[1..]
            .iter()
            .all(|item| item.reason == RejectReason::TooManySpans)
    );
}

fn protobuf_body() -> Vec<u8> {
    let request = ExportTraceServiceRequest {
        resource_spans: vec![ResourceSpans {
            resource: Some(Resource {
                attributes: vec![key_value("service.name", text("protobuf-agent"))],
                dropped_attributes_count: 0,
                entity_refs: Vec::new(),
            }),
            scope_spans: vec![ScopeSpans {
                scope: None,
                spans: vec![Span {
                    trace_id: vec![0xab; 16],
                    span_id: vec![0xcd; 8],
                    trace_state: String::new(),
                    parent_span_id: Vec::new(),
                    flags: 0,
                    name: "generate".to_owned(),
                    kind: span::SpanKind::Client as i32,
                    start_time_unix_nano: 1_544_712_660_000_000_000,
                    end_time_unix_nano: 1_544_712_661_000_000_000,
                    attributes: vec![
                        key_value("gen_ai.operation.name", text("chat")),
                        key_value("gen_ai.request.model", text("claude-sonnet-4")),
                        key_value("gen_ai.provider.name", text("anthropic")),
                        key_value("gen_ai.usage.input_tokens", number(21)),
                        key_value("gen_ai.usage.output_tokens", number(34)),
                    ],
                    dropped_attributes_count: 0,
                    events: Vec::new(),
                    dropped_events_count: 0,
                    links: Vec::new(),
                    dropped_links_count: 0,
                    status: Some(Status {
                        message: String::new(),
                        code: status::StatusCode::Ok as i32,
                    }),
                }],
                schema_url: String::new(),
            }],
            schema_url: String::new(),
        }],
    };
    request.encode_to_vec()
}

#[test]
fn a_protobuf_body_built_with_prost_decodes_and_normalises() {
    let body = protobuf_body();
    let request = decode(&body, Encoding::Protobuf).expect("the protobuf body decodes");
    let batch = normalise(&request, &Limits::default(), &Price(500));

    assert!(batch.rejected.is_empty());
    let row = &batch.spans[0];
    assert_eq!(row.trace_id, "abababababababababababababababab");
    assert_eq!(row.span_id, "cdcdcdcdcdcdcdcd");
    assert_eq!(row.operation.as_deref(), Some("chat"));
    assert_eq!(row.model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(row.provider.as_deref(), Some("anthropic"));
    assert_eq!((row.tokens_input, row.tokens_output), (21, 34));
    assert_eq!(
        row.cost_micro_usd,
        Some(500),
        "the cost function priced the call"
    );
    assert_eq!(row.status, SpanStatus::Ok);

    let trace = &batch.traces[0];
    assert!(trace.has_root_span);
    assert_eq!(trace.model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(trace.cost_micro_usd, Some(500));
    assert_eq!(trace.span_count, 1);
}

#[test]
fn trace_totals_applies_the_leaf_usage_rule_to_stored_rows() {
    let body = r#"{"resourceSpans":[{"scopeSpans":[{"spans":[
        {"traceId":"4bf92f3577b34da6a3ce929d0e0e4736","spanId":"0000000000000001",
         "name":"root","startTimeUnixNano":"1733833926000000000",
         "endTimeUnixNano":"1733833927000000000","attributes":[
            {"key":"gen_ai.usage.input_tokens","value":{"intValue":"100"}},
            {"key":"gen_ai.usage.output_tokens","value":{"intValue":"100"}}]},
        {"traceId":"4bf92f3577b34da6a3ce929d0e0e4736","spanId":"0000000000000002",
         "parentSpanId":"0000000000000001","name":"child",
         "startTimeUnixNano":"1733833926100000000",
         "endTimeUnixNano":"1733833926200000000","attributes":[
            {"key":"gen_ai.usage.input_tokens","value":{"intValue":"50"}},
            {"key":"gen_ai.usage.output_tokens","value":{"intValue":"60"}}]}
    ]}]}]}"#;
    let request = decode(body.as_bytes(), Encoding::Json).expect("valid OTLP/JSON");
    let batch = normalise(&request, &Limits::default(), &NoCost);
    let totals = trace_totals(&batch.spans);
    assert_eq!(totals.tokens_input, 50);
    assert_eq!(totals.tokens_output, 60);
    assert_eq!(totals.cost_micro_usd, None);
    assert!(
        totals.is_cost_partial,
        "tokens without a price are a lower bound"
    );
    assert_eq!(batch.traces[0].tokens_input, 50);
}

#[test]
fn a_malformed_body_is_an_error() {
    assert!(decode(b"{\"resourceSpans\": [", Encoding::Json).is_err());
    assert!(decode(&[0x0f, 0xff], Encoding::Protobuf).is_err());
    assert!(decode(b"", Encoding::Json).is_err());
}

/// A deterministic SplitMix64, so a failure reproduces on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let length = usize::try_from(self.next() % max_len as u64).unwrap_or(0);
        (0..length).map(|_| (self.next() >> 24) as u8).collect()
    }
}

#[test]
fn mutating_a_valid_body_never_panics_decode_or_normalise() {
    let valid = OPENAI.as_bytes();
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    for _ in 0..2000 {
        // A one-byte mutation keeps most bodies close enough to the fixture that they reach the
        // normaliser, which is where a bad index or a broken assumption would panic.
        let mut body = valid.to_vec();
        let index = usize::try_from(rng.next() % body.len() as u64).unwrap_or(0);
        match rng.next() % 3 {
            0 => {
                let bit = 1u8 << (rng.next() % 8);
                if let Some(byte) = body.get_mut(index) {
                    *byte ^= bit;
                }
            }
            1 => {
                body.remove(index);
            }
            _ => {
                let byte = body[index];
                body.insert(index, byte);
            }
        }
        if let Ok(request) = decode(&body, Encoding::Json) {
            let _ = normalise(&request, &Limits::default(), &NoCost);
        }
    }
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = Rng(0x5eed_1234_abcd_0002);
    for round in 0..2000 {
        let body = rng.bytes(256);
        // JSON is a text protocol, so random bytes almost never form a document. When they do,
        // the rest of the pipeline still has to cope.
        if let Ok(request) = decode(&body, Encoding::Json) {
            let batch = normalise(&request, &Limits::default(), &NoCost);
            assert_eq!(batch.spans.len(), 0, "round {round}");
        }
        // The protobuf wire format has no checksum and skips unknown fields, so some random
        // bodies are syntactically valid messages. Either answer is fine; a panic is not.
        if let Ok(request) = decode(&body, Encoding::Protobuf) {
            let _ = normalise(&request, &Limits::default(), &NoCost);
        }
    }
}

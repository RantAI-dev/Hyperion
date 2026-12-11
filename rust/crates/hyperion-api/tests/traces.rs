#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! OTLP ingest, the trace explorer, sessions, trace-to-case, feedback and online evaluators.

mod common;

use axum::http::{StatusCode, header};
use chrono::Utc;
use common::{Auth, TestApp, id_of};
use hyperion_api::auth::embed::EmbedClaims;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
use opentelemetry_proto::tonic::trace::v1::{ResourceSpans, ScopeSpans, Span};
use prost::Message as _;
use serde_json::{Value, json};
use uuid::Uuid;

const START_NANOS: u64 = 1_735_689_600_000_000_000;
const DURATION_NANOS: u64 = 500_000_000;

struct Setup {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    key: String,
    read_only_key: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let key = app.create_api_key(&cookie, &project_id, &["ingest"]).await;
    let read_only_key = app.create_api_key(&cookie, &project_id, &["read"]).await;
    Setup {
        app,
        cookie,
        org_id,
        project_id,
        key,
        read_only_key,
    }
}

fn attribute_string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

fn attribute_int(key: &str, value: i64) -> Value {
    json!({"key": key, "value": {"intValue": value.to_string()}})
}

/// One trace with a root span and a child that carries the token usage.
fn json_export(trace_id: &str, name: &str, input: &str, output: &str, session_id: &str) -> Vec<u8> {
    let root_span = "1111111111111111";
    let child_span = "2222222222222222";
    let body = json!({
        "resourceSpans": [{
            "resource": {"attributes": [attribute_string("service.name", "support-bot")]},
            "scopeSpans": [{"spans": [
                {
                    "traceId": trace_id,
                    "spanId": root_span,
                    "name": name,
                    "startTimeUnixNano": START_NANOS.to_string(),
                    "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
                    "attributes": [
                        attribute_string("hyperion.input", input),
                        attribute_string("hyperion.output", output),
                        attribute_string("hyperion.session.id", session_id),
                        attribute_string("hyperion.user.id", "user-1"),
                        attribute_string("gen_ai.request.model", "gpt-4o-mini"),
                    ],
                },
                {
                    "traceId": trace_id,
                    "spanId": child_span,
                    "parentSpanId": root_span,
                    "name": "llm-call",
                    "startTimeUnixNano": (START_NANOS + 10_000_000).to_string(),
                    "endTimeUnixNano": (START_NANOS + 400_000_000).to_string(),
                    "attributes": [
                        attribute_string("gen_ai.request.model", "gpt-4o-mini"),
                        attribute_int("gen_ai.usage.input_tokens", 5),
                        attribute_int("gen_ai.usage.output_tokens", 7),
                    ],
                }
            ]}]
        }]
    });
    body.to_string().into_bytes()
}

/// One root span with its own usage, for a concurrent ingest of a shared trace.
fn single_span_export(trace_id: &str, span_id: &str, tokens_in: i64, tokens_out: i64) -> Vec<u8> {
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": span_id,
            "name": "chat",
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "attributes": [
                attribute_string("hyperion.input", "shared trace"),
                attribute_string("gen_ai.request.model", "gpt-4o-mini"),
                attribute_int("gen_ai.usage.input_tokens", tokens_in),
                attribute_int("gen_ai.usage.output_tokens", tokens_out),
            ],
        }]}]}]
    });
    body.to_string().into_bytes()
}

fn json_headers() -> [(&'static str, &'static str); 1] {
    [(header::CONTENT_TYPE.as_str(), "application/json")]
}

async fn export(setup: &Setup, trace_id: &str, name: &str, input: &str) -> common::Reply {
    setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            json_export(trace_id, name, input, "an answer", "sess-1"),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await
}

#[tokio::test]
async fn a_json_export_round_trips_into_a_trace_with_spans() {
    let setup = setup().await;
    let trace_id = "aabbccddeeff00112233445566778899";
    let exported = export(&setup, trace_id, "chat", "hello there").await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);
    assert_eq!(
        exported.header(header::CONTENT_TYPE),
        Some("application/json")
    );

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["traceId"], trace_id);
    assert_eq!(body["name"], "chat");
    assert_eq!(body["input"], "hello there");
    assert_eq!(body["output"], "an answer");
    assert_eq!(body["sessionId"], "sess-1");
    assert_eq!(body["externalUserId"], "user-1");
    assert_eq!(body["spanCount"], 2);
    assert_eq!(body["tokensInput"], 5);
    assert_eq!(body["tokensOutput"], 7);
    assert!(body["costMicroUsd"].as_i64().unwrap() > 0);
    assert_eq!(body["isCostPartial"], false);
    assert_eq!(body["durationMs"], 500);
    let spans = body["spans"].as_array().unwrap();
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0]["spanId"], "1111111111111111");
    assert_eq!(spans[0]["parentSpanId"], Value::Null);
    assert_eq!(spans[1]["spanId"], "2222222222222222");
    assert_eq!(spans[1]["parentSpanId"], "1111111111111111");
    assert_eq!(spans[1]["tokensInput"], 5);
    assert_eq!(body["scores"].as_array().unwrap().len(), 0);
    assert_eq!(body["feedback"].as_array().unwrap().len(), 0);

    // The same response is reachable by the row id.
    let by_row = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/{}",
                setup.project_id,
                body["id"].as_str().unwrap()
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(by_row.status, StatusCode::OK);
    assert_eq!(by_row.json()["traceId"], trace_id);

    setup.app.shutdown().await;
}

/// One model-call span with a GenAI user message and, when `answer` is set, an assistant message.
fn derived_span_export(
    trace_id: &str,
    span_id: &str,
    parent: Option<&str>,
    start: u64,
    end: u64,
    question: &str,
    answer: Option<&str>,
) -> Vec<u8> {
    let mut attributes = vec![
        attribute_string("gen_ai.operation.name", "chat"),
        attribute_string(
            "gen_ai.input.messages",
            &json!([{"role": "user", "parts": [{"type": "text", "content": question}]}])
                .to_string(),
        ),
    ];
    if let Some(answer) = answer {
        attributes.push(attribute_string(
            "gen_ai.output.messages",
            &json!([{"role": "assistant", "parts": [{"type": "text", "content": answer}]}])
                .to_string(),
        ));
    }
    let mut span = json!({
        "traceId": trace_id,
        "spanId": span_id,
        "name": "chat",
        "kind": 3,
        "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": end.to_string(),
        "attributes": attributes,
    });
    // A derived candidate is never a root: root text would be explicit.
    span["parentSpanId"] = json!(parent.unwrap_or("9999999999999999"));
    json!({"resourceSpans": [{"scopeSpans": [{"spans": [span]}]}]})
        .to_string()
        .into_bytes()
}

async fn ingest(setup: &Setup, body: Vec<u8>) {
    let reply = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body,
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

async fn load_trace(setup: &Setup, trace_id: &str) -> Value {
    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()
}

#[tokio::test]
async fn a_later_derived_answer_replaces_an_intermediate_one() {
    let setup = setup().await;
    let trace_id = "aabbccddeeff00112233445566778801";
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "aaaa111122223333",
            None,
            START_NANOS,
            START_NANOS + DURATION_NANOS,
            "the question",
            Some("Let me look that up"),
        ),
    )
    .await;
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "bbbb111122223333",
            None,
            START_NANOS + DURATION_NANOS * 2,
            START_NANOS + DURATION_NANOS * 3,
            "the question",
            Some("the final answer"),
        ),
    )
    .await;

    let body = load_trace(&setup, trace_id).await;
    assert_eq!(body["output"], "the final answer");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_final_derived_answer_stays_when_an_earlier_export_arrives_later() {
    let setup = setup().await;
    let trace_id = "aabbccddeeff00112233445566778802";
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "bbbb111122223333",
            None,
            START_NANOS + DURATION_NANOS * 2,
            START_NANOS + DURATION_NANOS * 3,
            "the question",
            Some("the final answer"),
        ),
    )
    .await;
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "aaaa111122223333",
            None,
            START_NANOS,
            START_NANOS + DURATION_NANOS,
            "the question",
            Some("Let me look that up"),
        ),
    )
    .await;

    let body = load_trace(&setup, trace_id).await;
    assert_eq!(body["output"], "the final answer");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_earlier_derived_question_wins_when_its_export_arrives_later() {
    let setup = setup().await;
    let trace_id = "aabbccddeeff00112233445566778803";
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "bbbb111122223333",
            None,
            START_NANOS + DURATION_NANOS * 2,
            START_NANOS + DURATION_NANOS * 3,
            "the later question",
            None,
        ),
    )
    .await;
    ingest(
        &setup,
        derived_span_export(
            trace_id,
            "aaaa111122223333",
            None,
            START_NANOS,
            START_NANOS + DURATION_NANOS,
            "the earlier question",
            None,
        ),
    )
    .await;

    let body = load_trace(&setup, trace_id).await;
    assert_eq!(body["input"], "the earlier question");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn explicit_root_text_beats_derived_text_in_either_order() {
    let setup = setup().await;

    // Derived first, explicit root second.
    let derived_first = "aabbccddeeff00112233445566778804";
    ingest(
        &setup,
        derived_span_export(
            derived_first,
            "aaaa111122223333",
            None,
            START_NANOS,
            START_NANOS + DURATION_NANOS,
            "derived question",
            Some("derived answer"),
        ),
    )
    .await;
    ingest(
        &setup,
        json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": derived_first,
            "spanId": "1111111111111111",
            "name": "agent",
            "startTimeUnixNano": (START_NANOS + DURATION_NANOS * 4).to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS * 5).to_string(),
            "attributes": [
                attribute_string("hyperion.input", "explicit question"),
                attribute_string("hyperion.output", "explicit answer"),
            ],
        }]}]}]})
        .to_string()
        .into_bytes(),
    )
    .await;
    let body = load_trace(&setup, derived_first).await;
    assert_eq!(body["input"], "explicit question");
    assert_eq!(body["output"], "explicit answer");

    // Explicit root first, a later-ending derived candidate second.
    let explicit_first = "aabbccddeeff00112233445566778805";
    ingest(
        &setup,
        json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": explicit_first,
            "spanId": "1111111111111111",
            "name": "agent",
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "attributes": [
                attribute_string("hyperion.input", "explicit question"),
                attribute_string("hyperion.output", "explicit answer"),
            ],
        }]}]}]})
        .to_string()
        .into_bytes(),
    )
    .await;
    ingest(
        &setup,
        derived_span_export(
            explicit_first,
            "aaaa111122223333",
            Some("1111111111111111"),
            START_NANOS + DURATION_NANOS * 2,
            START_NANOS + DURATION_NANOS * 3,
            "derived question",
            Some("derived answer"),
        ),
    )
    .await;
    let body = load_trace(&setup, explicit_first).await;
    assert_eq!(body["input"], "explicit question");
    assert_eq!(body["output"], "explicit answer");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_root_that_arrives_later_replaces_derived_trace_text() {
    let setup = setup().await;
    let trace_id = "aabbccddeeff00112233445566778898";

    let derived = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "aaaa111122223333",
            "parentSpanId": "9999999999999999",
            "name": "chat",
            "kind": 3,
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "attributes": [
                attribute_string("gen_ai.operation.name", "chat"),
                attribute_string(
                    "gen_ai.input.messages",
                    r#"[{"role":"user","parts":[{"type":"text","content":"derived question"}]}]"#,
                ),
                attribute_string(
                    "gen_ai.output.messages",
                    r#"[{"role":"assistant","parts":[{"type":"text","content":"derived answer"}]}]"#,
                ),
            ],
        }]}]}]
    });
    let first = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            derived.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);

    let loaded = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(loaded.status, StatusCode::OK, "{}", loaded.body);
    let body = loaded.json();
    assert_eq!(body["input"], "derived question");
    assert_eq!(body["output"], "derived answer");
    assert_eq!(body["sessionId"], Value::Null);

    // The root arrives in a later batch and is explicit, so it replaces what was derived.
    let explicit = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "1111111111111111",
            "name": "agent",
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "attributes": [
                attribute_string("hyperion.input", "explicit question"),
                attribute_string("hyperion.output", "explicit answer"),
                attribute_string("hyperion.session.id", "sess-late"),
            ],
        }]}]}]
    });
    let second = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            explicit.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);

    // A later child-only batch is derived text and must not overwrite the explicit root.
    let later = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "bbbb111122223333",
            "parentSpanId": "1111111111111111",
            "name": "chat",
            "kind": 3,
            "startTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS * 2).to_string(),
            "attributes": [
                attribute_string("gen_ai.operation.name", "chat"),
                attribute_string(
                    "gen_ai.input.messages",
                    r#"[{"role":"user","parts":[{"type":"text","content":"late derived question"}]}]"#,
                ),
                attribute_string(
                    "gen_ai.output.messages",
                    r#"[{"role":"assistant","parts":[{"type":"text","content":"late derived answer"}]}]"#,
                ),
            ],
        }]}]}]
    });
    let third = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            later.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(third.status, StatusCode::OK, "{}", third.body);

    let final_reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(final_reply.status, StatusCode::OK, "{}", final_reply.body);
    let final_body = final_reply.json();
    assert_eq!(final_body["input"], "explicit question");
    assert_eq!(final_body["output"], "explicit answer");
    assert_eq!(final_body["sessionId"], "sess-late");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_protobuf_export_is_answered_in_protobuf() {
    let setup = setup().await;
    let trace_id = hex::decode("00112233445566778899aabbccddeeff").unwrap();
    let span_id = hex::decode("1111222233334444").unwrap();
    let request = ExportTraceServiceRequest {
        resource_spans: vec![ResourceSpans {
            resource: None,
            scope_spans: vec![ScopeSpans {
                scope: None,
                schema_url: String::new(),
                spans: vec![Span {
                    trace_id,
                    span_id,
                    parent_span_id: Vec::new(),
                    name: "proto-root".to_owned(),
                    kind: 1,
                    start_time_unix_nano: START_NANOS,
                    end_time_unix_nano: START_NANOS + DURATION_NANOS,
                    attributes: vec![
                        KeyValue {
                            key: "hyperion.input".to_owned(),
                            value: Some(AnyValue {
                                value: Some(any_value::Value::StringValue(
                                    "proto hello".to_owned(),
                                )),
                            }),
                            ..KeyValue::default()
                        },
                        KeyValue {
                            key: "gen_ai.request.model".to_owned(),
                            value: Some(AnyValue {
                                value: Some(any_value::Value::StringValue(
                                    "gpt-4o-mini".to_owned(),
                                )),
                            }),
                            ..KeyValue::default()
                        },
                    ],
                    ..Span::default()
                }],
            }],
            schema_url: String::new(),
        }],
    };
    let body = request.encode_to_vec();
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body,
            Auth::Bearer(&setup.key),
            &[(header::CONTENT_TYPE.as_str(), "application/x-protobuf")],
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);
    assert_eq!(
        exported.header(header::CONTENT_TYPE),
        Some("application/x-protobuf")
    );

    let reply = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/00112233445566778899aabbccddeeff",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["name"], "proto-root");
    assert_eq!(body["input"], "proto hello");
    assert_eq!(body["spans"].as_array().unwrap().len(), 1);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn project_redaction_scrubs_ingested_text_and_feedback() {
    let setup = setup().await;
    let clean_trace = "aa000000000000000000000000000001";
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            json_export(
                clean_trace,
                "chat",
                "mail ada@example.com",
                "call +628123456789",
                "sess-1",
            ),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);
    let clean = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{clean_trace}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(clean.json()["input"], "mail ada@example.com");
    assert_eq!(clean.json()["output"], "call +628123456789");

    let patched = setup
        .app
        .patch(
            &format!("/v1/projects/{}", setup.project_id),
            json!({"settings": {"redaction": {"kinds": ["email", "phone"]}}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);

    let trace_id = "bb000000000000000000000000000002";
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "9999999999999999",
            "name": "chat",
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
            "status": {"code": 2, "message": "failed for ada@example.com"},
            "attributes": [
                attribute_string("hyperion.input", "mail ada@example.com"),
                attribute_string("hyperion.output", "call +628123456789"),
                attribute_string("contact", "ada@example.com / +628123456789"),
                {"key": "nested", "value": {"kvlistValue": {"values": [
                    {"key": "deep", "value": {"stringValue": "ada@example.com"}}
                ]}}}
            ],
            "events": [{
                "name": "note",
                "timeUnixNano": START_NANOS.to_string(),
                "attributes": [attribute_string("detail", "+628123456789")]
            }]
        }]}]}]
    });
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["input"], "mail [REDACTED:email]");
    assert_eq!(body["output"], "call [REDACTED:phone]");
    let span = &body["spans"][0];
    assert_eq!(span["statusMessage"], "failed for [REDACTED:email]");
    assert_eq!(span["input"], "mail [REDACTED:email]");
    assert_eq!(span["output"], "call [REDACTED:phone]");
    assert_eq!(
        span["attributes"]["contact"],
        "[REDACTED:email] / [REDACTED:phone]"
    );
    assert_eq!(span["attributes"]["nested"]["deep"], "[REDACTED:email]");
    assert_eq!(
        span["events"][0]["attributes"]["detail"],
        "[REDACTED:phone]"
    );

    let feedback = setup
        .app
        .post(
            &format!("/v1/projects/{}/feedback", setup.project_id),
            json!({"traceId": trace_id, "value": 1, "comment": "mail ada@example.com"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::CREATED, "{}", feedback.body);
    assert_eq!(feedback.json()["comment"], "mail [REDACTED:email]");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn project_redaction_rejects_an_unknown_kind() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;

    let rejected = app
        .patch(
            &format!("/v1/projects/{project_id}"),
            json!({"settings": {"redaction": {"kinds": ["email", "card"]}}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        rejected.status,
        StatusCode::BAD_REQUEST,
        "{}",
        rejected.body
    );
    assert_eq!(rejected.code(), "invalid_request");
    let errors = rejected.json()["error"]["errors"].clone();
    assert_eq!(errors[0]["field"], "/settings/redaction/kinds/1");

    // The same request with only real kinds is accepted, so the field error is the only change.
    let accepted = app
        .patch(
            &format!("/v1/projects/{project_id}"),
            json!({"settings": {"redaction": {"kinds": ["email", "credit_card"]}}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.body);
    assert_eq!(
        accepted.json()["settings"]["redaction"]["kinds"],
        json!(["email", "credit_card"])
    );

    // A repeated kind is stored once, in the position it first appeared: the stored list is what
    // redaction reads, so a repeat must not be saved as a second pass over the same text.
    let repeated = app
        .patch(
            &format!("/v1/projects/{project_id}"),
            json!({"settings": {"redaction": {"kinds": ["phone", "email", "phone"]}}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(repeated.status, StatusCode::OK, "{}", repeated.body);
    assert_eq!(
        repeated.json()["settings"]["redaction"]["kinds"],
        json!(["phone", "email"])
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_gzip_export_is_decompressed_within_the_limit() {
    let setup = setup().await;
    let body = include_bytes!("fixtures/otlp_trace.json.gz").to_vec();
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body,
            Auth::Bearer(&setup.key),
            &[
                (header::CONTENT_TYPE.as_str(), "application/json"),
                (header::CONTENT_ENCODING.as_str(), "gzip"),
            ],
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);

    let reply = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/9f8e7d6c5b4a39281706f5e4d3c2b1a0",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["input"], "from gzip");
    assert_eq!(reply.json()["tokensInput"], 3);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn concurrent_exports_of_one_trace_keep_both_spans_totals() {
    let setup = setup().await;
    let headers = json_headers();
    // Several rounds catch both the fresh-trace insert race and the update/totals race.
    for round in 0..10_u32 {
        let trace_id = format!("abcdef00112233445566778899aa{round:04x}");
        let first_span = format!("{:016x}", round * 2 + 1);
        let second_span = format!("{:016x}", round * 2 + 2);
        let (first, second) = tokio::join!(
            setup.app.send_bytes(
                axum::http::Method::POST,
                "/otlp/v1/traces",
                single_span_export(&trace_id, &first_span, 3, 2),
                Auth::Bearer(&setup.key),
                &headers,
            ),
            setup.app.send_bytes(
                axum::http::Method::POST,
                "/otlp/v1/traces",
                single_span_export(&trace_id, &second_span, 5, 4),
                Auth::Bearer(&setup.key),
                &headers,
            ),
        );
        assert_eq!(
            first.status,
            StatusCode::OK,
            "round {round}: {}",
            first.body
        );
        assert_eq!(
            second.status,
            StatusCode::OK,
            "round {round}: {}",
            second.body
        );

        let reply = setup
            .app
            .get(
                &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
                Auth::Cookie(&setup.cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let body = reply.json();
        assert_eq!(
            body["spans"].as_array().unwrap().len(),
            2,
            "round {round}: {}",
            reply.body
        );
        assert_eq!(body["tokensInput"], 8, "round {round}: {}", reply.body);
        assert_eq!(body["tokensOutput"], 6, "round {round}: {}", reply.body);
    }

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_retried_export_does_not_duplicate_spans() {
    let setup = setup().await;
    let trace_id = "11223344556677889900aabbccddeeff";
    assert_eq!(
        export(&setup, trace_id, "chat", "twice").await.status,
        StatusCode::OK
    );
    assert_eq!(
        export(&setup, trace_id, "chat", "twice").await.status,
        StatusCode::OK
    );
    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.json()["spans"].as_array().unwrap().len(), 2);
    assert_eq!(reply.json()["spanCount"], 2);
    assert_eq!(reply.json()["tokensInput"], 5);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_export_needs_the_ingest_scope_and_a_known_content_type() {
    let setup = setup().await;
    let trace_id = "223344556677889900aabbccddeeff00";
    let body = json_export(trace_id, "chat", "hello", "answer", "sess-1");

    let no_scope = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body.clone(),
            Auth::Bearer(&setup.read_only_key),
            &json_headers(),
        )
        .await;
    assert_eq!(no_scope.status, StatusCode::FORBIDDEN);
    assert_eq!(no_scope.code(), "permission_denied");

    let wrong_type = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body,
            Auth::Bearer(&setup.key),
            &[(header::CONTENT_TYPE.as_str(), "text/plain")],
        )
        .await;
    assert_eq!(wrong_type.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(wrong_type.code(), "unsupported_media_type");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_span_records_the_prompt_it_used_and_traces_filter_by_it() {
    let setup = setup().await;
    let export_prompt = |trace_id: &'static str, key: &'static str, version: Value| {
        let body = json!({
            "resourceSpans": [{"scopeSpans": [{"spans": [{
                "traceId": trace_id,
                "spanId": "3333333333333333",
                "name": "llm-call",
                "startTimeUnixNano": START_NANOS.to_string(),
                "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
                "attributes": [
                    attribute_string("hyperion.prompt.key", key),
                    {"key": "hyperion.prompt.version", "value": version},
                ],
            }]}]}]
        });
        let app = &setup.app;
        let key_ref = &setup.key;
        async move {
            app.send_bytes(
                axum::http::Method::POST,
                "/otlp/v1/traces",
                body.to_string().into_bytes(),
                Auth::Bearer(key_ref),
                &json_headers(),
            )
            .await
        }
    };

    let by_int = export_prompt(
        "aabbccddeeff00112233445566778811",
        "support-reply",
        json!({"intValue": "2"}),
    )
    .await;
    assert_eq!(by_int.status, StatusCode::OK, "{}", by_int.body);
    let by_string = export_prompt(
        "aabbccddeeff00112233445566778822",
        "support-reply",
        json!({"stringValue": "3"}),
    )
    .await;
    assert_eq!(by_string.status, StatusCode::OK, "{}", by_string.body);
    let other = export_prompt(
        "aabbccddeeff00112233445566778833",
        "summary",
        json!({"intValue": "2"}),
    )
    .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);
    // A version that is not a positive integer is ignored, not an ingest error.
    let invalid = export_prompt(
        "aabbccddeeff00112233445566778844",
        "support-reply",
        json!({"stringValue": "latest"}),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::OK, "{}", invalid.body);

    let detail = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/aabbccddeeff00112233445566778811",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.json()["spans"][0]["promptKey"], "support-reply");
    assert_eq!(detail.json()["spans"][0]["promptVersion"], 2);

    let ignored = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/aabbccddeeff00112233445566778844",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(ignored.status, StatusCode::OK, "{}", ignored.body);
    assert_eq!(ignored.json()["spans"][0]["promptKey"], "support-reply");
    assert_eq!(ignored.json()["spans"][0]["promptVersion"], Value::Null);

    let by_key = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces?promptKey=support-reply",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(by_key.status, StatusCode::OK, "{}", by_key.body);
    assert_eq!(by_key.json()["data"].as_array().unwrap().len(), 3);

    let by_version = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces?promptKey=support-reply&promptVersion=2",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(by_version.status, StatusCode::OK, "{}", by_version.body);
    let found = by_version.json();
    assert_eq!(found["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        found["data"][0]["traceId"],
        "aabbccddeeff00112233445566778811"
    );

    // A version always names its key: on its own it could only mean "any prompt".
    let version_only = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces?promptVersion=2", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(version_only.status, StatusCode::BAD_REQUEST);
    assert_eq!(version_only.code(), "invalid_request");
    assert_eq!(
        version_only.json().pointer("/error/errors/0/field"),
        Some(&json!("promptVersion"))
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_trace_list_filters_and_pages() {
    let setup = setup().await;
    for (trace_id, name) in [
        ("3344556677889900aabbccddeeff0011", "needle one"),
        ("44556677889900aabbccddeeff001122", "other two"),
        ("556677889900aabbccddeeff00112233", "other three"),
    ] {
        let reply = export(&setup, trace_id, name, "same input").await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    let first = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces?limit=1", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let body = first.json();
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    let cursor = body["nextCursor"].as_str().unwrap().to_owned();
    let second = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces?limit=1&cursor={cursor}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.json()["data"].as_array().unwrap().len(), 1);
    assert_ne!(second.json()["data"][0]["id"], body["data"][0]["id"]);

    let search = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces?q=needle", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(search.json()["data"].as_array().unwrap().len(), 1);
    assert_eq!(search.json()["data"][0]["name"], "needle one");

    let errored = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces?status=error", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(errored.json()["data"].as_array().unwrap().len(), 0);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn sessions_group_traces_and_list_their_order() {
    let setup = setup().await;
    for trace_id in [
        "6677889900aabbccddeeff0011223344",
        "77889900aabbccddeeff001122334455",
    ] {
        assert_eq!(
            export(&setup, trace_id, "chat", "hello").await.status,
            StatusCode::OK
        );
    }
    let sessions = setup
        .app
        .get(
            &format!("/v1/projects/{}/sessions", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(sessions.status, StatusCode::OK, "{}", sessions.body);
    let data = sessions.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["sessionId"], "sess-1");
    assert_eq!(data[0]["traceCount"], 2);
    assert_eq!(data[0]["externalUserId"], "user-1");

    let detail = setup
        .app
        .get(
            &format!("/v1/projects/{}/sessions/sess-1", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.json()["data"].as_array().unwrap().len(), 2);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_trace_becomes_a_case_and_negative_feedback_is_queued() {
    let setup = setup().await;
    let target_id = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "agent")
        .await;
    let suite_id = setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            "from-traces",
            "agent",
            Some(&target_id),
            &["manual"],
            None,
        )
        .await;
    let trace_id = "889900aabbccddeeff00112233445566";
    assert_eq!(
        export(&setup, trace_id, "refund-question", "Refund question")
            .await
            .status,
        StatusCode::OK
    );

    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/traces/{trace_id}/cases", setup.project_id),
            json!({"suiteId": suite_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let case = created.json();
    assert_eq!(case["sourceTraceId"], trace_id);
    assert_eq!(case["key"], "refund-question");
    assert_eq!(case["spec"]["input"], "Refund question");
    assert_eq!(case["spec"]["expected"], "an answer");

    let feedback = setup
        .app
        .post(
            &format!("/v1/projects/{}/feedback", setup.project_id),
            json!({"traceId": trace_id, "value": -1, "comment": "wrong tone"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::CREATED, "{}", feedback.body);
    assert_eq!(feedback.json()["value"], -1);

    let mut tx = setup.app.tenant(&setup.org_id).await;
    let queue_count: i64 = sqlx::query_scalar(
        "select count(*)::bigint from annotation_items where org_id = $1 and trace_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let origin: Value = sqlx::query_scalar(
        "select origin from annotation_items where org_id = $1 and trace_id = $2 limit 1",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(queue_count, 1);
    assert_eq!(origin["reason"], "feedback");

    // The queue the thumbs-down created asks the default review questions.
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let (name, description, rubric): (String, String, Value) = sqlx::query_as(
        "select name, description, rubric from annotation_queues
         where org_id = $1 and project_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(Uuid::parse_str(&setup.project_id).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(name, "Production review");
    assert_eq!(
        description,
        "Answers users marked as unhelpful, and samples flagged by online evaluators."
    );
    assert_eq!(rubric.as_array().unwrap().len(), 3, "{rubric}");
    assert_eq!(rubric[2]["key"], "failure");

    let with_feedback = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces?hasFeedback=true", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(with_feedback.json()["data"].as_array().unwrap().len(), 1);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn feedback_queues_one_webhook_job_per_subscribed_webhook() {
    let setup = setup().await;
    let trace_id = "dd00112233445566778899aabbccddee";
    assert_eq!(
        export(&setup, trace_id, "chat", "hello").await.status,
        StatusCode::OK
    );

    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/webhooks", setup.project_id),
            json!({
                "url": "https://example.com/hook",
                "eventTypes": ["feedback.received"]
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let webhook_id = id_of(&created.json(), "/webhook/id");

    let feedback = setup
        .app
        .post(
            &format!("/v1/projects/{}/feedback", setup.project_id),
            json!({"traceId": trace_id, "value": 1}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::CREATED, "{}", feedback.body);
    let feedback_id = id_of(&feedback.json(), "/id");

    let mut tx = setup.app.tenant(&setup.org_id).await;
    let jobs: Vec<(Value, String)> = sqlx::query_as(
        "select payload, dedupe_key from jobs where org_id = $1 and kind = 'webhook'",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(jobs.len(), 1);
    let (payload, dedupe) = &jobs[0];
    assert_eq!(payload["webhookId"], webhook_id);
    assert_eq!(payload["eventType"], "feedback.received");
    assert_eq!(payload["data"]["feedbackId"], feedback_id);
    let event_id = payload["eventId"].as_str().unwrap();
    assert!(Uuid::parse_str(event_id).is_ok());
    assert_eq!(dedupe, &format!("webhook:{webhook_id}:{event_id}"));
    let occurred_at = payload["occurredAt"].as_str().unwrap();
    let parsed = chrono::DateTime::parse_from_rfc3339(occurred_at).unwrap();
    assert_eq!(
        parsed.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        occurred_at
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn repeated_feedback_updates_one_row_and_one_queue_item() {
    let setup = setup().await;
    let trace_id = "ee11223344556677889900aabbccddff";
    assert_eq!(
        export(&setup, trace_id, "chat", "hello").await.status,
        StatusCode::OK
    );
    let path = format!("/v1/projects/{}/feedback", setup.project_id);

    let first = setup
        .app
        .post(
            &path,
            json!({
                "traceId": trace_id,
                "value": -1,
                "comment": "first",
                "externalUserId": "host-user-1"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    let first_id = id_of(&first.json(), "/id");

    let second = setup
        .app
        .post(
            &path,
            json!({
                "traceId": trace_id,
                "value": -1,
                "comment": "second",
                "externalUserId": "host-user-1"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);
    assert_eq!(second.json()["id"], first_id);
    assert_eq!(second.json()["comment"], "second");

    let mut tx = setup.app.tenant(&setup.org_id).await;
    let feedback_rows: i64 = sqlx::query_scalar(
        "select count(*)::bigint from feedback where org_id = $1 and trace_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let items: i64 = sqlx::query_scalar(
        "select count(*)::bigint from annotation_items where org_id = $1 and trace_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(feedback_rows, 1);
    assert_eq!(items, 1);

    let other = setup
        .app
        .post(
            &path,
            json!({
                "traceId": trace_id,
                "value": -1,
                "externalUserId": "host-user-2"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(other.status, StatusCode::CREATED, "{}", other.body);
    assert_ne!(other.json()["id"], first_id);
    let feedback_rows: i64 = sqlx::query_scalar(
        "select count(*)::bigint from feedback where org_id = $1 and trace_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let items: i64 = sqlx::query_scalar(
        "select count(*)::bigint from annotation_items where org_id = $1 and trace_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(trace_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(feedback_rows, 2);
    assert_eq!(items, 1, "one open feedback item per trace");

    setup.app.shutdown().await;
}

fn sign_embed(key_id: Uuid, secret: &str, claims: &EmbedClaims) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(key_id.to_string());
    let key = EncodingKey::from_secret(secret.as_bytes()).unwrap();
    jsonwebtoken::encode(&header, claims, &key).unwrap()
}

#[tokio::test]
async fn embed_feedback_takes_the_user_from_the_token() {
    let setup = setup().await;
    let trace_id = "99aabbccddeeff001122334455667788";
    assert_eq!(
        export(&setup, trace_id, "chat", "hello").await.status,
        StatusCode::OK
    );

    let created = setup
        .app
        .post(
            &format!("/v1/orgs/{}/embed-keys", setup.org_id),
            json!({"name": "host"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let key_id = Uuid::parse_str(&id_of(&created.json(), "/embedKey/id")).unwrap();
    let secret = created.json()["secret"].as_str().unwrap().to_owned();
    let now = Utc::now().timestamp();
    let claims = EmbedClaims {
        iss: key_id.to_string(),
        org: Uuid::parse_str(&setup.org_id).unwrap(),
        project: Uuid::parse_str(&setup.project_id).unwrap(),
        target: None,
        views: vec!["feedback".to_owned()],
        permissions: vec!["feedback".to_owned()],
        sub: Some("host-user-9".to_owned()),
        iat: now,
        exp: now + 600,
    };
    let token = sign_embed(key_id, &secret, &claims);

    let feedback = setup
        .app
        .post(
            &format!("/v1/projects/{}/feedback", setup.project_id),
            json!({
                "traceId": trace_id,
                "value": 1,
                "externalUserId": "spoofed-by-the-page"
            }),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::CREATED, "{}", feedback.body);
    assert_eq!(feedback.json()["externalUserId"], "host-user-9");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn online_evaluators_are_validated_and_crud() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/online-evaluators", setup.project_id);

    let bad_rate = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 2.0
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(bad_rate.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_rate.code(), "invalid_request");

    let bad_assertion = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "not_a_rule"},
                "sampleRate": 0.5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(bad_assertion.status, StatusCode::BAD_REQUEST);

    for (filter, field) in [
        (json!({"foo": "bar"}), "/filter/foo"),
        (json!({"targetKey": 3}), "/filter/targetKey"),
        (json!({"tags": "support"}), "/filter/tags"),
        (json!({"tags": ["support", 3]}), "/filter/tags/1"),
    ] {
        let reply = setup
            .app
            .post(
                &path,
                json!({
                    "name": "quality",
                    "assertion": {"type": "contains", "value": "hi"},
                    "sampleRate": 0.5,
                    "filter": filter
                }),
                Auth::Cookie(&setup.cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        reply.assert_invalid_fields(&[field]);
    }

    let bad_judge = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "judgeId": Uuid::now_v7().to_string()
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(
        bad_judge.status,
        StatusCode::BAD_REQUEST,
        "{}",
        bad_judge.body
    );
    assert_eq!(bad_judge.code(), "invalid_request");

    // A judge that exists in the org but in another project is still a bad field, not a 404.
    let other_project = setup
        .app
        .create_project(&setup.cookie, &setup.org_id, "Other project")
        .await;
    let judge = setup
        .app
        .post(
            &format!("/v1/projects/{other_project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(judge.status, StatusCode::CREATED, "{}", judge.body);
    let foreign_judge = id_of(&judge.json(), "/id");
    let foreign = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "judgeId": foreign_judge
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(foreign.status, StatusCode::BAD_REQUEST, "{}", foreign.body);
    assert_eq!(foreign.code(), "invalid_request");

    let created = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "filter": {"targetKey": "agent"}
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = id_of(&created.json(), "/id");

    let listed = setup.app.get(&path, Auth::Cookie(&setup.cookie)).await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);

    let updated = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"isEnabled": false, "sampleRate": 0.25}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.json()["isEnabled"], false);
    assert_eq!(updated.json()["sampleRate"], 0.25);

    // With an enabled evaluator, a new finished trace queues one online_eval job.
    let trace_id = "aabbccddeeff00112233445566778899";
    assert_eq!(
        export(&setup, trace_id, "chat", "hello").await.status,
        StatusCode::OK
    );
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let online_jobs: i64 = sqlx::query_scalar(
        "select count(*)::bigint from jobs where org_id = $1 and kind = 'online_eval'",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(online_jobs, 0, "the evaluator was disabled again");

    let deleted = setup
        .app
        .delete(&format!("{path}/{id}"), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_online_evaluator_judge_is_cleared_by_null_and_kept_when_absent() {
    let setup = setup().await;
    let judge = setup
        .app
        .post(
            &format!("/v1/projects/{}/judges", setup.project_id),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(judge.status, StatusCode::CREATED, "{}", judge.body);
    let judge_id = id_of(&judge.json(), "/id");

    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/online-evaluators", setup.project_id),
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "judgeId": judge_id
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["judgeId"], judge_id);
    let id = id_of(&created.json(), "/id");

    // Absent keeps the judge.
    let kept = setup
        .app
        .patch(
            &format!("/v1/projects/{}/online-evaluators/{id}", setup.project_id),
            json!({"sampleRate": 0.25}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.json()["judgeId"], judge_id);

    // `null` clears it.
    let cleared = setup
        .app
        .patch(
            &format!("/v1/projects/{}/online-evaluators/{id}", setup.project_id),
            json!({"judgeId": null}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.body);
    assert!(cleared.json()["judgeId"].is_null(), "{}", cleared.body);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_trace_model_comes_from_the_model_span_and_an_unpriced_model_costs_nothing() {
    let setup = setup().await;
    let trace_id = "5566778899aabbccddeeff0011223344";
    let root_span = "1111111111111111";
    let child_span = "2222222222222222";
    // The agent request names no model; the chat span it calls does, and it is not in the table.
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [
            {
                "traceId": trace_id,
                "spanId": root_span,
                "name": "invoke_agent",
                "startTimeUnixNano": START_NANOS.to_string(),
                "endTimeUnixNano": (START_NANOS + DURATION_NANOS).to_string(),
                "attributes": [attribute_string("hyperion.input", "hello")],
            },
            {
                "traceId": trace_id,
                "spanId": child_span,
                "parentSpanId": root_span,
                "name": "chat",
                "startTimeUnixNano": (START_NANOS + 10_000_000).to_string(),
                "endTimeUnixNano": (START_NANOS + 400_000_000).to_string(),
                "attributes": [
                    attribute_string("gen_ai.request.model", "gpt-5-mini"),
                    attribute_int("gen_ai.usage.input_tokens", 40),
                    attribute_int("gen_ai.usage.output_tokens", 8),
                ],
            }
        ]}]}]
    });
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(
        body["model"], "gpt-5-mini",
        "the child span names the model"
    );
    assert!(body["costMicroUsd"].is_null(), "{}", body);
    assert_eq!(body["isCostPartial"], true);
    let spans = body["spans"].as_array().unwrap();
    let chat = spans
        .iter()
        .find(|span| span["spanId"] == child_span)
        .unwrap();
    assert!(chat["costMicroUsd"].is_null(), "{}", chat);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_partial_export_reports_the_rejected_spans() {
    let setup = setup().await;
    let trace_id = "ccddeeff00112233445566778899aabb";
    let span = |span_id: &str, parent: &str, start: &str| {
        json!({
            "traceId": trace_id,
            "spanId": span_id,
            "parentSpanId": parent,
            "name": "chat",
            "startTimeUnixNano": start,
            "endTimeUnixNano": START_NANOS.to_string(),
            "attributes": [attribute_string("hyperion.input", "hello")],
        })
    };
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [
            span("1111111111111111", "", &START_NANOS.to_string()),
            span("1111111111111111", "", &START_NANOS.to_string()),
            span("3333333333333333", "1111111111111111", "0"),
        ]}]}]
    });
    let exported = setup
        .app
        .send_bytes(
            axum::http::Method::POST,
            "/otlp/v1/traces",
            body.to_string().into_bytes(),
            Auth::Bearer(&setup.key),
            &json_headers(),
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);
    let result: Value = serde_json::from_str(&exported.body).unwrap();
    assert_eq!(result["partialSuccess"]["rejectedSpans"], 2);
    assert!(
        result["partialSuccess"]["errorMessage"]
            .as_str()
            .unwrap()
            .contains("duplicate")
    );
    assert!(
        result["partialSuccess"]["errorMessage"]
            .as_str()
            .unwrap()
            .contains("missing_timestamp")
    );

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.json()["spans"].as_array().unwrap().len(), 1);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn another_tenant_sees_not_found_for_traces_sessions_and_feedback() {
    let setup = setup().await;
    let trace_id = "bbccddeeff00112233445566778899aa";
    assert_eq!(
        export(&setup, trace_id, "chat", "hello").await.status,
        StatusCode::OK
    );

    let (other_cookie, other) = setup.app.signup("other@example.com", "Other").await;
    let other_org = id_of(&other, "/org/id");
    let other_project = setup
        .app
        .create_project(&other_cookie, &other_org, "Elsewhere")
        .await;

    for path in [
        format!("/v1/projects/{}/traces/{trace_id}", setup.project_id),
        format!("/v1/projects/{}/sessions/sess-1", setup.project_id),
        format!("/v1/projects/{}/traces?q=hello", setup.project_id),
    ] {
        let reply = setup.app.get(&path, Auth::Cookie(&other_cookie)).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }

    let feedback = setup
        .app
        .post(
            &format!("/v1/projects/{}/feedback", setup.project_id),
            json!({"traceId": trace_id, "value": 1}),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::NOT_FOUND);
    assert_eq!(feedback.code(), "not_found");

    // The other tenant's own project path exists but has no such trace.
    let hidden = setup
        .app
        .get(
            &format!("/v1/projects/{other_project}/traces/{trace_id}"),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);

    // The online evaluator group is scoped the same way.
    let evaluators = setup
        .app
        .get(
            &format!("/v1/projects/{}/online-evaluators", setup.project_id),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(evaluators.status, StatusCode::NOT_FOUND);

    setup.app.shutdown().await;
}

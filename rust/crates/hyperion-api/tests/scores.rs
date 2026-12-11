#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Code scorers and production scores: the server refuses `script` assertions, validates `http`
//! ones, and stores scores posted by production code for the trace explorer and the SLOs.

mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp, id_of};
use serde_json::{Value, json};

const TRACE_ID: &str = "aabbccddeeff00112233445566778899";

fn attribute_string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

/// One ingested trace, ready before its scores.
fn json_export(trace_id: &str) -> Vec<u8> {
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "1111111111111111",
            "name": "chat",
            "startTimeUnixNano": "1735689600000000000",
            "endTimeUnixNano": "1735689600500000000",
            "attributes": [
                attribute_string("hyperion.input", "hi"),
                attribute_string("hyperion.output", "hello"),
            ],
        }]}]}]
    });
    body.to_string().into_bytes()
}

struct Setup {
    app: TestApp,
    cookie: String,
    project_id: String,
    key: String,
    write_key: String,
    read_only_key: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let key = app.create_api_key(&cookie, &project_id, &["ingest"]).await;
    let write_key = app.create_api_key(&cookie, &project_id, &["write"]).await;
    let read_only_key = app.create_api_key(&cookie, &project_id, &["read"]).await;
    Setup {
        app,
        cookie,
        project_id,
        key,
        write_key,
        read_only_key,
    }
}

async fn ingest(setup: &Setup, trace_id: &str) -> common::Reply {
    setup
        .app
        .send_bytes(
            Method::POST,
            "/otlp/v1/traces",
            json_export(trace_id),
            Auth::Bearer(&setup.key),
            &[(header::CONTENT_TYPE.as_str(), "application/json")],
        )
        .await
}

fn scores_path(setup: &Setup) -> String {
    format!("/v1/projects/{}/scores", setup.project_id)
}

fn one_score() -> Value {
    json!({
        "traceId": TRACE_ID,
        "metric": "spawn_answer",
        "value": 0.8,
        "reason": "checked production",
    })
}

#[tokio::test]
async fn a_posted_batch_is_stored_and_shown_on_the_trace() {
    let setup = setup().await;
    assert_eq!(ingest(&setup, TRACE_ID).await.status, StatusCode::OK);

    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [one_score(), {"traceId": TRACE_ID, "metric": "grounded", "value": 0.1}]}),
            Auth::Bearer(&setup.key),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let stored = reply.json()["data"].as_array().unwrap().clone();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0]["source"], "code");
    assert_eq!(stored[0]["isPassed"], true);
    assert_eq!(stored[1]["isPassed"], false);

    let trace = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{TRACE_ID}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(trace.status, StatusCode::OK);
    let shown = trace.json()["scores"].as_array().unwrap().clone();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0]["metric"], "spawn_answer");
    assert_eq!(shown[0]["source"], "code");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_write_key_may_also_post_scores() {
    let setup = setup().await;
    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [one_score()]}),
            Auth::Bearer(&setup.write_key),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn one_bad_item_rejects_the_whole_batch() {
    let setup = setup().await;
    assert_eq!(ingest(&setup, TRACE_ID).await.status, StatusCode::OK);

    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [
                one_score(),
                {"traceId": TRACE_ID, "metric": "x", "value": 2.0},
                {"traceId": TRACE_ID, "metric": "", "value": 0.5},
            ]}),
            Auth::Bearer(&setup.key),
        )
        .await;
    reply.assert_invalid_fields(&["/scores/1/value", "/scores/2/metric"]);

    // Nothing was stored: the good item went nowhere either.
    let trace = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{TRACE_ID}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(trace.json()["scores"].as_array().unwrap().len(), 0);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_score_for_a_trace_not_yet_ingested_is_stored_anyway() {
    let setup = setup().await;

    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [one_score()]}),
            Auth::Bearer(&setup.key),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    assert_eq!(ingest(&setup, TRACE_ID).await.status, StatusCode::OK);
    let trace = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{TRACE_ID}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let shown = trace.json()["scores"].as_array().unwrap().clone();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["metric"], "spawn_answer");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_idempotency_key_replays_the_same_batch() {
    let setup = setup().await;
    let path = scores_path(&setup);
    let body = json!({"scores": [one_score()]});

    let first = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(body.clone()),
            Auth::Bearer(&setup.key),
            &[("Idempotency-Key", "score-batch-1")],
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);

    let again = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(body.clone()),
            Auth::Bearer(&setup.key),
            &[("Idempotency-Key", "score-batch-1")],
        )
        .await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    assert_eq!(
        again.json(),
        first.json(),
        "the replay returns the first response"
    );

    let conflict = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(json!({"scores": [{"traceId": TRACE_ID, "metric": "other", "value": 0.1}]})),
            Auth::Bearer(&setup.key),
            &[("Idempotency-Key", "score-batch-1")],
        )
        .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT, "{}", conflict.body);
    assert_eq!(conflict.code(), "conflict");

    // The stored score is still one, not two.
    assert_eq!(ingest(&setup, TRACE_ID).await.status, StatusCode::OK);
    let trace = setup
        .app
        .get(
            &format!("/v1/projects/{}/traces/{TRACE_ID}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(trace.json()["scores"].as_array().unwrap().len(), 1);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_read_only_key_cannot_post_scores() {
    let setup = setup().await;
    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [one_score()]}),
            Auth::Bearer(&setup.read_only_key),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "permission_denied");
    setup.app.shutdown().await;
}

#[tokio::test]
async fn another_tenant_cannot_post_scores_here() {
    let setup = setup().await;
    let (cookie_b, signup_b) = setup.app.signup("other@example.com", "Other").await;
    let org_b = id_of(&signup_b, "/org/id");
    let project_b = setup.app.create_project(&cookie_b, &org_b, "Other").await;
    let key_b = setup
        .app
        .create_api_key(&cookie_b, &project_b, &["ingest"])
        .await;

    // Org B's key against org A's project is a 404, never a peek at A's project.
    let reply = setup
        .app
        .post(
            &scores_path(&setup),
            json!({"scores": [one_score()]}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);

    // The positive control: org B's own key posts to its own project.
    let own = setup
        .app
        .post(
            &format!("/v1/projects/{project_b}/scores"),
            json!({"scores": [one_score()]}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.body);
    setup.app.shutdown().await;
}

async fn one_script_case(setup: &Setup) -> String {
    let target_id = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "bot")
        .await;
    setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            "bot",
            "agent",
            Some(&target_id),
            &["publish", "manual"],
            None,
        )
        .await
}

const SCRIPT_SPEC: &str = r#"{
  "key": "one",
  "input": "hi",
  "assert": [{"type": "script", "command": ["python3", "score.py"]}]
}"#;

async fn one_dataset(setup: &Setup, key: &str) -> String {
    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/datasets", setup.project_id),
            json!({"key": key, "name": key, "description": "a set"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let dataset_id = id_of(&reply.json(), "/id");
    let added = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/datasets/{dataset_id}/items",
                setup.project_id
            ),
            json!({"items": [{"input": "one"}]}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    dataset_id
}

const SCRIPT_ASSERTION: &str = r#"{"type": "script", "command": ["python3", "score.py"]}"#;

#[tokio::test]
async fn a_script_assertion_is_refused_on_dataset_to_suite() {
    let setup = setup().await;
    let suite_id = one_script_case(&setup).await;
    let dataset_id = one_dataset(&setup, "support").await;

    let reply = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/datasets/{dataset_id}/to-suite",
                setup.project_id
            ),
            json!({"suiteId": suite_id, "assert": [serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap()]}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_on_case_create() {
    let setup = setup().await;
    let suite_id = one_script_case(&setup).await;

    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": serde_json::from_str::<Value>(SCRIPT_SPEC).unwrap()}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/spec/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_on_case_patch() {
    let setup = setup().await;
    let suite_id = one_script_case(&setup).await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "one", "input": "hi"}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let case_id = id_of(&created.json(), "/id");

    let reply = setup
        .app
        .patch(
            &format!("/v1/projects/{}/cases/{case_id}", setup.project_id),
            json!({"spec": serde_json::from_str::<Value>(SCRIPT_SPEC).unwrap()}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/spec/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_on_suite_source_push() {
    let setup = setup().await;
    let suite = hyperion_core::suite::SuiteSpec {
        version: 1,
        key: "with-script".to_owned(),
        name: "with-script".to_owned(),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: Default::default(),
        triggers: Vec::new(),
        opt_outs: Default::default(),
        cases: vec![hyperion_core::CaseSpec {
            key: "one".to_owned(),
            description: None,
            input: Some(hyperion_core::CaseInput::Text("hi".to_owned())),
            simulate: None,
            attack: None,
            vars: Default::default(),
            expected: None,
            context: Vec::new(),
            assert: vec![hyperion_core::Assertion {
                kind: hyperion_core::AssertionKind::Script {
                    command: vec!["python3".to_owned(), "score.py".to_owned()],
                    timeout_ms: None,
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            }],
            tags: Vec::new(),
            policy: hyperion_core::CasePolicy::Default,
            trials: None,
            source_trace_id: None,
        }],
    };
    let body = serde_json::to_string(&suite).unwrap();
    let reply = setup
        .app
        .send_raw(
            Method::PUT,
            &format!(
                "/v1/projects/{}/suites/by-key/with-script/source?level=org",
                setup.project_id
            ),
            Some(body),
            Auth::Cookie(&setup.cookie),
            true,
        )
        .await;
    reply.assert_invalid_fields(&["/cases/0/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_json_case_with_an_out_of_range_timeout_is_refused_like_yaml() {
    // The YAML parser has always refused this; the JSON path must agree with it.
    let setup = setup().await;
    let suite_id = one_script_case(&setup).await;

    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "one", "input": "hi", "assert": [
                {"type": "script", "command": ["python3"], "timeoutMs": 999}
            ]}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/spec/assert/0/timeoutMs", "/spec/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_in_suite_defaults_at_create_and_patch() {
    let setup = setup().await;
    let target_id = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "bot")
        .await;

    // Create: defaults carry the script assertion.
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites", setup.project_id),
            json!({
                "targetId": target_id,
                "level": "agent",
                "key": "agent",
                "name": "agent",
                "defaults": {"assert": [serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap()]},
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    created.assert_invalid_fields(&["/defaults/assert/0"]);

    // Patch: same defaults, same refusal.
    let suite_id = setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            "bot",
            "agent",
            Some(&target_id),
            &["publish", "manual"],
            None,
        )
        .await;
    let patched = setup
        .app
        .patch(
            &format!("/v1/projects/{}/suites/{suite_id}", setup.project_id),
            json!({"defaults": {"assert": [serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap()]}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    patched.assert_invalid_fields(&["/defaults/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_at_trace_to_case() {
    let setup = setup().await;
    assert_eq!(ingest(&setup, TRACE_ID).await.status, StatusCode::OK);
    let suite_id = one_script_case(&setup).await;

    let reply = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/traces/{TRACE_ID}/cases",
                setup.project_id
            ),
            json!({"suiteId": suite_id, "key": "from-trace", "assert": [serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap()]}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/assert/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_script_assertion_is_refused_at_online_evaluators() {
    let setup = setup().await;

    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/online-evaluators", setup.project_id),
            json!({
                "name": "prod-check",
                "assertion": serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap(),
                "sampleRate": 1.0,
                "filter": {},
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    created.assert_invalid_fields(&["/assertion/0"]);

    let evaluator_id = id_of(
        &setup
            .app
            .post(
                &format!("/v1/projects/{}/online-evaluators", setup.project_id),
                json!({
                    "name": "prod-check",
                    "assertion": {"type": "contains", "value": "hi"},
                    "sampleRate": 1.0,
                    "filter": {},
                }),
                Auth::Cookie(&setup.cookie),
            )
            .await
            .json(),
        "/id",
    );
    let patched = setup
        .app
        .patch(
            &format!(
                "/v1/projects/{}/online-evaluators/{evaluator_id}",
                setup.project_id
            ),
            json!({"assertion": serde_json::from_str::<Value>(SCRIPT_ASSERTION).unwrap()}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    patched.assert_invalid_fields(&["/assertion/0"]);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_http_scorer_private_url_and_raw_secret_are_refused() {
    let setup = setup().await;
    let target_id = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "bot")
        .await;
    let suite_id = setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            "bot",
            "agent",
            Some(&target_id),
            &["publish", "manual"],
            None,
        )
        .await;

    // A private address is an egress refusal, named at the URL, not at the request's head.
    let private = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "one", "input": "hi", "assert": [
                {"type": "http", "url": "http://localhost:9999/score"}
            ]}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    private.assert_invalid_fields(&["/spec/assert/0/url"]);

    let raw_secret = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "one", "input": "hi", "assert": [
                {"type": "http", "url": "https://scorer.example.com/score",
                 "headers": {"Authorization": "Bearer sk-live-1234"}}
            ]}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    raw_secret.assert_invalid_fields(&["/spec/assert/0/headers/Authorization"]);

    // The positive control: a public URL with a secret reference saves.
    let saves = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "one", "input": "hi", "assert": [
                {"type": "http", "url": "https://scorer.example.com/score",
                 "headers": {"Authorization": "Bearer {{ secrets.SCORER_TOKEN }}"}}
            ]}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(saves.status, StatusCode::CREATED, "{}", saves.body);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_online_evaluator_refuses_a_conversation_metric() {
    // A trace-scoped evaluator reads one answer; a conversation metric would fail on every trace.
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/online-evaluators", setup.project_id),
            json!({
                "name": "remembers",
                "assertion": {"type": "knowledge_retention"},
                "sampleRate": 1.0,
                "filter": {},
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    created.assert_invalid_fields(&["/assertion"]);
    setup.app.shutdown().await;
}

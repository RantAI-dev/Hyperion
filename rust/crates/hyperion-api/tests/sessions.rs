//! Session-scoped online evaluators and the session score the detail and list expose.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp, id_of};
use serde_json::{Value, json};
use uuid::Uuid;

const START_NANOS: u64 = 1_735_689_600_000_000_000;

struct Setup {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    key: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let key = app.create_api_key(&cookie, &project_id, &["ingest"]).await;
    Setup {
        app,
        cookie,
        org_id,
        project_id,
        key,
    }
}

fn attribute(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

/// One trace with the input, output, session and user the worker builds a conversation from.
fn export(trace_id: &str) -> Vec<u8> {
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "1111111111111111",
            "name": "chat",
            "startTimeUnixNano": START_NANOS.to_string(),
            "endTimeUnixNano": (START_NANOS + 500_000_000).to_string(),
            "attributes": [
                attribute("hyperion.input", "hello"),
                attribute("hyperion.output", "hello back"),
                attribute("hyperion.session.id", "sess-1"),
                attribute("hyperion.user.id", "user-1"),
            ],
        }]}]}]
    });
    body.to_string().into_bytes()
}

async fn ingest(setup: &Setup, trace_id: &str) {
    let reply = setup
        .app
        .send_bytes(
            Method::POST,
            "/otlp/v1/traces",
            export(trace_id),
            Auth::Bearer(&setup.key),
            &[(header::CONTENT_TYPE.as_str(), "application/json")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[tokio::test]
async fn session_online_evaluators_validate_scope_and_idle_window() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/online-evaluators", setup.project_id);

    let bad_scope = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "scope": "everything"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    bad_scope.assert_invalid_fields(&["/scope"]);

    for idle in [4, 1441] {
        let bad_idle = setup
            .app
            .post(
                &path,
                json!({
                    "name": "quality",
                    "assertion": {"type": "contains", "value": "hi"},
                    "sampleRate": 0.5,
                    "scope": "session",
                    "sessionIdleMinutes": idle
                }),
                Auth::Cookie(&setup.cookie),
            )
            .await;
        bad_idle.assert_invalid_fields(&["/sessionIdleMinutes"]);
    }

    let idle_on_trace = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "sessionIdleMinutes": 10
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    idle_on_trace.assert_invalid_fields(&["/sessionIdleMinutes"]);

    let default = setup
        .app
        .post(
            &path,
            json!({
                "name": "quality",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(default.status, StatusCode::CREATED, "{}", default.body);
    assert_eq!(default.json()["scope"], "trace");
    assert_eq!(default.json()["sessionIdleMinutes"], 30);

    let session = setup
        .app
        .post(
            &path,
            json!({
                "name": "conversation",
                "assertion": {"type": "contains", "value": "hi"},
                "sampleRate": 0.5,
                "scope": "session",
                "sessionIdleMinutes": 5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(session.status, StatusCode::CREATED, "{}", session.body);
    let id = id_of(&session.json(), "/id");
    assert_eq!(session.json()["scope"], "session");
    assert_eq!(session.json()["sessionIdleMinutes"], 5);

    let bad_patch = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"sessionIdleMinutes": 3}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    bad_patch.assert_invalid_fields(&["/sessionIdleMinutes"]);

    let good_patch = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"sessionIdleMinutes": 60}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(good_patch.status, StatusCode::OK, "{}", good_patch.body);
    assert_eq!(good_patch.json()["sessionIdleMinutes"], 60);

    let trace_patch = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"scope": "trace", "sessionIdleMinutes": 10}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    trace_patch.assert_invalid_fields(&["/sessionIdleMinutes"]);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn sessions_show_their_score_summary_and_a_detail_lists_the_scores() {
    let setup = setup().await;
    for trace_id in [
        "6677889900aabbccddeeff0011223344",
        "77889900aabbccddeeff001122334455",
    ] {
        ingest(&setup, trace_id).await;
    }
    let evaluator = setup
        .app
        .post(
            &format!("/v1/projects/{}/online-evaluators", setup.project_id),
            json!({
                "name": "conversation",
                "assertion": {"type": "contains", "value": "hello"},
                "sampleRate": 1.0,
                "scope": "session",
                "sessionIdleMinutes": 5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(evaluator.status, StatusCode::CREATED, "{}", evaluator.body);
    let evaluator_id = Uuid::parse_str(&id_of(&evaluator.json(), "/id")).unwrap();
    let mut tx = setup.app.tenant(&setup.org_id).await;
    sqlx::query(
        "insert into scores
           (id, org_id, project_id, session_id, metric, value, is_passed, source,
            online_evaluator_id)
         values ($1, $2, $3, 'sess-1', 'contains', 1.0, true, 'rule', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(Uuid::parse_str(&setup.project_id).unwrap())
    .bind(evaluator_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let sessions = setup
        .app
        .get(
            &format!("/v1/projects/{}/sessions", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(sessions.status, StatusCode::OK, "{}", sessions.body);
    let body = sessions.json();
    assert_eq!(body["data"][0]["sessionId"], "sess-1");
    assert_eq!(body["data"][0]["scoreSummary"]["count"], 1);
    assert_eq!(body["data"][0]["scoreSummary"]["passed"], 1);

    let detail = setup
        .app
        .get(
            &format!("/v1/projects/{}/sessions/sess-1", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let body = detail.json();
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    assert_eq!(body["scores"].as_array().unwrap().len(), 1);
    assert_eq!(body["scores"][0]["sessionId"], "sess-1");
    assert_eq!(body["scores"][0]["metric"], "contains");
    assert_eq!(body["scores"][0]["isPassed"], true);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn conversation_metrics_need_a_session_scope() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/online-evaluators", setup.project_id);
    let assertion = json!({"type": "knowledge_retention"});

    let trace = setup
        .app
        .post(
            &path,
            json!({
                "name": "remembers",
                "assertion": assertion.clone(),
                "sampleRate": 1.0,
                "scope": "trace"
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    trace.assert_invalid_fields(&["/assertion"]);

    let session = setup
        .app
        .post(
            &path,
            json!({
                "name": "remembers",
                "assertion": assertion.clone(),
                "sampleRate": 1.0,
                "scope": "session",
                "sessionIdleMinutes": 5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(session.status, StatusCode::CREATED, "{}", session.body);
    assert_eq!(session.json()["scope"], "session");

    // A trace evaluator can become a session evaluator in one PATCH, and then take the metric.
    let trace_only = setup
        .app
        .post(
            &path,
            json!({
                "name": "plain",
                "assertion": {"type": "contains", "value": "hello"},
                "sampleRate": 1.0
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(
        trace_only.status,
        StatusCode::CREATED,
        "{}",
        trace_only.body
    );
    let id = id_of(&trace_only.json(), "/id");
    let to_session = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"scope": "session", "assertion": assertion.clone()}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(to_session.status, StatusCode::OK, "{}", to_session.body);
    assert_eq!(to_session.json()["scope"], "session");

    // And the reverse: keeping the conversation metric while going back to trace is refused.
    let back_to_trace = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"scope": "trace"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    back_to_trace.assert_invalid_fields(&["/assertion"]);

    setup.app.shutdown().await;
}

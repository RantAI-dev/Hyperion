#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Playground and replay: a local target answers, an upstream failure is a clean 502, and a
//! private address is refused unless the instance allows it.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn target_config(server: &MockServer) -> Value {
    json!({
        "kind": "http",
        "method": "POST",
        "url": format!("{}/t", server.uri()),
        "headers": {},
        "body": {"q": "{{ input }}"},
        "response": {"text": "/output"}
    })
}

fn messages() -> Value {
    json!([{"role": "user", "content": "hi"}])
}

#[tokio::test]
async fn the_playground_calls_a_target_once() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .and(body_json(json!({"q": "hi"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "hello there"})))
        .expect(1)
        .mount(&server)
        .await;

    let reply = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": target_config(&server), "messages": messages(), "vars": {}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["text"], "hello there");
    server.verify().await;

    app.shutdown().await;
}

#[tokio::test]
async fn an_upstream_error_is_a_clean_502() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(500).set_body_string("leaked-upstream-body-123"))
        .mount(&server)
        .await;

    let reply = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": target_config(&server), "messages": messages()}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY, "{}", reply.body);
    assert_eq!(reply.code(), "target_failed");
    assert!(!reply.body.contains("leaked-upstream-body-123"));

    app.shutdown().await;
}

#[tokio::test]
async fn a_private_address_is_refused_by_default() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    let reply = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": target_config(&server), "messages": messages()}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(reply.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn replay_resends_the_trace_input_to_the_version() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .and(body_json(json!({"q": "hi"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "replayed"})))
        .expect(1)
        .mount(&server)
        .await;

    let target = app
        .post(
            &format!("/v1/projects/{project}/targets"),
            json!({
                "key": "agent",
                "name": "Agent",
                "kind": "http",
                "config": {
                    "method": "POST",
                    "url": format!("{}/t", server.uri()),
                    "headers": {},
                    "body": {"q": "{{ input }}"},
                    "response": {"text": "/output"}
                }
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(target.status, StatusCode::CREATED, "{}", target.body);
    let target_id = common::id_of(&target.json(), "/id");
    let version = app
        .post(
            &format!("/v1/projects/{project}/targets/{target_id}/versions"),
            json!({"label": "v1"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(version.status, StatusCode::CREATED, "{}", version.body);
    let version_id = common::id_of(&version.json(), "/version/id");

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into traces (id, org_id, project_id, trace_id, input, started_at)
         values ($1, $2, $3, 'trace-replay', 'hi', now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(Uuid::parse_str(&project).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let reply = app
        .post(
            &format!("/v1/projects/{project}/traces/trace-replay/replay"),
            json!({"targetVersionId": version_id}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["text"], "replayed");
    server.verify().await;

    let missing = app
        .post(
            &format!("/v1/projects/{project}/traces/no-such-trace/replay"),
            json!({"targetVersionId": version_id}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    app.shutdown().await;
}

#[tokio::test]
async fn an_ad_hoc_config_needs_an_admin_while_a_stored_target_needs_write() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let (member_cookie, _) = app.signup("member@example.com", "Member Org").await;
    let added = app
        .post(
            &format!("/v1/orgs/{org}/members"),
            json!({"email": "member@example.com", "role": "member"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "hello"})))
        .mount(&server)
        .await;
    let target = app
        .post(
            &format!("/v1/projects/{project}/targets"),
            json!({
                "key": "agent",
                "name": "Agent",
                "kind": "http",
                "config": {
                    "method": "POST",
                    "url": format!("{}/t", server.uri()),
                    "headers": {},
                    "body": {"q": "{{ input }}"},
                    "response": {"text": "/output"}
                }
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(target.status, StatusCode::CREATED, "{}", target.body);
    let target = common::id_of(&target.json(), "/id");

    let ad_hoc = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": target_config(&server), "messages": messages()}),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(ad_hoc.status, StatusCode::FORBIDDEN, "{}", ad_hoc.body);
    assert_eq!(ad_hoc.code(), "permission_denied");

    let stored = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetId": target, "messages": messages()}),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(stored.status, StatusCode::OK, "{}", stored.body);
    assert_eq!(stored.json()["text"], "hello");

    app.shutdown().await;
}

#[tokio::test]
async fn an_ad_hoc_config_cannot_carry_a_secret_value() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    let mut config = target_config(&server);
    config["headers"] = json!({"authorization": "Bearer sk-live-plain-text"});
    let reply = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": config, "messages": messages()}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(reply.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn the_sixty_first_run_in_a_minute_is_rate_limited() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "ok"})))
        .mount(&server)
        .await;
    let body = json!({"targetConfig": target_config(&server), "messages": messages()});
    for _ in 0..60 {
        let reply = app
            .post(
                &format!("/v1/projects/{project}/playground/run"),
                body.clone(),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    let refused = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            body,
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        refused.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        refused.body
    );
    assert_eq!(refused.code(), "rate_limited");
    assert!(refused.headers.contains_key("retry-after"));

    app.shutdown().await;
}

#[tokio::test]
async fn every_run_and_replay_writes_an_audit_event_without_the_body() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .and(body_json(json!({"q": "hi"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "hello"})))
        .mount(&server)
        .await;

    let run = app
        .post(
            &format!("/v1/projects/{project}/playground/run"),
            json!({"targetConfig": target_config(&server), "messages": messages()}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(run.status, StatusCode::OK, "{}", run.body);

    let target = app
        .post(
            &format!("/v1/projects/{project}/targets"),
            json!({
                "key": "agent",
                "name": "Agent",
                "kind": "http",
                "config": {
                    "method": "POST",
                    "url": format!("{}/t", server.uri()),
                    "headers": {},
                    "body": {"q": "{{ input }}"},
                    "response": {"text": "/output"}
                }
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let target_id = common::id_of(&target.json(), "/id");
    let version = app
        .post(
            &format!("/v1/projects/{project}/targets/{target_id}/versions"),
            json!({"label": "v1"}),
            Auth::Cookie(&cookie),
        )
        .await;
    let version_id = common::id_of(&version.json(), "/version/id");

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into traces (id, org_id, project_id, trace_id, input, started_at)
         values ($1, $2, $3, 'trace-audit', 'hi', now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(Uuid::parse_str(&project).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let replay = app
        .post(
            &format!("/v1/projects/{project}/traces/trace-audit/replay"),
            json!({"targetVersionId": version_id}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK, "{}", replay.body);

    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let events: Vec<(String, Value)> = sqlx::query_as(
        "select action, data from audit_events
             where action like 'playground.%'
             order by created_at, id",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0].0, "playground.called");
    assert_eq!(events[0].1["target"], "ad hoc");
    assert_eq!(events[0].1["host"], "127.0.0.1");
    assert_eq!(events[1].0, "playground.replayed");
    assert_eq!(events[1].1["target"], target_id);
    assert_eq!(events[1].1["host"], "127.0.0.1");
    for (_, data) in &events {
        let text = data.to_string();
        assert!(
            !text.contains("hi"),
            "the audit event carried the body: {text}"
        );
    }

    app.shutdown().await;
}

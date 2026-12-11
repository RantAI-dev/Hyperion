#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! The server surface that is not a resource: health, readiness, the one error body, request ids,
//! the method fallback and the two static files.
mod common;

use std::path::PathBuf;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn health_and_ready_answer_without_credentials() {
    let app = TestApp::new().await;

    let health = app.get("/health", Auth::None).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json(), json!({"status": "ok"}));

    let ready = app.get("/ready", Auth::None).await;
    assert_eq!(ready.status, StatusCode::OK);
    assert_eq!(ready.json()["status"], "ok");
    assert_eq!(ready.json()["checks"]["postgres"], "ok");

    app.shutdown().await;
}

#[tokio::test]
async fn healthz_and_readyz_are_what_a_container_probes() {
    let app = TestApp::new().await;

    let health = app.get("/healthz", Auth::None).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json(), json!({"status": "ok"}));

    let ready = app.get("/readyz", Auth::None).await;
    assert_eq!(ready.status, StatusCode::OK);
    assert_eq!(ready.json(), json!({"status": "ok"}));

    app.shutdown().await;
}

#[tokio::test]
async fn every_error_uses_one_body_and_echoes_the_request_id() {
    let app = TestApp::new().await;

    let unknown = app.get("/v1/nothing-here", Auth::None).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.code(), "not_found");
    let request_id = unknown
        .header(header::HeaderName::from_static("x-request-id"))
        .unwrap();
    assert_eq!(unknown.json()["error"]["requestId"], request_id);

    let sent = app
        .send_with(
            Method::GET,
            "/v1/nothing-here",
            None,
            Auth::None,
            &[("X-Request-Id", "abc-123")],
        )
        .await;
    assert_eq!(
        sent.header(header::HeaderName::from_static("x-request-id")),
        Some("abc-123")
    );
    assert_eq!(sent.json()["error"]["requestId"], "abc-123");

    let unsafe_id = app
        .send_with(
            Method::GET,
            "/v1/nothing-here",
            None,
            Auth::None,
            &[("X-Request-Id", "not allowed!")],
        )
        .await;
    assert_ne!(
        unsafe_id.header(header::HeaderName::from_static("x-request-id")),
        Some("not allowed!")
    );

    // A method that the path does not serve is 405, not axum's plain text.
    let wrong_method = app
        .send(Method::PUT, "/health", Some(json!({})), Auth::None)
        .await;
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(wrong_method.code(), "method_not_allowed");

    // A JSON body that does not match is 400, never 422, and names the field as a JSON Pointer
    // into the body, the same rule a handler's own `errors[]` follows.
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let bad = app
        .send_raw(
            Method::POST,
            "/v1/orgs",
            Some("{\"name\": 42}".to_owned()),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    bad.assert_invalid_fields(&["/name"]);

    // The path serde reports is a pointer too, not only the name of a top-level field.
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let nested = app
        .post(
            &format!("/v1/projects/{project_id}/suites"),
            json!({
                "key": "smoke",
                "name": "Smoke",
                "level": "org",
                "defaults": {"trials": "many"}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    nested.assert_invalid_fields(&["/defaults/trials"]);

    let unknown = app
        .post(
            "/v1/orgs",
            json!({"name": "Acme", "nope": 1}),
            Auth::Cookie(&cookie),
        )
        .await;
    unknown.assert_invalid_fields(&["/nope"]);
    let missing = app
        .post(
            &format!("/v1/projects/{project_id}/judges"),
            json!({"key": "grader", "provider": "openai", "model": "gpt-4o-mini"}),
            Auth::Cookie(&cookie),
        )
        .await;
    missing.assert_invalid_fields(&["/name"]);

    let not_json = app
        .send_raw(
            Method::POST,
            "/v1/orgs",
            Some("not json at all".to_owned()),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    assert_eq!(not_json.status, StatusCode::BAD_REQUEST);
    assert_eq!(not_json.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn instants_carry_exactly_three_fractional_digits() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    assert_millis(&signup["user"]["createdAt"]);
    assert_millis(&signup["org"]["createdAt"]);
    assert_millis(&signup["org"]["updatedAt"]);

    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let project = app
        .get(&format!("/v1/projects/{project_id}"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(project.status, StatusCode::OK, "{}", project.body);
    assert_millis(&project.json()["createdAt"]);

    // Audit events are database rows, not an API view, and use the same helper.
    let events = app
        .get(
            &format!("/v1/orgs/{org_id}/audit-events"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(events.status, StatusCode::OK, "{}", events.body);
    assert_millis(&events.json()["data"][0]["createdAt"]);

    // Monitors and review queues are views too: they carry the same instant format.
    let slo = app
        .post(
            &format!("/v1/projects/{project_id}/slos"),
            json!({
                "name": "Error budget",
                "indicator": "error_rate",
                "comparator": "gte",
                "objective": 0.05,
                "windowMinutes": 60
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(slo.status, StatusCode::CREATED, "{}", slo.body);
    assert_millis(&slo.json()["createdAt"]);

    let queue = app
        .post(
            &format!("/v1/projects/{project_id}/annotation-queues"),
            json!({"name": "Review"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(queue.status, StatusCode::CREATED, "{}", queue.body);
    assert_millis(&queue.json()["createdAt"]);

    app.shutdown().await;
}

fn assert_millis(value: &serde_json::Value) {
    let text = value.as_str().expect("an instant is a string");
    assert_eq!(text.len(), 24, "not millisecond precision: {text}");
    assert!(text.ends_with('Z'), "not UTC with Z: {text}");
    let bytes = text.as_bytes();
    assert_eq!(bytes[19], b'.', "no fractional part: {text}");
    assert!(
        bytes[20..23].iter().all(|byte| byte.is_ascii_digit()),
        "not three digits: {text}"
    );
    assert!(
        chrono::DateTime::parse_from_rfc3339(text).is_ok(),
        "not RFC 3339: {text}"
    );
}

#[tokio::test]
async fn the_web_app_and_the_embed_script_are_served_from_their_directories() {
    let root = std::env::temp_dir().join(format!("hyperion-api-static-{}", Uuid::now_v7()));
    let web: PathBuf = root.join("web");
    let embed: PathBuf = root.join("embed");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::create_dir_all(&embed).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><div id=root></div>").unwrap();
    std::fs::write(web.join("app.js"), "console.log('app')").unwrap();
    std::fs::write(embed.join("hyperion.js"), "export const hyperion = true;").unwrap();

    let app = TestApp::with_dirs(true, Some(web), Some(embed)).await;

    let index = app.get("/", Auth::None).await;
    assert_eq!(index.status, StatusCode::OK);
    assert!(index.body.contains("id=root"));

    let asset = app.get("/app.js", Auth::None).await;
    assert_eq!(asset.status, StatusCode::OK);
    assert!(
        asset
            .header(header::CONTENT_TYPE)
            .unwrap()
            .contains("javascript")
    );

    // A client-side route falls back to index.html.
    let route = app.get("/p/some-project/agents/1", Auth::None).await;
    assert_eq!(route.status, StatusCode::OK);
    assert!(route.body.contains("id=root"));

    // The API keeps its JSON 404 instead of the page.
    let api = app.get("/v1/nope", Auth::None).await;
    assert_eq!(api.status, StatusCode::NOT_FOUND);
    assert_eq!(api.code(), "not_found");

    let script = app.get("/embed/hyperion.js", Auth::None).await;
    assert_eq!(script.status, StatusCode::OK);
    assert!(
        script
            .header(header::CONTENT_TYPE)
            .unwrap()
            .contains("javascript")
    );
    assert_eq!(
        script.header(header::CACHE_CONTROL),
        Some("public, max-age=300")
    );
    let etag = script.header(header::ETAG).unwrap().to_owned();

    let cached = app
        .send_with(
            Method::GET,
            "/embed/hyperion.js",
            None,
            Auth::None,
            &[("If-None-Match", &etag)],
        )
        .await;
    assert_eq!(cached.status, StatusCode::NOT_MODIFIED);
    assert!(cached.body.is_empty());

    app.shutdown().await;
    let _ = std::fs::remove_dir_all(root);
}

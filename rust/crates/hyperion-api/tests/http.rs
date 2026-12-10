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

    // A JSON body that does not match is 400, never 422.
    let (cookie, _) = app.signup("owner@example.com", "Acme").await;
    let bad = app
        .send_raw(
            Method::POST,
            "/v1/orgs",
            Some("{\"name\": 42}".to_owned()),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.code(), "invalid_request");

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

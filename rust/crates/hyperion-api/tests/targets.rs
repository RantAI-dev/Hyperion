#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Targets by id or key, and a publish that queues exactly the runs its triggers match.
mod common;

use axum::http::{Method, StatusCode};
use common::{Auth, TestApp};
use serde_json::{Value, json};

fn publish_body(label: &str) -> Value {
    json!({"label": label, "changeKinds": ["publish"]})
}

#[tokio::test]
async fn a_target_is_reachable_by_id_and_by_its_key() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;

    let by_id = app
        .get(
            &format!("/v1/projects/{project_id}/targets/{target_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(by_id.status, StatusCode::OK);
    assert_eq!(by_id.json()["id"], target_id);

    let by_key = app
        .get(
            &format!("/v1/projects/{project_id}/targets/support-bot"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(by_key.status, StatusCode::OK);
    assert_eq!(by_key.json()["id"], target_id);
    assert!(by_key.json()["latestVersion"].is_null());

    let unknown = app
        .get(
            &format!("/v1/projects/{project_id}/targets/nope"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    // Config that looks like a secret value is refused.
    let refused = app
        .post(
            &format!("/v1/projects/{project_id}/targets"),
            json!({
                "key": "leaky",
                "name": "Leaky",
                "kind": "openai",
                "config": {"apiKey": "plain-text-secret-123"},
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn a_target_config_may_not_carry_a_credential() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let path = format!("/v1/projects/{project_id}/targets");

    let cases = [
        (json!({"openaiApiKey": "plain-text-key"}), "/openaiApiKey"),
        (json!({"auth": {"bearerToken": "abc"}}), "/auth/bearerToken"),
        (
            json!({"headers": {"Authorization": "Bearer abc"}}),
            "/headers/Authorization",
        ),
        (json!({"url": "sk-live-123"}), "/url"),
    ];
    for (index, (config, field)) in cases.iter().enumerate() {
        let reply = app
            .post(
                &path,
                json!({
                    "key": format!("leaky-{index}"),
                    "name": "Leaky",
                    "kind": "openai",
                    "config": config,
                }),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        assert_eq!(reply.code(), "invalid_request");
        let body = reply.json();
        let named: Vec<&str> = body
            .pointer("/error/errors")
            .and_then(Value::as_array)
            .map(|errors| {
                errors
                    .iter()
                    .filter_map(|error| error.pointer("/field").and_then(Value::as_str))
                    .collect()
            })
            .unwrap();
        assert!(named.contains(field), "{} did not name {field}", reply.body);
    }

    // A reference to a secret by name is the accepted way to point at a credential.
    let allowed = app
        .post(
            &path,
            json!({
                "key": "clean",
                "name": "Clean",
                "kind": "openai",
                "config": {"apiKeySecret": "OPENAI_KEY"},
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(allowed.status, StatusCode::CREATED, "{}", allowed.body);

    // The web form and suites written for the CLI name secrets with templates.
    let templated = app
        .post(
            &path,
            json!({
                "key": "templated",
                "name": "Templated",
                "kind": "http",
                "config": {
                    "apiKey": "{{ secrets.OPENAI_KEY }}",
                    "headers": {"Authorization": "Bearer {{ secrets.AGENT_TOKEN }}"},
                },
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(templated.status, StatusCode::CREATED, "{}", templated.body);

    app.shutdown().await;
}

#[tokio::test]
async fn a_page_limit_must_be_positive() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;

    for limit in ["0", "-1"] {
        let reply = app
            .get(
                &format!("/v1/projects/{project_id}/targets?limit={limit}"),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{limit}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "invalid_request");
        assert_eq!(
            reply.json().pointer("/error/errors/0/field"),
            Some(&Value::String("limit".to_owned())),
            "{limit}: {}",
            reply.body
        );
    }

    // Zero on the quality chart is the same question.
    let target_id = app.create_target(&cookie, &project_id, "agent").await;
    let empty = app
        .get(
            &format!("/v1/projects/{project_id}/targets/{target_id}/quality?limit=0"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "{}", empty.body);
    assert_eq!(empty.code(), "invalid_request");
    assert_eq!(
        empty.json().pointer("/error/errors/0/field"),
        Some(&Value::String("limit".to_owned()))
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_publish_queues_only_matching_suites_and_is_idempotent() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;

    app.create_suite(
        &cookie,
        &project_id,
        "on-publish",
        "agent",
        Some(&target_id),
        &["publish"],
        None,
    )
    .await;
    app.create_suite(
        &cookie,
        &project_id,
        "manual-only",
        "agent",
        Some(&target_id),
        &["manual"],
        None,
    )
    .await;

    let path = format!("/v1/projects/{project_id}/targets/{target_id}/versions");
    let first = app
        .send_with(
            Method::POST,
            &path,
            Some(publish_body("v1")),
            Auth::Cookie(&cookie),
            &[("Idempotency-Key", "publish-one")],
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    let body = first.json();
    assert_eq!(body["version"]["version"], 1);
    assert_eq!(body["version"]["label"], "v1");
    assert_eq!(body["runs"].as_array().unwrap().len(), 1);
    assert_eq!(body["runs"][0]["suite"]["key"], "on-publish");
    assert_eq!(body["runs"][0]["status"], "queued");
    assert_eq!(body["runs"][0]["targetVersion"]["version"], 1);
    let run_id = common::id_of(&body, "/runs/0/id");

    let replay = app
        .send_with(
            Method::POST,
            &path,
            Some(publish_body("v1")),
            Auth::Cookie(&cookie),
            &[("Idempotency-Key", "publish-one")],
        )
        .await;
    assert_eq!(replay.status, StatusCode::CREATED);
    assert_eq!(common::id_of(&replay.json(), "/runs/0/id"), run_id);
    assert_eq!(replay.json()["version"]["version"], 1);

    let conflicting = app
        .send_with(
            Method::POST,
            &path,
            Some(publish_body("different")),
            Auth::Cookie(&cookie),
            &[("Idempotency-Key", "publish-one")],
        )
        .await;
    assert_eq!(conflicting.status, StatusCode::CONFLICT);
    assert_eq!(conflicting.code(), "conflict");

    let second = app
        .send_with(
            Method::POST,
            &path,
            Some(publish_body("v2")),
            Auth::Cookie(&cookie),
            &[("Idempotency-Key", "publish-two")],
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED);
    assert_eq!(second.json()["version"]["version"], 2);
    assert_eq!(second.json()["runs"].as_array().unwrap().len(), 1);

    // The chart has both versions with one run each, newest first.
    let quality = app
        .get(
            &format!("/v1/projects/{project_id}/targets/{target_id}/quality"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(quality.status, StatusCode::OK);
    let data = quality.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 2);
    assert_eq!(data[0]["version"]["version"], 2);
    assert_eq!(data[0]["runs"][0]["suiteKey"], "on-publish");
    assert_eq!(data[0]["runs"][0]["status"], "queued");

    let versions = app
        .get(
            &format!("/v1/projects/{project_id}/targets/{target_id}/versions"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(versions.status, StatusCode::OK);
    assert_eq!(versions.json()["data"].as_array().unwrap().len(), 2);

    app.shutdown().await;
}

#[tokio::test]
async fn a_change_kind_trigger_matches_a_publish_of_that_kind() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;

    app.create_suite(
        &cookie,
        &project_id,
        "on-model-change",
        "agent",
        Some(&target_id),
        &["model_change"],
        None,
    )
    .await;

    let path = format!("/v1/projects/{project_id}/targets/{target_id}/versions");
    let reply = app
        .post(
            &path,
            json!({"label": "model swap", "changeKinds": ["model_change"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.json()["runs"].as_array().unwrap().len(), 1);

    app.shutdown().await;
}

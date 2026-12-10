#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Prompts: append-only versions, labels that move, and a line diff.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;

#[tokio::test]
async fn two_concurrent_appends_get_distinct_versions() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let prompt = app
        .post(
            &format!("/v1/projects/{project}/prompts"),
            json!({"key": "reply", "name": "Reply"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(prompt.status, StatusCode::CREATED, "{}", prompt.body);
    let prompt_id = common::id_of(&prompt.json(), "/id");

    let path = format!("/v1/projects/{project}/prompts/{prompt_id}/versions");
    let first = app.post(&path, json!({"template": "first"}), Auth::Cookie(&cookie));
    let second = app.post(&path, json!({"template": "second"}), Auth::Cookie(&cookie));
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);
    let mut versions = vec![
        first.json()["version"].as_i64().unwrap(),
        second.json()["version"].as_i64().unwrap(),
    ];
    versions.sort_unstable();
    assert_eq!(versions, vec![1, 2]);

    app.shutdown().await;
}

#[tokio::test]
async fn labels_select_a_version_and_diff_reports_the_change() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let prompt = app
        .post(
            &format!("/v1/projects/{project}/prompts"),
            json!({
                "key": "reply",
                "name": "Reply",
                "template": "hello\nworld",
                "model": "gpt-4o-mini",
                "params": {"temperature": 0.2},
                "note": "first"
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(prompt.status, StatusCode::CREATED, "{}", prompt.body);
    let prompt_id = common::id_of(&prompt.json(), "/id");
    assert_eq!(prompt.json()["versions"][0]["version"], 1);
    assert_eq!(prompt.json()["versions"][0]["model"], "gpt-4o-mini");
    assert_eq!(prompt.json()["versions"][0]["params"]["temperature"], 0.2);

    let second = app
        .post(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/versions"),
            json!({"template": "hello\nthere", "note": "second"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);
    assert_eq!(second.json()["version"], 2);

    let labeled = app
        .put(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/production"),
            json!({"version": 2}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(labeled.status, StatusCode::OK, "{}", labeled.body);

    let by_label = app
        .get(
            &format!("/v1/projects/{project}/prompts/reply?label=production"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(by_label.status, StatusCode::OK, "{}", by_label.body);
    assert_eq!(by_label.json()["labels"]["production"], 2);
    assert_eq!(by_label.json()["versions"].as_array().unwrap().len(), 1);
    assert_eq!(by_label.json()["versions"][0]["version"], 2);

    let by_version = app
        .get(
            &format!("/v1/projects/{project}/prompts/reply?version=1"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(by_version.json()["versions"][0]["version"], 1);

    let diff = app
        .get(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/diff?from=1&to=2"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(diff.status, StatusCode::OK, "{}", diff.body);
    let diff_body = diff.json();
    let ops: Vec<&str> = diff_body["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["op"].as_str().unwrap())
        .collect();
    assert_eq!(ops, vec!["same", "del", "add"]);

    let unknown_label = app
        .get(
            &format!("/v1/projects/{project}/prompts/reply?label=staging"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_label.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_label.code(), "not_found");

    let unknown_version = app
        .get(
            &format!("/v1/projects/{project}/prompts/reply?version=99"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_version.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_version.code(), "not_found");

    let unknown_from = app
        .get(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/diff?from=99&to=2"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_from.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_from.code(), "not_found");

    let unknown_to = app
        .get(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/diff?from=1&to=99"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_to.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_to.code(), "not_found");

    let unknown_label_set = app
        .put(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/staging"),
            json!({"version": 99}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_label_set.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_label_set.code(), "not_found");

    app.shutdown().await;
}

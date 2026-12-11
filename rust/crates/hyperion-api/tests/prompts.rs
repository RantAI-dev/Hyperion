#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Prompts: append-only versions, labels that move, and a line diff.
mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp};
use serde_json::{Value, json};

#[tokio::test]
async fn label_history_records_each_move_and_a_no_op_appends_nothing() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let prompt = app
        .post(
            &format!("/v1/projects/{project}/prompts"),
            json!({"key": "reply", "name": "Reply", "template": "hello {{ name }}"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(prompt.status, StatusCode::CREATED, "{}", prompt.body);
    let prompt_id = common::id_of(&prompt.json(), "/id");
    assert_eq!(prompt.json()["versions"][0]["variables"], json!(["name"]));

    let second = app
        .post(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/versions"),
            json!({"template": "hello {{ name }}, again"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);
    assert_eq!(second.json()["version"], 2);

    let label = format!("/v1/projects/{project}/prompts/{prompt_id}/labels/production");
    let history = format!("{label}/history");

    let first = app
        .put(&label, json!({"version": 1}), Auth::Cookie(&cookie))
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);

    let after_first = app.get(&history, Auth::Cookie(&cookie)).await;
    assert_eq!(after_first.status, StatusCode::OK, "{}", after_first.body);
    let events = after_first.json();
    let data = events["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["label"], "production");
    assert_eq!(data[0]["version"], 1);
    assert_eq!(data[0]["previousVersion"], Value::Null);
    assert_eq!(data[0]["actor"]["kind"], "user");
    assert_eq!(data[0]["actor"]["name"], "Test Person");
    assert!(data[0]["actor"]["id"].as_str().is_some());
    assert!(data[0]["createdAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(events["nextCursor"], Value::Null);

    // Pointing the label where it already points changes nothing and appends nothing.
    let same = app
        .put(&label, json!({"version": 1}), Auth::Cookie(&cookie))
        .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.body);
    let unchanged = app.get(&history, Auth::Cookie(&cookie)).await;
    assert_eq!(unchanged.json()["data"].as_array().unwrap().len(), 1);

    let moved = app
        .put(&label, json!({"version": 2}), Auth::Cookie(&cookie))
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);

    // Rollback is a move back to an older version; there is no separate route.
    let rollback = app
        .put(&label, json!({"version": 1}), Auth::Cookie(&cookie))
        .await;
    assert_eq!(rollback.status, StatusCode::OK, "{}", rollback.body);

    let history_all = app.get(&history, Auth::Cookie(&cookie)).await;
    assert_eq!(history_all.status, StatusCode::OK, "{}", history_all.body);
    let events = history_all.json();
    let data = events["data"].as_array().unwrap();
    let moves: Vec<(i64, Option<i64>)> = data
        .iter()
        .map(|event| {
            (
                event["version"].as_i64().unwrap(),
                event["previousVersion"].as_i64(),
            )
        })
        .collect();
    // Newest first: back to 1 from 2, then 2 from 1, then 1 from nothing.
    assert_eq!(moves, vec![(1, Some(2)), (2, Some(1)), (1, None)]);

    let first_page = app
        .get(&format!("{history}?limit=1"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(first_page.status, StatusCode::OK, "{}", first_page.body);
    assert_eq!(first_page.json()["data"].as_array().unwrap().len(), 1);
    let cursor = first_page.json()["nextCursor"].as_str().unwrap().to_owned();
    let second_page = app
        .get(
            &format!("{history}?limit=1&cursor={cursor}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second_page.status, StatusCode::OK, "{}", second_page.body);
    assert_eq!(second_page.json()["data"].as_array().unwrap().len(), 1);
    assert_ne!(
        second_page.json()["data"][0]["version"],
        first_page.json()["data"][0]["version"]
    );

    // A label this prompt never had has no history, which is a 404 rather than an empty page.
    let unknown = app
        .get(
            &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/staging/history"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.code(), "not_found");

    let unknown_prompt = app
        .get(
            &format!(
                "/v1/projects/{project}/prompts/{}/labels/production/history",
                uuid::Uuid::now_v7()
            ),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown_prompt.status, StatusCode::NOT_FOUND);

    app.shutdown().await;
}

#[tokio::test]
async fn a_prompt_version_is_fetched_by_label_with_an_api_key_and_an_etag() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let prompt = app
        .post(
            &format!("/v1/projects/{project}/prompts"),
            json!({"key": "reply", "name": "Reply", "template": "first {{ name }}"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(prompt.status, StatusCode::CREATED, "{}", prompt.body);
    let prompt_id = common::id_of(&prompt.json(), "/id");
    app.post(
        &format!("/v1/projects/{project}/prompts/{prompt_id}/versions"),
        json!({"template": "second {{ name }}"}),
        Auth::Cookie(&cookie),
    )
    .await;
    app.put(
        &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/production"),
        json!({"version": 1}),
        Auth::Cookie(&cookie),
    )
    .await;

    // The SDK reads with a project API key that only has `read`.
    let key = app.create_api_key(&cookie, &project, &["read"]).await;
    let path = format!("/v1/projects/{project}/prompts/reply?label=production");
    let first = app.get(&path, Auth::Bearer(&key)).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.json()["versions"][0]["version"], 1);
    let etag = first.header(header::ETAG).unwrap().to_owned();
    assert!(etag.starts_with('"') && etag.ends_with('"'));
    assert_eq!(first.header(header::CONTENT_TYPE), Some("application/json"));

    let not_modified = app
        .send_with(
            Method::GET,
            &path,
            None,
            Auth::Bearer(&key),
            &[("If-None-Match", &etag)],
        )
        .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert_eq!(not_modified.body, "");
    assert_eq!(not_modified.header(header::ETAG), Some(etag.as_str()));

    // Moving another label does not change the version `production` resolves to.
    app.put(
        &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/staging"),
        json!({"version": 2}),
        Auth::Cookie(&cookie),
    )
    .await;
    let still_cached = app
        .send_with(
            Method::GET,
            &path,
            None,
            Auth::Bearer(&key),
            &[("If-None-Match", &etag)],
        )
        .await;
    assert_eq!(still_cached.status, StatusCode::NOT_MODIFIED);

    // Moving `production` changes the resolved version and therefore the validator.
    app.put(
        &format!("/v1/projects/{project}/prompts/{prompt_id}/labels/production"),
        json!({"version": 2}),
        Auth::Cookie(&cookie),
    )
    .await;
    let moved = app.get(&path, Auth::Bearer(&key)).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    assert_eq!(moved.json()["versions"][0]["version"], 2);
    let moved_etag = moved.header(header::ETAG).unwrap().to_owned();
    assert_ne!(moved_etag, etag);
    let revalidated = app
        .send_with(
            Method::GET,
            &path,
            None,
            Auth::Bearer(&key),
            &[("If-None-Match", &etag)],
        )
        .await;
    assert_eq!(revalidated.status, StatusCode::OK);
    assert_eq!(revalidated.json()["versions"][0]["version"], 2);

    app.shutdown().await;
}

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

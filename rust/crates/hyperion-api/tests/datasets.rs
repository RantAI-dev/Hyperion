#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Datasets: items, version bumps, import/export round trips, and cases from items.
mod common;

use axum::http::{Method, StatusCode};
use common::{Auth, TestApp};
use serde_json::{Value, json};

async fn dataset(app: &TestApp, cookie: &str, project: &str, key: &str) -> String {
    let reply = app
        .post(
            &format!("/v1/projects/{project}/datasets"),
            json!({"key": key, "name": key, "description": "a set"}),
            Auth::Cookie(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    common::id_of(&reply.json(), "/id")
}

#[tokio::test]
async fn items_change_and_every_change_moves_the_version() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let dataset_id = dataset(&app, &cookie, &project, "support").await;

    let added = app
        .post(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/items"),
            json!({"items": [{
                "input": "How do refunds work?",
                "expected": "Within 30 days.",
                "context": ["refund policy"],
                "metadata": {"locale": "en"}
            }]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    let item_id = common::id_of(&added.json(), "/data/0/id");

    let detail = app
        .get(
            &format!("/v1/projects/{project}/datasets/{dataset_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK);
    let body = detail.json();
    assert_eq!(body["version"], 2);
    assert_eq!(body["itemCount"], 1);
    assert_eq!(body["items"][0]["input"], "How do refunds work?");
    assert_eq!(body["items"][0]["context"][0], "refund policy");

    let removed = app
        .delete(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/items/{item_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);

    let after = app
        .get(
            &format!("/v1/projects/{project}/datasets/{dataset_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(after.json()["version"], 3);
    assert_eq!(after.json()["itemCount"], 0);
    assert!(after.json()["items"].as_array().unwrap().is_empty());

    let missing = app
        .get(
            &format!("/v1/projects/{project}/datasets/{}", uuid::Uuid::now_v7()),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn jsonl_import_names_the_bad_line_and_inserts_nothing() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let dataset_id = dataset(&app, &cookie, &project, "support").await;

    let body = "{\"input\":\"one\"}\n{\"expected\":\"no input here\"}\n".to_owned();
    let bad = app
        .send_typed(
            Method::POST,
            &format!("/v1/projects/{project}/datasets/{dataset_id}/import"),
            body,
            "application/x-ndjson",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(bad.code(), "invalid_request");
    let json = bad.json();
    assert_eq!(json["error"]["errors"][0]["field"], "line 2");
    assert_eq!(json["error"]["details"]["errors"][0]["line"], 2);

    let unchanged = app
        .get(
            &format!("/v1/projects/{project}/datasets/{dataset_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unchanged.json()["version"], 1);
    assert_eq!(unchanged.json()["itemCount"], 0);

    let good = app
        .send_typed(
            Method::POST,
            &format!("/v1/projects/{project}/datasets/{dataset_id}/import"),
            "{\"input\":\"one\",\"expected\":\"1\"}\n{\"input\":\"two\"}\n".to_owned(),
            "application/x-ndjson",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(good.status, StatusCode::OK, "{}", good.body);
    assert_eq!(good.json()["data"].as_array().unwrap().len(), 2);

    app.shutdown().await;
}

#[tokio::test]
async fn csv_import_exports_and_imports_again() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let first = dataset(&app, &cookie, &project, "first").await;

    let csv = "input,expected,context,metadata\n\
               hello,hi,\"[\"\"a\"\",\"\"b\"\"]\",\"{\"\"locale\"\":\"\"en\"\"}\"\n\
               bye,goodbye,plain|context,{}\n";
    let imported = app
        .send_typed(
            Method::POST,
            &format!("/v1/projects/{project}/datasets/{first}/import"),
            csv.to_owned(),
            "text/csv",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{}", imported.body);
    assert_eq!(imported.json()["data"].as_array().unwrap().len(), 2);

    let exported = app
        .get(
            &format!("/v1/projects/{project}/datasets/{first}/export.jsonl"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);
    let lines: Vec<&str> = exported.body.lines().collect();
    assert_eq!(lines.len(), 2);
    let first_line: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first_line["input"], "hello");
    assert_eq!(first_line["context"][1], "b");

    let second = dataset(&app, &cookie, &project, "second").await;
    let round_trip = app
        .send_typed(
            Method::POST,
            &format!("/v1/projects/{project}/datasets/{second}/import"),
            exported.body.clone(),
            "application/x-ndjson",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(round_trip.status, StatusCode::OK, "{}", round_trip.body);
    let detail = app
        .get(
            &format!("/v1/projects/{project}/datasets/{second}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(detail.json()["itemCount"], 2);
    assert_eq!(detail.json()["items"][0]["input"], "hello");

    app.shutdown().await;
}

#[tokio::test]
async fn to_suite_turns_each_item_into_a_case_with_the_assertions() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let dataset_id = dataset(&app, &cookie, &project, "support").await;
    app.post(
        &format!("/v1/projects/{project}/datasets/{dataset_id}/items"),
        json!({"items": [{"input": "one"}, {"input": "two"}]}),
        Auth::Cookie(&cookie),
    )
    .await;
    let suite = app
        .create_suite(
            &cookie,
            &project,
            "from-data",
            "org",
            None,
            &["manual"],
            None,
        )
        .await;

    let created = app
        .post(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/to-suite"),
            json!({"suiteId": suite, "assert": [{"type": "contains", "value": "x"}]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["data"].as_array().unwrap().len(), 2);

    let detail = app
        .get(
            &format!("/v1/projects/{project}/suites/{suite}"),
            Auth::Cookie(&cookie),
        )
        .await;
    let cases = detail.json()["cases"].as_array().unwrap().clone();
    assert_eq!(cases.len(), 2);
    assert_eq!(cases[0]["spec"]["assert"][0]["type"], "contains");

    let again = app
        .post(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/to-suite"),
            json!({"suiteId": suite, "assert": []}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);

    app.shutdown().await;
}

#[tokio::test]
async fn more_than_a_thousand_items_is_refused() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let dataset_id = dataset(&app, &cookie, &project, "support").await;

    let items: Vec<Value> = (0..1_001)
        .map(|index| json!({"input": format!("row {index}")}))
        .collect();
    let reply = app
        .post(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/items"),
            json!({"items": items}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_request");

    app.shutdown().await;
}

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Judges: the secret must exist, only one default per project, calibration items, and the job.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;
use uuid::Uuid;

async fn project(app: &TestApp, cookie: &str, org: &str) -> String {
    app.create_project(cookie, org, "Support").await
}

#[tokio::test]
async fn a_judge_names_an_existing_secret_and_one_stays_default() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    app.put(
        &format!("/v1/projects/{project}/secrets/OPENAI_KEY"),
        json!({"value": "sk-test"}),
        Auth::Cookie(&cookie),
    )
    .await;

    let missing = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"apiKeySecret": "NOT_SET"},
                "isDefault": true
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{}", missing.body);
    assert_eq!(missing.code(), "invalid_request");

    let first = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "first",
                "name": "First",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"apiKeySecret": "OPENAI_KEY"},
                "isDefault": true
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    assert_eq!(first.json()["isDefault"], true);
    let first_id = common::id_of(&first.json(), "/id");

    let second = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "second",
                "name": "Second",
                "provider": "anthropic",
                "model": "claude-3-5-haiku",
                "config": {},
                "isDefault": true
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);

    let list = app
        .get(
            &format!("/v1/projects/{project}/judges"),
            Auth::Cookie(&cookie),
        )
        .await;
    let data = list.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 2);
    assert_eq!(
        data.iter()
            .filter(|judge| judge["isDefault"] == true)
            .count(),
        1
    );

    let patched = app
        .patch(
            &format!("/v1/projects/{project}/judges/{first_id}"),
            json!({"isDefault": true}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.json()["isDefault"], true);

    let list = app
        .get(
            &format!("/v1/projects/{project}/judges"),
            Auth::Cookie(&cookie),
        )
        .await;
    let defaults = list
        .json()
        .get("data")
        .and_then(|data| data.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|judge| judge["isDefault"] == true)
        .count();
    assert_eq!(defaults, 1);

    app.shutdown().await;
}

#[tokio::test]
async fn calibration_items_round_trip_and_calibrate_enqueues_a_job() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");

    let item = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            json!({
                "assertion": {"type": "llm_rubric", "value": "answers politely"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(item.status, StatusCode::CREATED, "{}", item.body);
    let item_id = common::id_of(&item.json(), "/id");

    let listed = app
        .get(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);

    let patched = app
        .patch(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items/{item_id}"),
            json!({"humanValue": 0.4}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.json()["humanValue"], 0.4);

    let accepted = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibrate"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{}", accepted.body);
    let job_id = common::id_of(&accepted.json(), "/jobId");
    assert!(!job_id.is_empty());

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let payload: Option<String> = sqlx::query_scalar(
        "select payload->>'judgeId' from jobs where org_id = $1 and id = $2 and kind = 'judge_calibrate'",
    )
    .bind(org_id)
    .bind(Uuid::parse_str(&job_id).unwrap())
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    assert_eq!(payload.as_deref(), Some(judge_id.as_str()));
    tx.commit().await.unwrap();

    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items/{item_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    app.shutdown().await;
}

#[tokio::test]
async fn a_bad_calibration_assertion_is_refused_at_the_assertion_path() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");
    let path = format!("/v1/projects/{project}/judges/{judge_id}/calibration-items");

    // Any JSON object used to pass here; a bad template reference broke the whole calibrate job.
    let bad_template = app
        .post(
            &path,
            json!({
                "assertion": {"type": "template", "template": "nope"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        bad_template.status,
        StatusCode::BAD_REQUEST,
        "{}",
        bad_template.body
    );
    bad_template.assert_invalid_fields(&["/assertion/0/template"]);

    let bad_version = app
        .post(
            &path,
            json!({
                "assertion": {"type": "template", "template": "helpfulness", "version": 99},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    bad_version.assert_invalid_fields(&["/assertion/0/version"]);

    let not_an_assertion = app
        .post(
            &path,
            json!({
                "assertion": {"type": "not_a_rule"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    not_an_assertion.assert_invalid_fields(&["/assertion"]);

    // A valid template assertion stores fine, pinned or not.
    let good = app
        .post(
            &path,
            json!({
                "assertion": {"type": "template", "template": "helpfulness"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(good.status, StatusCode::CREATED, "{}", good.body);
    let good_id = common::id_of(&good.json(), "/id");

    // Patching a hand-made item to a bad assertion is refused too.
    let bad_patch = app
        .patch(
            &format!("{path}/{good_id}"),
            json!({"assertion": {"type": "template", "template": "nope"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    bad_patch.assert_invalid_fields(&["/assertion/0/template"]);

    app.shutdown().await;
}

#[tokio::test]
async fn a_template_items_assertion_cannot_be_patched_but_its_tool_calls_can() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");

    let installed = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/templates"),
            json!({"template": "tool_selection", "languages": ["en"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(installed.status, StatusCode::ACCEPTED, "{}", installed.body);
    let items = app
        .get(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            Auth::Cookie(&cookie),
        )
        .await;
    let first = items.json()["data"][0].clone();
    let item_id = common::id_of(&first, "/id");
    let path = format!("/v1/projects/{project}/judges/{judge_id}/calibration-items/{item_id}");

    // An item copied from a template keeps the template's assertion.
    let refused = app
        .patch(
            &path,
            json!({"assertion": {"type": "template", "template": "helpfulness"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    refused.assert_invalid_fields(&["/assertion"]);

    // Its tool calls can be patched back: a GET-ed item is PATCH-able.
    let patched = app
        .patch(
            &path,
            json!({"toolCalls": [{"name": "lookup", "arguments": {}}]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.json()["toolCalls"][0]["name"], "lookup");

    // Tool calls are a list; anything else is a field error.
    let bad_calls = app
        .patch(&path, json!({"toolCalls": {}}), Auth::Cookie(&cookie))
        .await;
    bad_calls.assert_invalid_fields(&["/toolCalls"]);

    app.shutdown().await;
}

#[tokio::test]
async fn a_calibration_value_outside_the_unit_range_is_refused() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");

    let reply = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            json!({
                "assertion": {"type": "llm_rubric", "value": "x"},
                "input": "hi",
                "output": "hello",
                "humanValue": 1.5
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn an_unknown_setting_is_refused_at_its_key() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;

    let refused = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"temprature": 0.2}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    refused.assert_invalid_fields(&["/config/temprature"]);

    app.shutdown().await;
}

#[tokio::test]
async fn every_bad_setting_is_reported_together() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;

    // The out-of-range temperature, the missing secret and the misspelt key are all reported in the
    // one response: a config error must not hide a secret problem.
    let refused = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"temperature": 3.0, "apiKeySecret": "NOT_SET", "temprature": 0.2}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    refused.assert_invalid_fields(&[
        "/config/apiKeySecret",
        "/config/temperature",
        "/config/temprature",
    ]);

    app.shutdown().await;
}

#[tokio::test]
async fn a_setting_of_the_wrong_type_is_refused_at_its_key() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;

    let refused = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"baseUrl": 12, "temperature": "hot"}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    refused.assert_invalid_fields(&["/config/baseUrl", "/config/temperature"]);

    app.shutdown().await;
}

#[tokio::test]
async fn a_stored_judge_with_an_unknown_setting_still_reads() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;

    let judge_id = Uuid::now_v7();
    let mut tx = app
        .db
        .db
        .tenant(Uuid::parse_str(&org).unwrap())
        .await
        .unwrap();
    sqlx::query(
        "insert into judges (id, org_id, project_id, key, name, provider, model, config, is_default)
         values ($1, $2, $3, 'stored', 'Stored', 'openai', 'gpt-4o-mini', $4, true)",
    )
    .bind(judge_id)
    .bind(Uuid::parse_str(&org).unwrap())
    .bind(Uuid::parse_str(&project).unwrap())
    .bind(json!({
        "baseUrl": "https://api.example.com/v1",
        "temperature": 0.2,
        "temprature": 0.5
    }))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let listed = app
        .get(
            &format!("/v1/projects/{project}/judges"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let judge = listed.json()["data"][0].clone();
    assert_eq!(judge["config"]["baseUrl"], "https://api.example.com/v1");
    assert_eq!(judge["config"]["temperature"], 0.2);

    app.shutdown().await;
}

#[tokio::test]
async fn a_judge_base_url_cannot_point_at_a_private_or_metadata_address() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let path = format!("/v1/projects/{project}/judges");

    let private = app
        .post(
            &path,
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"baseUrl": "https://127.0.0.1:8080/v1"}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(private.status, StatusCode::BAD_REQUEST, "{}", private.body);
    assert_eq!(private.code(), "invalid_request");

    let created = app
        .post(
            &path,
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"baseUrl": "https://api.example.com/v1"}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let judge_id = common::id_of(&created.json(), "/id");

    for base_url in [
        "https://169.254.169.254/v1",
        "https://metadata.google.internal/v1",
    ] {
        let patched = app
            .patch(
                &format!("/v1/projects/{project}/judges/{judge_id}"),
                json!({"config": {"baseUrl": base_url}}),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(
            patched.status,
            StatusCode::BAD_REQUEST,
            "{base_url} was accepted: {}",
            patched.body
        );
    }

    app.shutdown().await;
}

#[tokio::test]
async fn a_calibration_item_refuses_a_conversation_metric() {
    // A calibration item is one input and one output; a conversation metric cannot score it.
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = project(&app, &cookie, &org).await;
    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");
    let item = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            json!({
                "assertion": {"type": "turn_relevancy"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.9
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    item.assert_invalid_fields(&["/assertion"]);
    app.shutdown().await;
}

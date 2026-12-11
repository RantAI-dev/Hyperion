#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Ready-made judge templates: the read-only catalogue and installing one into a judge.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;
use uuid::Uuid;

async fn settle() -> (TestApp, String, String, String) {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    (app, cookie, org, project)
}

async fn make_judge(app: &TestApp, cookie: &str, project: &str) -> String {
    let reply = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    common::id_of(&reply.json(), "/id")
}

#[tokio::test]
async fn the_catalogue_lists_every_template_with_its_calibration_size() {
    let (app, cookie, _org, _project) = settle().await;

    let listed = app.get("/v1/judge-templates", Auth::Cookie(&cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let data = listed.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 16);
    let helpfulness = data
        .iter()
        .find(|entry| entry["key"] == "helpfulness")
        .unwrap();
    assert_eq!(helpfulness["version"], 1);
    assert_eq!(helpfulness["kind"], "llm_rubric");
    assert_eq!(helpfulness["needs"], json!(["input", "output"]));
    assert_eq!(helpfulness["languages"], json!(["en", "id"]));
    assert_eq!(helpfulness["calibrationSize"]["en"], 12);
    assert_eq!(helpfulness["calibrationSize"]["id"], 12);
    let faithfulness = data
        .iter()
        .find(|entry| entry["key"] == "faithfulness")
        .unwrap();
    assert_eq!(faithfulness["kind"], "faithfulness");
    assert_eq!(faithfulness["needs"], json!(["input", "output", "context"]));

    assert!(listed.json()["nextCursor"].is_null());

    app.shutdown().await;
}

#[tokio::test]
async fn a_template_detail_includes_its_calibration_examples() {
    let (app, cookie, _org, _project) = settle().await;

    let detail = app
        .get("/v1/judge-templates/tool_selection", Auth::Cookie(&cookie))
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let body = detail.json();
    assert_eq!(body["key"], "tool_selection");
    assert_eq!(body["version"], 1);
    assert_eq!(body["needs"], json!(["input", "tool_calls"]));
    assert_eq!(body["calibration"].as_array().unwrap().len(), 24);
    assert!(
        body["calibration"][1]["toolCalls"]
            .as_array()
            .unwrap()
            .iter()
            .all(|call| call.get("name").is_some())
    );

    let pinned = app
        .get(
            "/v1/judge-templates/helpfulness?version=1",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(pinned.status, StatusCode::OK, "{}", pinned.body);

    let missing_key = app
        .get("/v1/judge-templates/nope", Auth::Cookie(&cookie))
        .await;
    assert_eq!(missing_key.status, StatusCode::NOT_FOUND);
    assert_eq!(missing_key.code(), "not_found");

    let missing_version = app
        .get(
            "/v1/judge-templates/helpfulness?version=99",
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(missing_version.status, StatusCode::NOT_FOUND);
    assert_eq!(missing_version.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn installing_copies_examples_and_enqueues_calibration() {
    let (app, cookie, org, project) = settle().await;
    let judge = make_judge(&app, &cookie, &project).await;

    let installed = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "register_id", "languages": ["id"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(installed.status, StatusCode::ACCEPTED, "{}", installed.body);
    assert_eq!(installed.json()["added"], 12);
    assert!(!common::id_of(&installed.json(), "/jobId").is_empty());

    let items = app
        .get(
            &format!("/v1/projects/{project}/judges/{judge}/calibration-items"),
            Auth::Cookie(&cookie),
        )
        .await;
    let rows = items.json()["data"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 12);
    assert!(
        rows.iter()
            .all(|item| item["template"]["key"] == "register_id")
    );
    assert!(rows.iter().all(|item| item["template"]["version"] == 1));
    assert!(rows.iter().all(|item| item["template"]["language"] == "id"));
    assert!(rows.iter().all(|item| item["toolCalls"].is_array()));

    // Installing again adds nothing but still enqueues calibration.
    let again = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "register_id", "languages": ["id"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(again.status, StatusCode::ACCEPTED, "{}", again.body);
    assert_eq!(again.json()["added"], 0);
    let items = app
        .get(
            &format!("/v1/projects/{project}/judges/{judge}/calibration-items"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(items.json()["data"].as_array().unwrap().len(), 12);

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let (job_kinds, item_count): (Option<String>, i64) = sqlx::query_as(
        "select
            (select payload->>'judgeId' from jobs where org_id = $1 and kind = 'judge_calibrate' limit 1),
            (select count(*) from judge_calibration_items where org_id = $1)",
    )
    .bind(org_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(job_kinds.as_deref(), Some(judge.as_str()));
    assert_eq!(item_count, 12);

    app.shutdown().await;
}

#[tokio::test]
async fn installing_while_a_calibrate_job_runs_queues_a_follow_up() {
    let (app, cookie, org, project) = settle().await;
    let judge = make_judge(&app, &cookie, &project).await;
    let org_id = Uuid::parse_str(&org).unwrap();

    // A calibrate job is already running for this judge: the shared dedupe key would return its
    // id, and the running job saw only the items that existed when it started.
    let running_id = {
        let mut tx = app.db.db.tenant(org_id).await.unwrap();
        let job_id = hyperion_db::repo::jobs::enqueue(
            &mut tx,
            &hyperion_db::repo::jobs::NewJob {
                org_id,
                project_id: Some(Uuid::parse_str(&project).unwrap()),
                kind: "judge_calibrate",
                payload: &serde_json::json!({"judgeId": judge}),
                dedupe_key: Some(&format!("judge_calibrate:{judge}")),
                run_after: None,
            },
        )
        .await
        .unwrap();
        sqlx::query("update jobs set status = 'running' where id = $1")
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        job_id
    };

    let installed = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "helpfulness", "languages": ["en"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(installed.status, StatusCode::ACCEPTED, "{}", installed.body);
    let returned = common::id_of(&installed.json(), "/jobId");
    assert_ne!(
        returned,
        running_id.to_string(),
        "the response must name the job that will score the new items"
    );

    // Exactly one follow-up, queued, and it is the job the response named.
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let (follow_up, follow_up_status): (Option<String>, Option<String>) = sqlx::query_as(
        "select id::text, status from jobs
         where org_id = $1 and dedupe_key = $2 and status in ('queued', 'running')",
    )
    .bind(org_id)
    .bind(format!("judge_calibrate:{judge}:next"))
    .fetch_optional(&mut *tx)
    .await
    .unwrap()
    .map(|(id, status)| (Some(id), Some(status)))
    .unwrap_or((None, None));
    tx.commit().await.unwrap();
    assert_eq!(follow_up.as_deref(), Some(returned.as_str()));
    assert_eq!(follow_up_status.as_deref(), Some("queued"));

    // A second install while the job still runs must not queue a second follow-up: at most one is
    // ever queued, and it already covers the newer items.
    let second = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "helpfulness", "languages": ["en"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::ACCEPTED, "{}", second.body);
    assert_eq!(common::id_of(&second.json(), "/jobId"), returned);

    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "select count(*)::bigint from jobs
         where org_id = $1 and dedupe_key = $2 and status in ('queued', 'running')",
    )
    .bind(org_id)
    .bind(format!("judge_calibrate:{judge}:next"))
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(count, 1, "at most one follow-up is ever queued");

    app.shutdown().await;
}

#[tokio::test]
async fn an_empty_languages_list_is_a_field_error() {
    let (app, cookie, _org, project) = settle().await;
    let judge = make_judge(&app, &cookie, &project).await;

    let reply = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "helpfulness", "languages": []}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    reply.assert_invalid_fields(&["/languages"]);

    app.shutdown().await;
}

#[tokio::test]
async fn the_catalogue_list_honours_limit_and_cursor() {
    let (app, cookie, _org, _project) = settle().await;

    let first = app
        .get("/v1/judge-templates?limit=5", Auth::Cookie(&cookie))
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.json()["data"].as_array().unwrap().len(), 5);
    let cursor = first.json()["nextCursor"].as_str().unwrap().to_owned();
    let keys_of = |body: &serde_json::Value| -> Vec<String> {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["key"].as_str().unwrap().to_owned())
            .collect()
    };
    let first_keys = keys_of(&first.json());

    let second = app
        .get(
            &format!("/v1/judge-templates?limit=5&cursor={cursor}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert_eq!(second.json()["data"].as_array().unwrap().len(), 5);
    let second_keys = keys_of(&second.json());
    for key in &first_keys {
        assert!(!second_keys.contains(key), "pages must not overlap");
    }

    let last = app
        .get("/v1/judge-templates?limit=200", Auth::Cookie(&cookie))
        .await;
    assert_eq!(last.json()["data"].as_array().unwrap().len(), 16);
    assert!(last.json()["nextCursor"].is_null());

    let bad_limit = app
        .get("/v1/judge-templates?limit=0", Auth::Cookie(&cookie))
        .await;
    bad_limit.assert_invalid_fields(&["/limit"]);

    let bad_cursor = app
        .get(
            "/v1/judge-templates?cursor=not-a-cursor",
            Auth::Cookie(&cookie),
        )
        .await;
    bad_cursor.assert_invalid_fields(&["/cursor"]);

    app.shutdown().await;
}

#[tokio::test]
async fn an_unknown_template_or_version_is_a_field_error() {
    let (app, cookie, _org, project) = settle().await;
    let judge = make_judge(&app, &cookie, &project).await;

    let unknown = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "nope"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.body);
    assert_eq!(unknown.code(), "invalid_request");
    let unknown_body = unknown.json();
    let errors = unknown_body["error"]["errors"].as_array().unwrap();
    assert_eq!(errors[0]["field"], "/template");

    let wrong_version = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "helpfulness", "version": 99}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        wrong_version.status,
        StatusCode::BAD_REQUEST,
        "{}",
        wrong_version.body
    );
    let wrong_version_body = wrong_version.json();
    let errors = wrong_version_body["error"]["errors"].as_array().unwrap();
    assert_eq!(errors[0]["field"], "/version");

    let wrong_language = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge}/templates"),
            json!({"template": "helpfulness", "languages": ["fr"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        wrong_language.status,
        StatusCode::BAD_REQUEST,
        "{}",
        wrong_language.body
    );
    let wrong_language_body = wrong_language.json();
    let errors = wrong_language_body["error"]["errors"].as_array().unwrap();
    assert_eq!(errors[0]["field"], "/languages/0");

    app.shutdown().await;
}

#[tokio::test]
async fn another_orgs_judge_is_not_found_for_install_and_items() {
    let (app, cookie_a, _org_a, project_a) = settle().await;
    let judge_a = make_judge(&app, &cookie_a, &project_a).await;

    let (cookie_b, signup_b) = app.signup("other@example.com", "Beta").await;
    let org_b = common::id_of(&signup_b, "/org/id");
    let project_b = app.create_project(&cookie_b, &org_b, "Support").await;

    let items = app
        .get(
            &format!("/v1/projects/{project_b}/judges/{judge_a}/calibration-items"),
            Auth::Cookie(&cookie_b),
        )
        .await;
    assert_eq!(items.status, StatusCode::NOT_FOUND);
    assert_eq!(items.code(), "not_found");

    let install = app
        .post(
            &format!("/v1/projects/{project_b}/judges/{judge_a}/templates"),
            json!({"template": "helpfulness"}),
            Auth::Cookie(&cookie_b),
        )
        .await;
    assert_eq!(install.status, StatusCode::NOT_FOUND);
    assert_eq!(install.code(), "not_found");

    app.shutdown().await;
}

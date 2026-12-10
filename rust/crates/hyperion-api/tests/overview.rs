#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! The project overview and the public suite schema.

mod common;

use axum::http::{StatusCode, header};
use common::{Auth, TestApp, id_of, summary};
use serde_json::json;

struct Settled {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
}

async fn settle() -> Settled {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    Settled {
        app,
        cookie,
        org_id,
        project_id,
    }
}

async fn suite_for(setup: &Settled, target_id: &str, key: &str) -> String {
    let suite_id = setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            key,
            "agent",
            Some(target_id),
            &["manual"],
            None,
        )
        .await;
    let case = setup
        .app
        .post(
            &format!("/v1/projects/{}/suites/{suite_id}/cases", setup.project_id),
            json!({"spec": {"key": "greeting", "input": "hello"}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    suite_id
}

async fn run_and_finish(
    setup: &Settled,
    suite_id: &str,
    target_id: &str,
    pass_rate: f64,
) -> String {
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            json!({"suiteId": suite_id, "targetId": target_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .finish_run(
            &setup.org_id,
            &run_id,
            &summary(pass_rate, 1, 1),
            None,
            None,
        )
        .await;
    run_id
}

#[tokio::test]
async fn the_overview_reads_every_target_in_a_page_of_sections() {
    let setup = settle().await;
    let target_a = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "agent-a")
        .await;
    let target_b = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "agent-b")
        .await;
    let suite_a = suite_for(&setup, &target_a, "suite-a").await;
    let suite_b = suite_for(&setup, &target_b, "suite-b").await;

    let first = run_and_finish(&setup, &suite_a, &target_a, 0.5).await;
    let latest = run_and_finish(&setup, &suite_a, &target_a, 1.0).await;
    let other = run_and_finish(&setup, &suite_b, &target_b, 0.0).await;

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/overview", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    let targets = body["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 2);
    let a = targets
        .iter()
        .find(|row| row["target"]["id"] == target_a)
        .unwrap();
    assert_eq!(a["latestRun"]["id"], latest);
    assert_eq!(a["previousRun"]["id"], first);
    assert!(a["latestRun"]["summary"]["passRate"].as_f64().unwrap() > 0.9);
    assert!((a["passRateDelta"].as_f64().unwrap() - 0.5).abs() < 1e-9);
    assert_eq!(a["openAlerts"], 0);
    assert!(a["latestVersion"].is_null());
    let b = targets
        .iter()
        .find(|row| row["target"]["id"] == target_b)
        .unwrap();
    assert_eq!(b["latestRun"]["id"], other);
    assert!(b["previousRun"].is_null());
    assert!(b["passRateDelta"].is_null());

    assert_eq!(body["recentRuns"].as_array().unwrap().len(), 3);
    assert_eq!(body["tracesLast24h"], 0);
    assert_eq!(body["feedbackNegativeLast24h"], 0);
    assert_eq!(body["costMicroUsdLast24h"], 0);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_overview_includes_more_than_one_page_of_targets() {
    let setup = settle().await;
    let org_id = uuid::Uuid::parse_str(&setup.org_id).unwrap();
    let project_id = uuid::Uuid::parse_str(&setup.project_id).unwrap();
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let config = json!({});
    for index in 0..201 {
        let key = format!("agent-{index}");
        hyperion_db::repo::targets::create(
            &mut tx,
            &hyperion_db::repo::targets::NewTarget {
                org_id,
                project_id,
                key: &key,
                name: &key,
                description: "",
                kind: "http",
                config: &config,
                is_redteam_allowed: false,
            },
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/overview", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["targets"].as_array().unwrap().len(), 201);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_overview_is_closed_to_another_tenant() {
    let setup = settle().await;
    let (other_cookie, other) = setup.app.signup("other@example.com", "Other").await;
    let other_org = id_of(&other, "/org/id");
    let other_project = setup
        .app
        .create_project(&other_cookie, &other_org, "Elsewhere")
        .await;
    let hidden = setup
        .app
        .get(
            &format!("/v1/projects/{}/overview", setup.project_id),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.code(), "not_found");

    let own = setup
        .app
        .get(
            &format!("/v1/projects/{other_project}/overview"),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK);
    assert_eq!(own.json()["targets"].as_array().unwrap().len(), 0);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_suite_schema_is_public_and_cached() {
    let app = TestApp::new().await;
    let reply = app.get("/v1/schemas/suite", Auth::None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        Some("application/schema+json")
    );
    assert_eq!(
        reply.header(header::CACHE_CONTROL),
        Some("public, max-age=3600")
    );
    assert!(reply.body.contains("\"$schema\""));
    assert!(reply.body.contains("\"properties\""));
    app.shutdown().await;
}

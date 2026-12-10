#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Monitors: SLO validation, alerts with their SLO, and webhooks whose secret is shown once.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn an_slo_is_validated_and_can_be_updated_and_deleted() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/slos");

    let bad_objective = app
        .post(
            &path,
            json!({
                "name": "Quality",
                "indicator": "error_rate",
                "comparator": "lte",
                "objective": 1.5,
                "windowMinutes": 60
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad_objective.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_objective.code(), "invalid_request");

    let bad_indicator = app
        .post(
            &path,
            json!({
                "name": "Quality",
                "indicator": "vibes",
                "comparator": "lte",
                "objective": 0.1,
                "windowMinutes": 60
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad_indicator.status, StatusCode::BAD_REQUEST);

    let bad_window = app
        .post(
            &path,
            json!({
                "name": "Quality",
                "indicator": "online_metric:helpfulness",
                "comparator": "gte",
                "objective": 0.8,
                "windowMinutes": 1
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad_window.status, StatusCode::BAD_REQUEST);

    let created = app
        .post(
            &path,
            json!({
                "name": "Quality",
                "indicator": "online_metric:helpfulness",
                "comparator": "gte",
                "objective": 0.8,
                "windowMinutes": 60,
                "isEnabled": true
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let slo_id = common::id_of(&created.json(), "/id");
    assert_eq!(created.json()["state"], "ok");

    let patched = app
        .patch(
            &format!("/v1/projects/{project}/slos/{slo_id}"),
            json!({"name": "Answer quality", "objective": 0.9}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.json()["name"], "Answer quality");

    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);

    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/slos/{slo_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    app.shutdown().await;
}

#[tokio::test]
async fn an_slo_target_must_be_in_the_project() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let other = app.create_project(&cookie, &org, "Other").await;
    let other_target = app.create_target(&cookie, &other, "other-agent").await;

    let reply = app
        .post(
            &format!("/v1/projects/{project}/slos"),
            json!({
                "name": "Quality",
                "targetId": other_target,
                "indicator": "error_rate",
                "comparator": "lte",
                "objective": 0.1,
                "windowMinutes": 60
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn alerts_carry_their_slo_and_filter_by_state() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let slo = app
        .post(
            &format!("/v1/projects/{project}/slos"),
            json!({
                "name": "Quality",
                "indicator": "error_rate",
                "comparator": "lte",
                "objective": 0.1,
                "windowMinutes": 60
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    let slo_id = common::id_of(&slo.json(), "/id");

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into alerts (id, org_id, project_id, slo_id, state, value, fired_at)
         values ($1, $2, $3, $4, 'firing', 0.4, now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(Uuid::parse_str(&project).unwrap())
    .bind(Uuid::parse_str(&slo_id).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let firing = app
        .get(
            &format!("/v1/projects/{project}/alerts?state=firing"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(firing.status, StatusCode::OK, "{}", firing.body);
    let data = firing.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["slo"]["name"], "Quality");
    assert_eq!(data[0]["state"], "firing");

    let bogus = app
        .get(
            &format!("/v1/projects/{project}/alerts?state=nope"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bogus.status, StatusCode::BAD_REQUEST);

    app.shutdown().await;
}

#[tokio::test]
async fn a_webhook_uses_https_and_shows_its_secret_once() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/webhooks");

    let insecure = app
        .post(
            &path,
            json!({"url": "http://example.com/hook", "eventTypes": ["run.completed"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        insecure.status,
        StatusCode::BAD_REQUEST,
        "{}",
        insecure.body
    );
    assert_eq!(insecure.code(), "invalid_request");

    let created = app
        .post(
            &path,
            json!({"url": "https://example.com/hook", "eventTypes": ["run.completed"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let secret = created.json()["secret"].as_str().unwrap().to_owned();
    assert_eq!(secret.len(), 64);
    let webhook_id = common::id_of(&created.json(), "/webhook/id");

    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);
    assert!(listed.json()["data"][0].get("secret").is_none());

    let tested = app
        .post(
            &format!("/v1/projects/{project}/webhooks/{webhook_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::ACCEPTED, "{}", tested.body);
    let job_id = common::id_of(&tested.json(), "/jobId");

    let org_id = Uuid::parse_str(&org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let payload: Option<String> = sqlx::query_scalar(
        "select payload->>'eventType' from jobs where org_id = $1 and id = $2 and kind = 'webhook'",
    )
    .bind(org_id)
    .bind(Uuid::parse_str(&job_id).unwrap())
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    assert_eq!(payload.as_deref(), Some("ping"));
    tx.commit().await.unwrap();

    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/webhooks/{webhook_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    app.shutdown().await;
}

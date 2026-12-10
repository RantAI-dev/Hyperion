#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Annotation: a claim is a lease, only the claimer may close an item, and an empty queue is 204.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use hyperion_db::repo::annotation;
use serde_json::json;
use uuid::Uuid;

async fn queue(app: &TestApp, cookie: &str, project: &str) -> String {
    let reply = app
        .post(
            &format!("/v1/projects/{project}/annotation-queues"),
            json!({"name": "Review", "description": "bad answers", "rubric": []}),
            Auth::Cookie(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    common::id_of(&reply.json(), "/id")
}

async fn seed_trace(app: &TestApp, org: &str, project: &str, trace_id: &str) {
    let org_id = Uuid::parse_str(org).unwrap();
    let project_id = Uuid::parse_str(project).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into traces (id, org_id, project_id, trace_id, input, output, started_at)
         values ($1, $2, $3, $4, $5, $6, now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .bind("what is the refund policy?")
    .bind("thirty days")
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn seed_item(app: &TestApp, org: &str, queue_id: &str, trace_id: &str) {
    let org_id = Uuid::parse_str(org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    annotation::create_item(
        &mut tx,
        org_id,
        Uuid::parse_str(queue_id).unwrap(),
        Some(trace_id),
        None,
        &json!({"reason": "feedback"}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn claim_label_skip_and_empty_queue() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let queue_id = queue(&app, &cookie, &project).await;
    seed_trace(&app, &org, &project, "trace-1").await;
    seed_item(&app, &org, &queue_id, "trace-1").await;
    seed_item(&app, &org, &queue_id, "trace-1").await;

    let next = app
        .get(
            &format!("/v1/projects/{project}/annotation-queues/{queue_id}/next"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(next.status, StatusCode::OK, "{}", next.body);
    assert_eq!(next.json()["input"], "what is the refund policy?");
    assert_eq!(next.json()["output"], "thirty days");
    assert_eq!(next.json()["reason"], "feedback");
    let first = common::id_of(&next.json(), "/id");

    let second = app
        .get(
            &format!("/v1/projects/{project}/annotation-queues/{queue_id}/next"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);

    let empty = app
        .get(
            &format!("/v1/projects/{project}/annotation-queues/{queue_id}/next"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(empty.status, StatusCode::NO_CONTENT);

    let labeled = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{first}/labels"),
            json!({"values": {"quality": 1}, "comment": "good"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(labeled.status, StatusCode::OK, "{}", labeled.body);
    assert_eq!(labeled.json()["values"]["quality"], 1);

    let twice = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{first}/labels"),
            json!({"values": {"quality": 1}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(twice.code(), "annotation_claimed");

    seed_item(&app, &org, &queue_id, "trace-1").await;
    let claimed = app
        .get(
            &format!("/v1/projects/{project}/annotation-queues/{queue_id}/next"),
            Auth::Cookie(&cookie),
        )
        .await;
    let third = common::id_of(&claimed.json(), "/id");
    let skipped = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{third}/skip"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(skipped.status, StatusCode::NO_CONTENT);
    let skip_again = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{third}/skip"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(skip_again.status, StatusCode::CONFLICT);
    assert_eq!(skip_again.code(), "annotation_claimed");

    app.shutdown().await;
}

#[tokio::test]
async fn two_reviewers_never_claim_the_same_item() {
    let app = TestApp::new().await;
    let (cookie_a, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie_a, &org, "Support").await;
    let queue_id = queue(&app, &cookie_a, &project).await;
    seed_trace(&app, &org, &project, "trace-1").await;

    let (cookie_b, _) = app.signup("reviewer@example.com", "Reviewer Org").await;
    let added = app
        .post(
            &format!("/v1/orgs/{org}/members"),
            json!({"email": "reviewer@example.com", "role": "member"}),
            Auth::Cookie(&cookie_a),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);

    seed_item(&app, &org, &queue_id, "trace-1").await;
    let next_path = format!("/v1/projects/{project}/annotation-queues/{queue_id}/next");
    let a_claims = app.get(&next_path, Auth::Cookie(&cookie_a));
    let b_claims = app.get(&next_path, Auth::Cookie(&cookie_b));
    let (a_claims, b_claims) = tokio::join!(a_claims, b_claims);
    let statuses = [a_claims.status, b_claims.status];
    assert!(
        statuses.contains(&StatusCode::OK) && statuses.contains(&StatusCode::NO_CONTENT),
        "both claimers answered {statuses:?}"
    );

    let claimed_by_a = a_claims.status == StatusCode::OK;
    let (holder, other) = if claimed_by_a {
        (&cookie_a, &cookie_b)
    } else {
        (&cookie_b, &cookie_a)
    };
    let held = if claimed_by_a {
        common::id_of(&a_claims.json(), "/id")
    } else {
        common::id_of(&b_claims.json(), "/id")
    };
    let refused = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{held}/labels"),
            json!({"values": {"quality": 0}}),
            Auth::Cookie(other),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), "annotation_claimed");

    let accepted = app
        .post(
            &format!("/v1/projects/{project}/annotation-items/{held}/labels"),
            json!({"values": {"quality": 0}}),
            Auth::Cookie(holder),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.body);

    app.shutdown().await;
}

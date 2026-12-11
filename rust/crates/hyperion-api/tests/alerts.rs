//! Alert channels: validation, the secret that never comes back, roles, the test message, and the
//! fan-out that a received event queues.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp, id_of};
use hyperion_providers::AlertEndpoints;
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn slack_url(server: &MockServer) -> String {
    format!("{}/services/T000/B000/abcd", server.uri())
}

fn pagerduty_key() -> &'static str {
    "abcdabcdabcdabcdabcdabcdabcdabcd"
}

fn endpoints(slack_base: String) -> AlertEndpoints {
    AlertEndpoints {
        slack_base_urls: vec![slack_base],
        ..AlertEndpoints::default()
    }
}

#[tokio::test]
async fn a_channel_is_validated_and_its_destination_never_returns() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/alert-channels");

    let wrong_host = app
        .post(
            &path,
            json!({"kind": "slack", "name": "On call", "url": "https://example.com/services/T/B/x", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    wrong_host.assert_invalid_fields(&["/url"]);

    let bad_pagerduty = app
        .post(
            &path,
            json!({
                "kind": "pagerduty",
                "name": "On call",
                "routingKey": "short",
                "eventTypes": ["feedback.received"]
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    bad_pagerduty.assert_invalid_fields(&["/eventTypes/0", "/routingKey"]);

    let secret_url = "https://hooks.slack.com/services/T000/B000/abcd";
    let created = app
        .post(
            &path,
            json!({"kind": "slack", "name": "On call", "url": secret_url, "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["hint"], "hooks.slack.com/…abcd");
    assert!(created.json().get("url").is_none());
    assert!(!created.body.contains("/services/T000"), "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);
    assert!(listed.json()["data"][0].get("url").is_none());
    assert!(!listed.body.contains("T000"), "{}", listed.body);

    let single = app
        .get(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(single.status, StatusCode::OK);
    assert!(!single.body.contains("T000"), "{}", single.body);

    let rotated = app
        .patch(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            json!({"url": "https://hooks.slack.com/services/T000/B000/wxyz"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.body);
    assert_eq!(rotated.json()["hint"], "hooks.slack.com/…wxyz");
    assert!(!rotated.body.contains("wxyz/"), "{}", rotated.body);

    // A PagerDuty row never shows the routing key, only its last four characters.
    let pagerduty = app
        .post(
            &path,
            json!({"kind": "pagerduty", "name": "Pages", "routingKey": pagerduty_key(), "region": "eu", "eventTypes": ["slo.breached", "slo.recovered"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(pagerduty.status, StatusCode::CREATED, "{}", pagerduty.body);
    assert_eq!(pagerduty.json()["region"], "eu");
    assert_eq!(pagerduty.json()["hint"], "…abcd");
    assert!(
        !pagerduty.body.contains(pagerduty_key()),
        "{}",
        pagerduty.body
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_viewer_reads_but_does_not_change_a_channel() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/alert-channels");
    let created = app
        .post(
            &path,
            json!({"kind": "slack", "name": "On call", "url": "https://hooks.slack.com/services/T000/B000/abcd", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let (viewer_cookie, _) = app.signup("viewer@example.com", "Viewer Org").await;
    let added = app
        .post(
            &format!("/v1/orgs/{org}/members"),
            json!({"email": "viewer@example.com", "role": "viewer"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);

    let read = app.get(&path, Auth::Cookie(&viewer_cookie)).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let created_by_viewer = app
        .post(
            &path,
            json!({"kind": "slack", "name": "Second", "url": "https://hooks.slack.com/services/T000/B000/defg", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&viewer_cookie),
        )
        .await;
    assert_eq!(created_by_viewer.status, StatusCode::FORBIDDEN);
    assert_eq!(created_by_viewer.code(), "permission_denied");
    let patched = app
        .patch(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            json!({"isEnabled": false}),
            Auth::Cookie(&viewer_cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::FORBIDDEN);
    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&viewer_cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::FORBIDDEN);
    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            Auth::Cookie(&viewer_cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::FORBIDDEN);

    app.shutdown().await;
}

#[tokio::test]
async fn a_slack_test_returns_the_provider_status_and_never_its_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/services/T000/B000/abcd"))
        .and(body_partial_json(
            json!({"text": "Hyperion test message for On call."}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok: provider-secret-detail"))
        .mount(&server)
        .await;
    let app = TestApp::with_alert_endpoints(endpoints(server.uri())).await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": slack_url(&server), "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.body);
    assert_eq!(tested.json()["isAccepted"], true);
    assert_eq!(tested.json()["statusCode"], 200);
    assert!(
        !tested.body.contains("provider-secret-detail"),
        "the provider's body must not come back: {}",
        tested.body
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_pagerduty_test_uses_the_region_endpoint_and_reports_a_refusal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/eu/v2/enqueue"))
        .respond_with(ResponseTemplate::new(202).set_body_string("accepted by the provider"))
        .mount(&server)
        .await;
    let mut alerts = endpoints("https://hooks.slack.com".to_owned());
    alerts.pagerduty_eu_url = format!("{}/eu/v2/enqueue", server.uri());
    let app = TestApp::with_alert_endpoints(alerts).await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "pagerduty", "name": "Pages", "routingKey": pagerduty_key(), "region": "eu", "eventTypes": ["slo.breached", "slo.recovered"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.body);
    assert_eq!(tested.json()["statusCode"], 202);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "a trigger and its resolve");
    let trigger: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    let resolve: serde_json::Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(trigger["routing_key"], pagerduty_key());
    assert_eq!(trigger["event_action"], "trigger");
    assert_eq!(trigger["dedup_key"], format!("hyperion-test-{channel_id}"));
    assert_eq!(trigger["payload"]["severity"], "info");
    assert_eq!(resolve["event_action"], "resolve");
    assert_eq!(resolve["dedup_key"], trigger["dedup_key"]);

    // A provider that refuses is a `200` with `isAccepted: false`, not an error response, and a
    // refused trigger needs no resolve.
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/eu/v2/enqueue"))
        .respond_with(ResponseTemplate::new(404).set_body_string("not a thing"))
        .mount(&server)
        .await;
    let refused = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(refused.status, StatusCode::OK, "{}", refused.body);
    assert_eq!(refused.json()["isAccepted"], false);
    assert_eq!(refused.json()["statusCode"], 404);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "nothing is resolved when the trigger was refused"
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_received_event_queues_one_delivery_per_subscribed_channel() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": "https://hooks.slack.com/services/T000/B000/abcd", "eventTypes": ["feedback.received"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let org_id = Uuid::parse_str(&org).unwrap();
    let project_id = Uuid::parse_str(&project).unwrap();
    let trace_id = "dd00112233445566778899aabbccddee";
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, name, status, input, output, duration_ms, started_at)
         values ($1, $2, $3, $4, 'trace', 'ok', 'question', 'answer', 120, now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(trace_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let feedback = app
        .post(
            &format!("/v1/projects/{project}/feedback"),
            json!({"traceId": trace_id, "value": -1}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(feedback.status, StatusCode::CREATED, "{}", feedback.body);

    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let jobs: Vec<serde_json::Value> = sqlx::query_scalar(
        "select payload from jobs where org_id = $1 and kind = 'alert_delivery'",
    )
    .bind(org_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(jobs[0]["channelId"], channel_id);
    assert_eq!(jobs[0]["eventType"], "feedback.received");
    assert_eq!(jobs[0]["data"]["value"], -1);
    let event_id = jobs[0]["eventId"].as_str().unwrap();
    assert!(Uuid::parse_str(event_id).is_ok());

    app.shutdown().await;
}

#[tokio::test]
async fn a_member_reads_but_does_not_change_a_channel() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/alert-channels");
    let created = app
        .post(
            &path,
            json!({"kind": "slack", "name": "On call", "url": "https://hooks.slack.com/services/T000/B000/abcd", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let (member_cookie, _) = app.signup("member@example.com", "Member Org").await;
    let added = app
        .post(
            &format!("/v1/orgs/{org}/members"),
            json!({"email": "member@example.com", "role": "member"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);

    let read = app.get(&path, Auth::Cookie(&member_cookie)).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let single = app
        .get(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(single.status, StatusCode::OK, "{}", single.body);

    let created_by_member = app
        .post(
            &path,
            json!({"kind": "slack", "name": "Second", "url": "https://hooks.slack.com/services/T000/B000/defg", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(created_by_member.status, StatusCode::FORBIDDEN);
    let patched = app
        .patch(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            json!({"isEnabled": false}),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::FORBIDDEN);
    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}"),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::FORBIDDEN);
    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::FORBIDDEN);

    app.shutdown().await;
}

#[tokio::test]
async fn another_projects_channel_is_not_found_everywhere() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let first = app.create_project(&cookie, &org, "First").await;
    let second = app.create_project(&cookie, &org, "Second").await;
    let created = app
        .post(
            &format!("/v1/projects/{first}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": "https://hooks.slack.com/services/T000/B000/abcd", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let under = format!("/v1/projects/{second}/alert-channels/{channel_id}");
    for reply in [
        app.get(&under, Auth::Cookie(&cookie)).await,
        app.patch(&under, json!({"name": "Moved"}), Auth::Cookie(&cookie))
            .await,
        app.delete(&under, Auth::Cookie(&cookie)).await,
        app.post(&format!("{under}/test"), json!({}), Auth::Cookie(&cookie))
            .await,
    ] {
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "another project's id must not exist: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }
    let listed = app
        .get(
            &format!("/v1/projects/{second}/alert-channels"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 0);

    app.shutdown().await;
}

#[tokio::test]
async fn a_rolled_back_event_enqueues_nothing() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": "https://hooks.slack.com/services/T000/B000/abcd", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);

    let org_id = Uuid::parse_str(&org).unwrap();
    let project_id = Uuid::parse_str(&project).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    hyperion_db::repo::webhooks::emit_event(
        &mut tx,
        org_id,
        Some(project_id),
        "slo.breached",
        &json!({"alertId": "a", "name": "Error rate"}),
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();

    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "select count(*) from jobs where org_id = $1 and kind = 'alert_delivery'",
    )
    .bind(org_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        count, 0,
        "a rolled-back event must leave no delivery behind"
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_refused_address_names_the_setting_that_controls_it() {
    // The base list accepts the URL, so the channel is created; the egress rule then refuses the
    // call because private networks are off.
    let alerts = endpoints("http://127.0.0.1:9".to_owned());
    let app = TestApp::with_all_alert_endpoints(true, None, None, false, false, None, alerts).await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": "http://127.0.0.1:9/services/T0/B0/test", "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::FORBIDDEN, "{}", tested.body);
    assert_eq!(tested.code(), "permission_denied");
    assert!(
        tested.body.contains("HYPERION_ALLOW_PRIVATE_NETWORKS"),
        "the message names the setting: {}",
        tested.body
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_timed_out_test_is_a_timeout() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(15)))
        .mount(&server)
        .await;
    let app = TestApp::with_alert_endpoints(endpoints(server.uri())).await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On call", "url": slack_url(&server), "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        tested.status,
        StatusCode::GATEWAY_TIMEOUT,
        "{}",
        tested.body
    );
    assert_eq!(tested.code(), "timeout");

    app.shutdown().await;
}

#[tokio::test]
async fn a_slack_test_escapes_the_channel_name() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/services/T000/B000/abcd"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let app = TestApp::with_alert_endpoints(endpoints(server.uri())).await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/alert-channels"),
            json!({"kind": "slack", "name": "On <call> & co", "url": slack_url(&server), "eventTypes": ["slo.breached"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let channel_id = id_of(&created.json(), "/id");
    let tested = app
        .post(
            &format!("/v1/projects/{project}/alert-channels/{channel_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.body);

    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        body["text"],
        "Hyperion test message for On &lt;call&gt; &amp; co."
    );

    app.shutdown().await;
}

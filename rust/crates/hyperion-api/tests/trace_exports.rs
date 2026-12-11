#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Scheduled trace export: admin-only writes, credentials never returned, JSON Pointer validation,
//! and the test write against a local S3-like server.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn destination_body(endpoint: &str) -> serde_json::Value {
    json!({
        "endpoint": endpoint,
        "region": "us-east-1",
        "bucket": "hyperion-traces",
        "prefix": "team-a",
        "accessKeyId": "test-access-key-WXYZ",
        "secretAccessKey": "test-secret-key",
        "pathStyle": true,
        "schedule": "hourly",
        "isEnabled": true
    })
}

#[tokio::test]
async fn a_destination_is_created_listed_updated_and_deleted_without_its_credentials() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let path = format!("/v1/projects/{project}/trace-exports");

    let created = app
        .post(
            &path,
            destination_body("https://s3.example.com"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let body = created.json();
    assert_eq!(body["bucket"], "hyperion-traces");
    assert_eq!(body["schedule"], "hourly");
    assert_eq!(body["pathStyle"], true);
    assert!(body["watermark"].as_str().is_some());
    assert_eq!(body["credentialHint"], "…WXYZ");
    assert!(body.get("accessKeyId").is_none());
    assert!(!created.body.contains("test-access-key-WXYZ"));
    assert!(body.get("secretAccessKey").is_none());
    assert!(body.get("accessKeyIdCiphertext").is_none());
    let export_id = common::id_of(&body, "/id");

    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);
    assert_eq!(listed.json()["data"][0]["credentialHint"], "…WXYZ");
    assert!(!listed.body.contains("test-access-key-WXYZ"));

    let fetched = app
        .get(
            &format!("/v1/projects/{project}/trace-exports/{export_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(fetched.status, StatusCode::OK, "{}", fetched.body);
    assert_eq!(fetched.json()["credentialHint"], "…WXYZ");
    assert!(!fetched.body.contains("test-access-key-WXYZ"));

    let updated = app
        .patch(
            &format!("/v1/projects/{project}/trace-exports/{export_id}"),
            json!({"prefix": "team-b", "schedule": "daily", "isEnabled": false}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.json()["prefix"], "team-b");
    assert_eq!(updated.json()["schedule"], "daily");
    assert_eq!(updated.json()["isEnabled"], false);
    assert_eq!(updated.json()["credentialHint"], "…WXYZ");
    assert!(updated.json().get("secretAccessKey").is_none());
    assert!(!updated.body.contains("test-access-key-WXYZ"));

    let audit = app
        .get(
            &format!("/v1/orgs/{org}/audit-events"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(audit.status, StatusCode::OK, "{}", audit.body);
    let audit_body = audit.json();
    let actions: Vec<String> = audit_body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["action"].as_str())
        .map(str::to_owned)
        .collect();
    assert!(
        actions
            .iter()
            .any(|action| action == "trace_export.created"),
        "{actions:?}"
    );
    assert!(
        actions
            .iter()
            .any(|action| action == "trace_export.updated"),
        "{actions:?}"
    );

    let deleted = app
        .delete(
            &format!("/v1/projects/{project}/trace-exports/{export_id}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 0);

    app.shutdown().await;
}

#[tokio::test]
async fn validation_errors_name_every_bad_field_as_a_json_pointer() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let reply = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            json!({
                "endpoint": "ftp://s3.example.com/base",
                "region": "US_EAST",
                "bucket": "Bad_Bucket",
                "prefix": "a//b",
                "accessKeyId": "",
                "secretAccessKey": "has spaces",
                "schedule": "weekly"
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    reply.assert_invalid_fields(&[
        "/endpoint",
        "/region",
        "/bucket",
        "/prefix",
        "/schedule",
        "/accessKeyId",
        "/secretAccessKey",
    ]);

    // Credentials are replaced as a pair, never half of one.
    let created = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body("https://s3.example.com"),
            Auth::Cookie(&cookie),
        )
        .await;
    let export_id = common::id_of(&created.json(), "/id");
    let half = app
        .patch(
            &format!("/v1/projects/{project}/trace-exports/{export_id}"),
            json!({"accessKeyId": "new-key"}),
            Auth::Cookie(&cookie),
        )
        .await;
    half.assert_invalid_fields(&["/secretAccessKey"]);

    app.shutdown().await;
}

#[tokio::test]
async fn a_viewer_can_read_but_cannot_create_test_or_delete() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body("https://s3.example.com"),
            Auth::Cookie(&cookie),
        )
        .await;
    let export_id = common::id_of(&created.json(), "/id");

    let (viewer, _) = app.signup("viewer@example.com", "Viewer Org").await;
    let added = app
        .post(
            &format!("/v1/orgs/{org}/members"),
            json!({"email": "viewer@example.com", "role": "viewer"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);

    let listed = app
        .get(
            &format!("/v1/projects/{project}/trace-exports"),
            Auth::Cookie(&viewer),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);

    let create = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body("https://s3.example.com"),
            Auth::Cookie(&viewer),
        )
        .await;
    assert_eq!(create.status, StatusCode::FORBIDDEN, "{}", create.body);
    assert_eq!(create.code(), "permission_denied");

    let test = app
        .post(
            &format!("/v1/projects/{project}/trace-exports/{export_id}/test"),
            json!({}),
            Auth::Cookie(&viewer),
        )
        .await;
    assert_eq!(test.status, StatusCode::FORBIDDEN, "{}", test.body);
    assert_eq!(test.code(), "permission_denied");

    let delete = app
        .delete(
            &format!("/v1/projects/{project}/trace-exports/{export_id}"),
            Auth::Cookie(&viewer),
        )
        .await;
    assert_eq!(delete.status, StatusCode::FORBIDDEN, "{}", delete.body);

    app.shutdown().await;
}

#[tokio::test]
async fn another_tenants_destination_is_not_found() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let created = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body("https://s3.example.com"),
            Auth::Cookie(&cookie),
        )
        .await;
    let export_id = common::id_of(&created.json(), "/id");

    let (other, other_signup) = app.signup("other@example.com", "Other").await;
    let other_org = common::id_of(&other_signup, "/org/id");
    let other_project = app.create_project(&other, &other_org, "Other").await;

    let reply = app
        .get(
            &format!("/v1/projects/{other_project}/trace-exports/{export_id}"),
            Auth::Cookie(&other),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn the_test_endpoint_writes_then_deletes_a_small_object() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/hyperion-traces/team-a/_hyperion-test/[0-9a-f-]+\.json$",
        ))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path_regex(
            r"^/hyperion-traces/team-a/_hyperion-test/[0-9a-f-]+\.json$",
        ))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let created = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body(&server.uri()),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let export_id = common::id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/trace-exports/{export_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.body);
    assert_eq!(tested.json()["isOk"], true);
    assert_eq!(tested.json()["status"], 200);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "one write and one delete");
    let write = &requests[0];
    assert_eq!(write.method.as_str(), "PUT");
    let authorization = write
        .headers
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(authorization.starts_with("AWS4-HMAC-SHA256 Credential=test-access-key-WXYZ/"));
    assert!(String::from_utf8_lossy(&write.body).contains("\"test\":true"));
    assert_eq!(requests[1].method.as_str(), "DELETE");

    app.shutdown().await;
}

#[tokio::test]
async fn a_refused_test_write_is_upstream_failed_with_the_provider_status() {
    let app = TestApp::with_private_networks().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/hyperion-traces/team-a/_hyperion-test/[0-9a-f-]+\.json$",
        ))
        .respond_with(
            ResponseTemplate::new(403).set_body_string("<Error><Code>AccessDenied</Code></Error>"),
        )
        .mount(&server)
        .await;

    let created = app
        .post(
            &format!("/v1/projects/{project}/trace-exports"),
            destination_body(&server.uri()),
            Auth::Cookie(&cookie),
        )
        .await;
    let export_id = common::id_of(&created.json(), "/id");

    let tested = app
        .post(
            &format!("/v1/projects/{project}/trace-exports/{export_id}/test"),
            json!({}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(tested.status, StatusCode::BAD_GATEWAY, "{}", tested.body);
    assert_eq!(tested.code(), "upstream_failed");
    assert_eq!(tested.json()["error"]["details"]["providerStatus"], 403);

    app.shutdown().await;
}

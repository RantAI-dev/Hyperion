#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! API key scopes, org-level provisioning keys, and write-only secrets.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp};
use serde_json::json;

#[tokio::test]
async fn a_read_key_cannot_write() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;

    let read_key = app.create_api_key(&cookie, &project_id, &["read"]).await;
    assert!(read_key.starts_with("hyp_sk_"));
    assert_eq!(read_key.len(), "hyp_sk_".len() + 32);

    let listed = app
        .get(
            &format!("/v1/projects/{project_id}/targets"),
            Auth::Bearer(&read_key),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK);

    let write = app
        .post(
            &format!("/v1/projects/{project_id}/targets"),
            json!({
                "key": "agent",
                "name": "Agent",
                "kind": "http",
                "config": {"url": "https://example.com"},
            }),
            Auth::Bearer(&read_key),
        )
        .await;
    assert_eq!(write.status, StatusCode::FORBIDDEN);
    assert_eq!(write.code(), "permission_denied");

    // An admin key may also write.
    let admin_key = app.create_api_key(&cookie, &project_id, &["admin"]).await;
    let created = app
        .post(
            &format!("/v1/projects/{project_id}/targets"),
            json!({
                "key": "agent",
                "name": "Agent",
                "kind": "http",
                "config": {"url": "https://example.com"},
            }),
            Auth::Bearer(&admin_key),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["key"], "agent");

    // A key of another project cannot reach this one.
    let other_project = app.create_project(&cookie, &org_id, "Other").await;
    let other_key = app.create_api_key(&cookie, &other_project, &["read"]).await;
    let refused = app
        .get(
            &format!("/v1/projects/{project_id}/targets"),
            Auth::Bearer(&other_key),
        )
        .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    assert_eq!(refused.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn a_secret_is_written_read_as_a_name_and_deleted() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let path = format!("/v1/projects/{project_id}/secrets");

    let value = "not-a-real-secret-value-1234567890";
    let put = app
        .put(
            &format!("{path}/OPENAI_KEY"),
            json!({"value": value}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(put.status, StatusCode::NO_CONTENT);

    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json()["data"][0]["name"], "OPENAI_KEY");
    assert!(
        !listed.body.contains(value),
        "the secret value appeared in its own listing"
    );

    let overwritten = app
        .put(
            &format!("{path}/OPENAI_KEY"),
            json!({"value": "not-a-real-secret-rotated-098765"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(overwritten.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.get(&path, Auth::Cookie(&cookie)).await.json()["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let bad_name = app
        .put(
            &format!("{path}/lower-case"),
            json!({"value": "x"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad_name.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_name.code(), "invalid_request");

    let deleted = app
        .delete(&format!("{path}/OPENAI_KEY"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = app
        .delete(&format!("{path}/OPENAI_KEY"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);

    app.shutdown().await;
}

#[tokio::test]
async fn a_secret_value_never_appears_in_a_response_body() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    let value = "not-a-real-secret-that-must-not-leak-9f8e";
    app.put(
        &format!("/v1/projects/{project_id}/secrets/OPENAI_KEY"),
        json!({"value": value}),
        Auth::Cookie(&cookie),
    )
    .await;

    let paths = [
        "/v1/me".to_owned(),
        format!("/v1/orgs/{org_id}/projects"),
        format!("/v1/projects/{project_id}"),
        format!("/v1/projects/{project_id}/targets"),
        format!("/v1/projects/{project_id}/targets/{target_id}"),
        format!("/v1/projects/{project_id}/secrets"),
        format!("/v1/orgs/{org_id}/audit-events"),
    ];
    for path in paths {
        let reply = app.get(&path, Auth::Cookie(&cookie)).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
        assert!(
            !reply.body.contains(value),
            "the secret value leaked from {path}"
        );
    }

    // An error caused by the value does not echo it either.
    let rejected = app
        .post(
            &format!("/v1/projects/{project_id}/targets"),
            json!({
                "key": "leaky",
                "name": "Leaky",
                "kind": "openai",
                "config": {"apiKey": value},
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST);
    assert!(!rejected.body.contains(value));

    app.shutdown().await;
}

#[tokio::test]
async fn an_org_admin_key_can_provision_an_org() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Host").await;
    let org_id = common::id_of(&signup, "/org/id");

    let created = app
        .post(
            &format!("/v1/orgs/{org_id}/api-keys"),
            json!({"name": "provisioning", "scopes": ["admin"]}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let key = created.json()["secret"].as_str().unwrap().to_owned();
    assert!(created.json()["apiKey"]["projectId"].is_null());

    let provisioned = app
        .put(
            "/v1/provisioning/orgs/customer-42",
            json!({"name": "Customer 42"}),
            Auth::Bearer(&key),
        )
        .await;
    assert_eq!(
        provisioned.status,
        StatusCode::CREATED,
        "{}",
        provisioned.body
    );
    assert_eq!(provisioned.json()["externalId"], "customer-42");

    let updated = app
        .put(
            "/v1/provisioning/orgs/customer-42",
            json!({"name": "Customer 42 Renamed"}),
            Auth::Bearer(&key),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.json()["name"], "Customer 42 Renamed");

    let project = app
        .put(
            "/v1/provisioning/orgs/customer-42/projects/site",
            json!({"name": "Website"}),
            Auth::Bearer(&key),
        )
        .await;
    assert_eq!(project.status, StatusCode::CREATED, "{}", project.body);
    assert_eq!(project.json()["externalId"], "site");

    // A project-scoped key is not a provisioner.
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let scoped = app.create_api_key(&cookie, &project_id, &["admin"]).await;
    let refused = app
        .put(
            "/v1/provisioning/orgs/another",
            json!({"name": "Nope"}),
            Auth::Bearer(&scoped),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "permission_denied");

    app.shutdown().await;
}

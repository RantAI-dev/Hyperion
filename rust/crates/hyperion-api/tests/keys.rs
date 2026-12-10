#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! API key scopes, org-level provisioning keys, and write-only secrets.
mod common;

use axum::http::{Method, StatusCode};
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

#[tokio::test]
async fn a_host_provisions_only_its_own_orgs() {
    let app = TestApp::new().await;
    let (cookie_a, signup_a) = app.signup("host-a@example.com", "Host A").await;
    let org_a = common::id_of(&signup_a, "/org/id");
    let key_a = app.create_org_api_key(&cookie_a, &org_a, &["admin"]).await;
    let (cookie_b, signup_b) = app.signup("host-b@example.com", "Host B").await;
    let org_b = common::id_of(&signup_b, "/org/id");
    let key_b = app.create_org_api_key(&cookie_b, &org_b, &["admin"]).await;

    let created = app
        .put(
            "/v1/provisioning/orgs/customer-7",
            json!({"name": "Customer 7"}),
            Auth::Bearer(&key_a),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let customer_a = common::id_of(&created.json(), "/id");

    // Host B's scope holds no such external id: it cannot add a project to host A's org.
    let refused = app
        .put(
            "/v1/provisioning/orgs/customer-7/projects/site",
            json!({"name": "Site"}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
    assert_eq!(refused.code(), "not_found");

    // The same external id under host B is a new org, not a rename of host A's.
    let created_b = app
        .put(
            "/v1/provisioning/orgs/customer-7",
            json!({"name": "Customer 7"}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(created_b.status, StatusCode::CREATED, "{}", created_b.body);
    let customer_b = common::id_of(&created_b.json(), "/id");
    assert_ne!(customer_a, customer_b);
    assert_ne!(
        created_b.json()["slug"],
        created.json()["slug"],
        "two hosts named their customer the same; the slugs must still differ"
    );

    // Each host updates its own copy and cannot see the other's name.
    let renamed_a = app
        .put(
            "/v1/provisioning/orgs/customer-7",
            json!({"name": "Customer Seven"}),
            Auth::Bearer(&key_a),
        )
        .await;
    assert_eq!(renamed_a.status, StatusCode::OK, "{}", renamed_a.body);
    assert_eq!(common::id_of(&renamed_a.json(), "/id"), customer_a);
    assert_eq!(renamed_a.json()["name"], "Customer Seven");

    let still_b = app
        .put(
            "/v1/provisioning/orgs/customer-7",
            json!({"name": "Customer 7"}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(still_b.status, StatusCode::OK, "{}", still_b.body);
    assert_eq!(common::id_of(&still_b.json(), "/id"), customer_b);
    assert_eq!(still_b.json()["name"], "Customer 7");

    // Host B can provision its own project, inside its own org.
    let project = app
        .put(
            "/v1/provisioning/orgs/customer-7/projects/site",
            json!({"name": "Site"}),
            Auth::Bearer(&key_b),
        )
        .await;
    assert_eq!(project.status, StatusCode::CREATED, "{}", project.body);
    assert_eq!(project.json()["orgId"], customer_b);

    app.shutdown().await;
}

#[tokio::test]
async fn a_project_key_cannot_reach_any_org_route() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let user_id = common::id_of(&signup, "/user/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let key = app.create_api_key(&cookie, &project_id, &["admin"]).await;
    let embed = app
        .post(
            &format!("/v1/orgs/{org_id}/embed-keys"),
            json!({"name": "host"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(embed.status, StatusCode::CREATED, "{}", embed.body);
    let embed_key = common::id_of(&embed.json(), "/embedKey/id");

    let probes: Vec<(Method, String, Option<serde_json::Value>)> = vec![
        (Method::GET, "/v1/orgs".to_owned(), None),
        (Method::GET, format!("/v1/orgs/{org_id}"), None),
        (
            Method::PATCH,
            format!("/v1/orgs/{org_id}"),
            Some(json!({"name": "Nope"})),
        ),
        (Method::GET, format!("/v1/orgs/{org_id}/members"), None),
        (
            Method::POST,
            format!("/v1/orgs/{org_id}/members"),
            Some(json!({"email": "new@example.com", "role": "member"})),
        ),
        (
            Method::PATCH,
            format!("/v1/orgs/{org_id}/members/{user_id}"),
            Some(json!({"role": "viewer"})),
        ),
        (
            Method::DELETE,
            format!("/v1/orgs/{org_id}/members/{user_id}"),
            None,
        ),
        (Method::GET, format!("/v1/orgs/{org_id}/projects"), None),
        (
            Method::POST,
            format!("/v1/orgs/{org_id}/projects"),
            Some(json!({"name": "Nope"})),
        ),
        (Method::GET, format!("/v1/orgs/{org_id}/audit-events"), None),
        (Method::GET, format!("/v1/orgs/{org_id}/api-keys"), None),
        (
            Method::POST,
            format!("/v1/orgs/{org_id}/api-keys"),
            Some(json!({"name": "nope", "scopes": ["read"]})),
        ),
        (Method::GET, format!("/v1/orgs/{org_id}/embed-keys"), None),
        (
            Method::POST,
            format!("/v1/orgs/{org_id}/embed-keys"),
            Some(json!({"name": "nope"})),
        ),
        (
            Method::DELETE,
            format!("/v1/orgs/{org_id}/embed-keys/{embed_key}"),
            None,
        ),
    ];

    for (method, path, body) in probes {
        let reply = app
            .send(method.clone(), &path, body, Auth::Bearer(&key))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{method} {path} answered {} ({})",
            reply.status,
            reply.body
        );
        assert_eq!(reply.code(), "permission_denied", "{method} {path}");
    }

    app.shutdown().await;
}

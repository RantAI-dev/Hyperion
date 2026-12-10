#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Cross-tenant: a caller from org B gets `404 not_found` for every id in org A, and org A can
//! still read its own resource.
mod common;

use axum::http::{Method, StatusCode};
use common::{Auth, TestApp};
use serde_json::Value;

struct ResourceIds {
    org: String,
    user: String,
    project: String,
    target: String,
    version: String,
    suite: String,
    suite_key: String,
    case: String,
    api_key: String,
    embed_key: String,
}

async fn seed(app: &TestApp) -> (String, ResourceIds) {
    let (cookie, signup) = app.signup("owner-a@example.com", "Tenant A").await;
    let org = common::id_of(&signup, "/org/id");
    let user = common::id_of(&signup, "/user/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let target = app.create_target(&cookie, &project, "agent-a").await;
    let suite = app
        .create_suite(
            &cookie,
            &project,
            "agent-a-suite",
            "agent",
            Some(&target),
            &["publish"],
            None,
        )
        .await;
    let case = app
        .post(
            &format!("/v1/projects/{project}/suites/{suite}/cases"),
            serde_json::json!({"spec": {"key": "one-case", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    let case = common::id_of(&case.json(), "/id");
    let api_key = app.create_api_key(&cookie, &project, &["read"]).await;
    assert!(api_key.starts_with("hyp_sk_"));
    let embed = app
        .post(
            &format!("/v1/orgs/{org}/embed-keys"),
            serde_json::json!({"name": "host"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(embed.status, StatusCode::CREATED, "{}", embed.body);
    let embed_key = common::id_of(&embed.json(), "/embedKey/id");
    let version = app
        .post(
            &format!("/v1/projects/{project}/targets/{target}/versions"),
            serde_json::json!({"label": "v1"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(version.status, StatusCode::CREATED, "{}", version.body);
    let version = common::id_of(&version.json(), "/version/id");
    app.put(
        &format!("/v1/projects/{project}/secrets/OPENAI_KEY"),
        serde_json::json!({"value": "not-for-tenant-b"}),
        Auth::Cookie(&cookie),
    )
    .await;
    // The API key id is the last key this project has.
    let keys = app
        .get(
            &format!("/v1/projects/{project}/api-keys"),
            Auth::Cookie(&cookie),
        )
        .await;
    let api_key_id = common::id_of(&keys.json(), "/data/0/id");

    (
        cookie,
        ResourceIds {
            org,
            user,
            project,
            target,
            version,
            suite,
            suite_key: "agent-a-suite".to_owned(),
            case,
            api_key: api_key_id,
            embed_key,
        },
    )
}

#[tokio::test]
async fn every_route_answers_404_for_another_tenants_ids() {
    let app = TestApp::new().await;
    let (cookie_a, ids) = seed(&app).await;
    let (cookie_b, _) = app.signup("owner-b@example.com", "Tenant B").await;

    let suite_source = serde_json::to_string(&serde_json::json!({
        "version": 1,
        "key": "agent-a-suite",
        "name": "Pushed",
        "cases": [],
    }))
    .unwrap();

    let mut probes: Vec<(Method, String, Option<Value>, Option<String>)> = vec![
        (Method::GET, format!("/v1/orgs/{}", ids.org), None, None),
        (
            Method::PATCH,
            format!("/v1/orgs/{}", ids.org),
            Some(serde_json::json!({"name": "B"})),
            None,
        ),
        (
            Method::GET,
            format!("/v1/orgs/{}/members", ids.org),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/orgs/{}/members", ids.org),
            Some(serde_json::json!({"email": "x@example.com", "role": "member"})),
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/orgs/{}/members/{}", ids.org, ids.user),
            Some(serde_json::json!({"role": "member"})),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/orgs/{}/members/{}", ids.org, ids.user),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/orgs/{}/projects", ids.org),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/orgs/{}/projects", ids.org),
            Some(serde_json::json!({"name": "B"})),
            None,
        ),
        (
            Method::GET,
            format!("/v1/orgs/{}/audit-events", ids.org),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/orgs/{}/api-keys", ids.org),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/orgs/{}/api-keys", ids.org),
            Some(serde_json::json!({"name": "b", "scopes": ["read"]})),
            None,
        ),
        (
            Method::GET,
            format!("/v1/orgs/{}/embed-keys", ids.org),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/orgs/{}/embed-keys", ids.org),
            Some(serde_json::json!({"name": "b"})),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/orgs/{}/embed-keys/{}", ids.org, ids.embed_key),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}", ids.project),
            None,
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{}", ids.project),
            Some(serde_json::json!({"name": "B"})),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/api-keys", ids.project),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/api-keys", ids.project),
            Some(serde_json::json!({"name": "b", "scopes": ["read"]})),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{}/api-keys/{}", ids.project, ids.api_key),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/secrets", ids.project),
            None,
            None,
        ),
        (
            Method::PUT,
            format!("/v1/projects/{}/secrets/OPENAI_KEY", ids.project),
            Some(serde_json::json!({"value": "b"})),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{}/secrets/OPENAI_KEY", ids.project),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/targets", ids.project),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/targets", ids.project),
            Some(serde_json::json!({
                "key": "b", "name": "B", "kind": "http", "config": {}
            })),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/targets/{}", ids.project, ids.target),
            None,
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{}/targets/{}", ids.project, ids.target),
            Some(serde_json::json!({"name": "B"})),
            None,
        ),
        (
            Method::GET,
            format!(
                "/v1/projects/{}/targets/{}/versions",
                ids.project, ids.target
            ),
            None,
            None,
        ),
        (
            Method::GET,
            format!(
                "/v1/projects/{}/targets/{}/versions/{}",
                ids.project, ids.target, ids.version
            ),
            None,
            None,
        ),
        (
            Method::POST,
            format!(
                "/v1/projects/{}/targets/{}/versions",
                ids.project, ids.target
            ),
            Some(serde_json::json!({"label": "b"})),
            None,
        ),
        (
            Method::GET,
            format!(
                "/v1/projects/{}/targets/{}/quality",
                ids.project, ids.target
            ),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/suites", ids.project),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/suites", ids.project),
            Some(serde_json::json!({
                "key": "b", "name": "B", "level": "org"
            })),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/suites/{}", ids.project, ids.suite),
            None,
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{}/suites/{}", ids.project, ids.suite),
            Some(serde_json::json!({"name": "B"})),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/suites/{}/archive", ids.project, ids.suite),
            Some(serde_json::json!({})),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/suites/{}/resolved", ids.project, ids.suite),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/suites/{}/source", ids.project, ids.suite),
            None,
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{}/suites/{}/cases", ids.project, ids.suite),
            None,
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/suites/{}/cases", ids.project, ids.suite),
            Some(serde_json::json!({"spec": {"key": "b", "input": "b"}})),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/suites/{}/opt-outs", ids.project, ids.suite),
            Some(serde_json::json!({"caseId": ids.case, "reason": "b"})),
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{}/cases/{}", ids.project, ids.case),
            Some(serde_json::json!({"policy": "required"})),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{}/cases/{}/archive", ids.project, ids.case),
            Some(serde_json::json!({})),
            None,
        ),
        (
            Method::PUT,
            format!(
                "/v1/projects/{}/suites/by-key/{}/source?level=agent&targetKey=agent-a",
                ids.project, ids.suite_key
            ),
            None,
            Some(suite_source),
        ),
    ];

    for (method, path, body, raw) in probes.drain(..) {
        let reply = match raw {
            Some(raw) => {
                app.send_raw(
                    method.clone(),
                    &path,
                    Some(raw),
                    Auth::Cookie(&cookie_b),
                    true,
                )
                .await
            }
            None => {
                app.send(method.clone(), &path, body, Auth::Cookie(&cookie_b))
                    .await
            }
        };
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{method} {path} answered {} ({}), not 404",
            reply.status,
            reply.body
        );
        assert_eq!(reply.code(), "not_found", "{method} {path}");
    }

    // The owner can still read the same resource.
    let own = app
        .get(
            &format!("/v1/projects/{}", ids.project),
            Auth::Cookie(&cookie_a),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);

    app.shutdown().await;
}

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Embed tokens: signature, lifetime, revocation, views, methods, origins, CORS and the target
//! claim.
mod common;

use axum::http::{Method, StatusCode, header};
use chrono::Utc;
use common::{Auth, TestApp};
use hyperion_api::auth::embed::EmbedClaims;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::json;
use uuid::Uuid;

fn sign(key_id: Uuid, secret: &str, claims: &EmbedClaims) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(key_id.to_string());
    let key = EncodingKey::from_secret(secret.as_bytes()).unwrap();
    jsonwebtoken::encode(&header, claims, &key).unwrap()
}

fn claims(org_id: &str, project_id: &str, target: Option<Uuid>, views: &[&str]) -> EmbedClaims {
    let now = Utc::now().timestamp();
    EmbedClaims {
        iss: String::new(),
        org: Uuid::parse_str(org_id).unwrap(),
        project: Uuid::parse_str(project_id).unwrap(),
        target,
        views: views.iter().map(|view| (*view).to_owned()).collect(),
        permissions: vec!["read".to_owned()],
        sub: Some("host-user-1".to_owned()),
        iat: now,
        exp: now + 600,
    }
}

struct Embed {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    key_id: Uuid,
    secret: String,
    target_a: String,
    target_b: String,
}

async fn setup(origins: Vec<&str>) -> Embed {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_a = app.create_target(&cookie, &project_id, "agent-a").await;
    let target_b = app.create_target(&cookie, &project_id, "agent-b").await;

    let created = app
        .post(
            &format!("/v1/orgs/{org_id}/embed-keys"),
            json!({"name": "host", "allowedOrigins": origins}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let body = created.json();
    let key_id = Uuid::parse_str(&common::id_of(&body, "/embedKey/id")).unwrap();
    let secret = body["secret"].as_str().unwrap().to_owned();
    assert_eq!(body["embedKey"]["allowedOrigins"], json!(origins));

    Embed {
        app,
        cookie,
        org_id,
        project_id,
        key_id,
        secret,
        target_a,
        target_b,
    }
}

async fn get_target(
    embed: &Embed,
    token: &str,
    target: &str,
    origin: Option<&str>,
) -> common::Reply {
    let mut extra = vec![];
    if let Some(origin) = origin {
        extra.push(("Origin", origin));
    }
    embed
        .app
        .send_with(
            Method::GET,
            &format!("/v1/projects/{}/targets/{target}", embed.project_id),
            None,
            Auth::Bearer(token),
            &extra,
        )
        .await
}

#[tokio::test]
async fn a_valid_token_reads_one_view_and_the_origin_is_echoed() {
    let embed = setup(vec!["https://good.example"]).await;
    let mut claims = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    claims.iss = embed.key_id.to_string();
    let token = sign(embed.key_id, &embed.secret, &claims);

    let reply = get_target(
        &embed,
        &token,
        &embed.target_a,
        Some("https://good.example"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["id"], embed.target_a);
    assert_eq!(
        reply.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some("https://good.example")
    );
    assert!(
        reply
            .header(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );

    let disallowed = get_target(
        &embed,
        &token,
        &embed.target_a,
        Some("https://evil.example"),
    )
    .await;
    assert_eq!(disallowed.status, StatusCode::FORBIDDEN);
    assert_eq!(disallowed.code(), "permission_denied");

    // A restricted key needs an Origin; a server-side caller must use an API key. `null` is the
    // opaque origin of a sandboxed page, so it is not a match either.
    let missing = get_target(&embed, &token, &embed.target_a, None).await;
    assert_eq!(missing.status, StatusCode::FORBIDDEN);
    assert_eq!(missing.code(), "permission_denied");
    let null_origin = get_target(&embed, &token, &embed.target_a, Some("null")).await;
    assert_eq!(null_origin.status, StatusCode::FORBIDDEN);
    assert_eq!(null_origin.code(), "permission_denied");

    embed.app.shutdown().await;
}

#[tokio::test]
async fn lifetime_key_and_revocation_are_enforced() {
    let embed = setup(vec![]).await;
    let mut base = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);

    let now = Utc::now().timestamp();
    base.iat = now - 7_200;
    base.exp = now - 3_600;
    let expired = sign(embed.key_id, &embed.secret, &base);
    let reply = get_target(&embed, &expired, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");

    let mut too_long = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    too_long.exp = too_long.iat + 3_601;
    let long = sign(embed.key_id, &embed.secret, &too_long);
    let reply = get_target(&embed, &long, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    // `iat` more than the 30-second leeway ahead of us is a forged token.
    let future = Utc::now().timestamp() + 31;
    let mut ahead = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    ahead.iss = embed.key_id.to_string();
    ahead.iat = future;
    ahead.exp = future + 600;
    let ahead = sign(embed.key_id, &embed.secret, &ahead);
    let reply = get_target(&embed, &ahead, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");

    let wrong_key = Uuid::now_v7();
    let mut unknown = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    unknown.iss = wrong_key.to_string();
    let token = sign(wrong_key, &embed.secret, &unknown);
    let reply = get_target(&embed, &token, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    // A token whose iss disagrees with its kid is not accepted either.
    let mut mismatched = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    mismatched.iss = Uuid::now_v7().to_string();
    let token = sign(embed.key_id, &embed.secret, &mismatched);
    let reply = get_target(&embed, &token, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    let mut valid = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    valid.iss = embed.key_id.to_string();
    let token = sign(embed.key_id, &embed.secret, &valid);
    let revoked = embed
        .app
        .delete(
            &format!("/v1/orgs/{}/embed-keys/{}", embed.org_id, embed.key_id),
            Auth::Cookie(&embed.cookie),
        )
        .await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);
    let reply = get_target(&embed, &token, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    embed.app.shutdown().await;
}

#[tokio::test]
async fn a_view_and_a_method_are_permissions_too() {
    let embed = setup(vec![]).await;

    let mut no_view = claims(&embed.org_id, &embed.project_id, None, &["run_diff"]);
    no_view.iss = embed.key_id.to_string();
    let token = sign(embed.key_id, &embed.secret, &no_view);
    let reply = get_target(&embed, &token, &embed.target_a, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "permission_denied");

    let mut readable = claims(&embed.org_id, &embed.project_id, None, &["agent_quality"]);
    readable.iss = embed.key_id.to_string();
    let token = sign(embed.key_id, &embed.secret, &readable);
    let reply = embed
        .app
        .post(
            &format!(
                "/v1/projects/{}/targets/{}/versions",
                embed.project_id, embed.target_a
            ),
            json!({"label": "from a browser"}),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "permission_denied");

    embed.app.shutdown().await;
}

#[tokio::test]
async fn the_target_claim_hides_every_other_target() {
    let embed = setup(vec![]).await;
    let pinned = Uuid::parse_str(&embed.target_a).unwrap();
    let mut claims = claims(
        &embed.org_id,
        &embed.project_id,
        Some(pinned),
        &["agent_quality"],
    );
    claims.iss = embed.key_id.to_string();
    let token = sign(embed.key_id, &embed.secret, &claims);

    let hidden = get_target(&embed, &token, &embed.target_b, None).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.code(), "not_found");

    let listed = embed
        .app
        .get(
            &format!("/v1/projects/{}/targets", embed.project_id),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    let data = listed.json()["data"].as_array().unwrap().clone();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["id"], embed.target_a);

    embed.app.shutdown().await;
}

#[tokio::test]
async fn an_embed_token_reaches_only_the_routes_the_table_names() {
    let embed = setup(vec![]).await;
    let project = embed.project_id.clone();
    let target_a = embed.target_a.clone();
    let cookie = embed.cookie.clone();

    let suite = embed
        .app
        .create_suite(
            &cookie,
            &project,
            "embed-suite",
            "agent",
            Some(&target_a),
            &["publish"],
            None,
        )
        .await;
    let case = embed
        .app
        .post(
            &format!("/v1/projects/{project}/suites/{suite}/cases"),
            json!({"spec": {"key": "one", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    let case = common::id_of(&case.json(), "/id");
    let version = embed
        .app
        .post(
            &format!("/v1/projects/{project}/targets/{target_a}/versions"),
            json!({"label": "v1"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(version.status, StatusCode::CREATED, "{}", version.body);
    let version = common::id_of(&version.json(), "/version/id");
    let _api_key = embed.app.create_api_key(&cookie, &project, &["read"]).await;
    let api_key_id = {
        let keys = embed
            .app
            .get(
                &format!("/v1/projects/{project}/api-keys"),
                Auth::Cookie(&cookie),
            )
            .await;
        common::id_of(&keys.json(), "/data/0/id")
    };

    let mut claims = claims(
        &embed.org_id,
        &project,
        None,
        &["agent_quality", "run_diff", "trace"],
    );
    claims.iss = embed.key_id.to_string();
    claims.permissions = vec![
        "read".to_owned(),
        "write_cases".to_owned(),
        "feedback".to_owned(),
    ];
    let token = sign(embed.key_id, &embed.secret, &claims);

    let allowed: Vec<(Method, String)> = vec![
        (Method::GET, format!("/v1/projects/{project}/targets")),
        (
            Method::GET,
            format!("/v1/projects/{project}/targets/{target_a}"),
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/targets/{target_a}/quality"),
        ),
    ];
    for (method, path) in &allowed {
        let reply = embed
            .app
            .send(method.clone(), path, None, Auth::Bearer(&token))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{method} {path}: {}",
            reply.body
        );
    }

    let suite_source = serde_json::to_string(&json!({
        "version": 1,
        "key": "embed-suite",
        "name": "Pushed",
        "cases": [],
    }))
    .unwrap();
    let closed: Vec<(Method, String, Option<String>)> = vec![
        (Method::GET, format!("/v1/projects/{project}"), None),
        (
            Method::PATCH,
            format!("/v1/projects/{project}"),
            Some(json!({"name": "Nope"}).to_string()),
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/api-keys"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/api-keys"),
            Some(json!({"name": "nope", "scopes": ["read"]}).to_string()),
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{project}/api-keys/{api_key_id}"),
            None,
        ),
        (Method::GET, format!("/v1/projects/{project}/secrets"), None),
        (
            Method::PUT,
            format!("/v1/projects/{project}/secrets/OPENAI_KEY"),
            Some(json!({"value": "nope"}).to_string()),
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{project}/secrets/OPENAI_KEY"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/targets"),
            Some(json!({"key": "nope", "name": "Nope", "kind": "http", "config": {}}).to_string()),
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{project}/targets/{target_a}"),
            Some(json!({"name": "Nope"}).to_string()),
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/targets/{target_a}/versions"),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/targets/{target_a}/versions/{version}"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/targets/{target_a}/versions"),
            Some(json!({"label": "nope"}).to_string()),
        ),
        (Method::GET, format!("/v1/projects/{project}/suites"), None),
        (
            Method::POST,
            format!("/v1/projects/{project}/suites"),
            Some(json!({"key": "nope", "name": "Nope", "level": "org"}).to_string()),
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/suites/{suite}"),
            None,
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{project}/suites/{suite}"),
            Some(json!({"name": "Nope"}).to_string()),
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/suites/{suite}/archive"),
            Some(json!({}).to_string()),
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/suites/{suite}/resolved"),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/suites/{suite}/source"),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{project}/suites/{suite}/cases"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/suites/{suite}/cases"),
            Some(json!({"spec": {"key": "nope", "input": "nope"}}).to_string()),
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/suites/{suite}/opt-outs"),
            Some(json!({"caseId": case, "reason": "nope"}).to_string()),
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{project}/cases/{case}"),
            Some(json!({"policy": "required"}).to_string()),
        ),
        (
            Method::POST,
            format!("/v1/projects/{project}/cases/{case}/archive"),
            Some(json!({}).to_string()),
        ),
        (
            Method::PUT,
            format!(
                "/v1/projects/{project}/suites/by-key/embed-suite/source?level=agent&targetKey=agent-a"
            ),
            Some(suite_source),
        ),
    ];
    for (method, path, body) in closed {
        let reply = embed
            .app
            .send_raw(method.clone(), &path, body, Auth::Bearer(&token), false)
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

    embed.app.shutdown().await;
}

#[tokio::test]
async fn a_preflight_answers_any_origin_without_credentials() {
    let embed = setup(vec![]).await;
    let reply = embed
        .app
        .send_with(
            Method::OPTIONS,
            &format!("/v1/projects/{}/targets", embed.project_id),
            None,
            Auth::None,
            &[
                ("Origin", "https://host.example"),
                ("Access-Control-Request-Method", "GET"),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        reply.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some("https://host.example")
    );
    assert_eq!(
        reply.header(header::ACCESS_CONTROL_ALLOW_METHODS),
        Some("GET, POST")
    );
    assert_eq!(
        reply.header(header::ACCESS_CONTROL_ALLOW_HEADERS),
        Some("Authorization, Content-Type")
    );
    assert!(
        reply
            .header(header::VARY)
            .is_some_and(|vary| vary.contains("Origin"))
    );
    assert!(
        reply
            .header(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );

    embed.app.shutdown().await;
}

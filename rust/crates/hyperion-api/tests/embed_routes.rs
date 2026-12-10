#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! The embed view table for this slice: exactly the routes `docs/api.md` lists are open, and the
//! target claim is honoured on them.

mod common;

use axum::http::{Method, StatusCode};
use chrono::Utc;
use common::{Auth, TestApp, id_of};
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

fn token(key_id: Uuid, secret: &str, claims: &EmbedClaims) -> String {
    let mut claims = claims.clone();
    claims.iss = key_id.to_string();
    sign(key_id, secret, &claims)
}

fn claims(
    org: &str,
    project: &str,
    target: Option<Uuid>,
    views: &[&str],
    permissions: &[&str],
) -> EmbedClaims {
    let now = Utc::now().timestamp();
    EmbedClaims {
        iss: String::new(),
        org: Uuid::parse_str(org).unwrap(),
        project: Uuid::parse_str(project).unwrap(),
        target,
        views: views.iter().map(|view| (*view).to_owned()).collect(),
        permissions: permissions
            .iter()
            .map(|permission| (*permission).to_owned())
            .collect(),
        sub: Some("host-user".to_owned()),
        iat: now,
        exp: now + 600,
    }
}

struct Setup {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    target_id: String,
    suite_id: String,
    run_id: String,
    trace_id: String,
    key_id: Uuid,
    secret: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    let suite = app
        .create_suite(
            &cookie,
            &project_id,
            "smoke",
            "agent",
            Some(&target_id),
            &["manual"],
            None,
        )
        .await;
    let case = app
        .post(
            &format!("/v1/projects/{project_id}/suites/{suite}/cases"),
            json!({"spec": {"key": "greeting", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    let run = app
        .post(
            &format!("/v1/projects/{project_id}/runs"),
            json!({"suiteId": suite, "targetId": target_id}),
            Auth::Cookie(&cookie),
        )
        .await;
    let run_id = id_of(&run.json(), "/id");
    app.finish_run(&org_id, &run_id, &common::summary(1.0, 1, 1), None, None)
        .await;

    let ingest_key = app.create_api_key(&cookie, &project_id, &["ingest"]).await;
    let trace_id = "eeddccbbaa99887766554433221100ff";
    let body = json!({
        "resourceSpans": [{"scopeSpans": [{"spans": [{
            "traceId": trace_id,
            "spanId": "1111111111111111",
            "name": "chat",
            "startTimeUnixNano": "1735689600000000000",
            "endTimeUnixNano": "1735689600500000000",
            "attributes": [{"key": "hyperion.input", "value": {"stringValue": "hello"}}],
        }]}]}]
    });
    let exported = app
        .send_bytes(
            Method::POST,
            "/otlp/v1/traces",
            body.to_string().into_bytes(),
            Auth::Bearer(&ingest_key),
            &[("content-type", "application/json")],
        )
        .await;
    assert_eq!(exported.status, StatusCode::OK, "{}", exported.body);

    let created = app
        .post(
            &format!("/v1/orgs/{org_id}/embed-keys"),
            json!({"name": "host"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let key_id = Uuid::parse_str(&id_of(&created.json(), "/embedKey/id")).unwrap();
    let secret = created.json()["secret"].as_str().unwrap().to_owned();
    Setup {
        app,
        cookie,
        org_id,
        project_id,
        target_id,
        suite_id: suite,
        run_id,
        trace_id: trace_id.to_owned(),
        key_id,
        secret,
    }
}

#[tokio::test]
async fn run_diff_and_trace_views_open_only_their_own_routes() {
    let setup = setup().await;
    let run_token = token(
        setup.key_id,
        &setup.secret,
        &claims(
            &setup.org_id,
            &setup.project_id,
            None,
            &["run_diff"],
            &["read"],
        ),
    );
    let run = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{}", setup.project_id, setup.run_id),
            Auth::Bearer(&run_token),
        )
        .await;
    assert_eq!(run.status, StatusCode::OK, "{}", run.body);

    // The trials route is not in the table, even for a token with the run_diff view.
    let trials = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{}/trials",
                setup.project_id, setup.run_id
            ),
            Auth::Bearer(&run_token),
        )
        .await;
    assert_eq!(trials.status, StatusCode::FORBIDDEN);
    assert_eq!(trials.code(), "permission_denied");

    let trace_token = token(
        setup.key_id,
        &setup.secret,
        &claims(
            &setup.org_id,
            &setup.project_id,
            None,
            &["trace"],
            &["read"],
        ),
    );
    let trace = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/{}",
                setup.project_id, setup.trace_id
            ),
            Auth::Bearer(&trace_token),
        )
        .await;
    assert_eq!(trace.status, StatusCode::OK, "{}", trace.body);

    // The trace view also carries `write_cases`: the case editor is not a separate view.
    let case_token = token(
        setup.key_id,
        &setup.secret,
        &claims(
            &setup.org_id,
            &setup.project_id,
            None,
            &["trace"],
            &["read", "write_cases"],
        ),
    );
    let case = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/traces/{}/cases",
                setup.project_id, setup.trace_id
            ),
            json!({"suiteId": setup.suite_id}),
            Auth::Bearer(&case_token),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    assert_eq!(case.json()["sourceTraceId"], setup.trace_id);

    let no_write = token(
        setup.key_id,
        &setup.secret,
        &claims(
            &setup.org_id,
            &setup.project_id,
            None,
            &["trace"],
            &["read"],
        ),
    );
    let refused = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/traces/{}/cases",
                setup.project_id, setup.trace_id
            ),
            json!({"suiteId": setup.suite_id}),
            Auth::Bearer(&no_write),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "permission_denied");

    // A run_diff token does not read a trace.
    let crossed = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/{}",
                setup.project_id, setup.trace_id
            ),
            Auth::Bearer(&run_token),
        )
        .await;
    assert_eq!(crossed.status, StatusCode::FORBIDDEN);

    // Neither can a view create a run.
    let wrote = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            json!({"suiteId": Uuid::now_v7(), "targetId": setup.target_id}),
            Auth::Bearer(&run_token),
        )
        .await;
    assert_eq!(wrote.status, StatusCode::FORBIDDEN);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_target_claim_hides_other_targets_traces_and_runs() {
    let setup = setup().await;
    let other = setup
        .app
        .create_target(&setup.cookie, &setup.project_id, "other-bot")
        .await;
    let other_uuid = Uuid::parse_str(&other).unwrap();
    let pinned = token(
        setup.key_id,
        &setup.secret,
        &claims(
            &setup.org_id,
            &setup.project_id,
            Some(other_uuid),
            &["run_diff", "trace"],
            &["read"],
        ),
    );

    let run = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{}", setup.project_id, setup.run_id),
            Auth::Bearer(&pinned),
        )
        .await;
    assert_eq!(run.status, StatusCode::NOT_FOUND);

    let trace = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/traces/{}",
                setup.project_id, setup.trace_id
            ),
            Auth::Bearer(&pinned),
        )
        .await;
    assert_eq!(trace.status, StatusCode::NOT_FOUND);

    setup.app.shutdown().await;
}

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Cross-tenant for the library and monitoring slice: org B gets `404 not_found` for every id in
//! org A, and a read-scoped key cannot write.
mod common;

use axum::http::{Method, StatusCode};
use chrono::Utc;
use common::{Auth, TestApp};
use hyperion_api::auth::embed::EmbedClaims;
use hyperion_db::repo::annotation;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use uuid::Uuid;

struct Resources {
    project: String,
    target: String,
    version: String,
    suite: String,
    dataset: String,
    dataset_item: String,
    prompt: String,
    judge: String,
    calibration_item: String,
    queue: String,
    annotation_item: String,
    slo: String,
    webhook: String,
    trace: String,
}

async fn seed(app: &TestApp, cookie: &str, org: &str, project: &str) -> Resources {
    let target = app.create_target(cookie, project, "agent-a").await;
    let version = app
        .post(
            &format!("/v1/projects/{project}/targets/{target}/versions"),
            json!({"label": "v1"}),
            Auth::Cookie(cookie),
        )
        .await;
    let version = common::id_of(&version.json(), "/version/id");
    let suite = app
        .create_suite(cookie, project, "suite-a", "org", None, &["manual"], None)
        .await;

    let dataset = app
        .post(
            &format!("/v1/projects/{project}/datasets"),
            json!({"key": "data-a", "name": "Data"}),
            Auth::Cookie(cookie),
        )
        .await;
    let dataset_id = common::id_of(&dataset.json(), "/id");
    let item = app
        .post(
            &format!("/v1/projects/{project}/datasets/{dataset_id}/items"),
            json!({"items": [{"input": "hello"}]}),
            Auth::Cookie(cookie),
        )
        .await;
    let dataset_item = common::id_of(&item.json(), "/data/0/id");

    let prompt = app
        .post(
            &format!("/v1/projects/{project}/prompts"),
            json!({"key": "prompt-a", "name": "Prompt", "template": "hi"}),
            Auth::Cookie(cookie),
        )
        .await;
    let prompt_id = common::id_of(&prompt.json(), "/id");

    let judge = app
        .post(
            &format!("/v1/projects/{project}/judges"),
            json!({
                "key": "judge-a",
                "name": "Judge",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            }),
            Auth::Cookie(cookie),
        )
        .await;
    let judge_id = common::id_of(&judge.json(), "/id");
    let calibration = app
        .post(
            &format!("/v1/projects/{project}/judges/{judge_id}/calibration-items"),
            json!({
                "assertion": {"type": "llm_rubric", "value": "x"},
                "input": "hi",
                "output": "hello",
                "humanValue": 0.5
            }),
            Auth::Cookie(cookie),
        )
        .await;
    let calibration_item = common::id_of(&calibration.json(), "/id");

    let queue = app
        .post(
            &format!("/v1/projects/{project}/annotation-queues"),
            json!({"name": "Review"}),
            Auth::Cookie(cookie),
        )
        .await;
    let queue_id = common::id_of(&queue.json(), "/id");
    let org_id = Uuid::parse_str(org).unwrap();
    let mut tx = app.db.db.tenant(org_id).await.unwrap();
    sqlx::query(
        "insert into traces (id, org_id, project_id, trace_id, input, output, started_at)
         values ($1, $2, $3, 'trace-a', 'hi', 'hello', now())",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(Uuid::parse_str(project).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    let annotation_item = annotation::create_item(
        &mut tx,
        org_id,
        Uuid::parse_str(&queue_id).unwrap(),
        Some("trace-a"),
        None,
        &json!({"reason": "feedback"}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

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
            Auth::Cookie(cookie),
        )
        .await;
    let slo_id = common::id_of(&slo.json(), "/id");

    let webhook = app
        .post(
            &format!("/v1/projects/{project}/webhooks"),
            json!({"url": "https://example.com/hook", "eventTypes": ["run.completed"]}),
            Auth::Cookie(cookie),
        )
        .await;
    let webhook_id = common::id_of(&webhook.json(), "/webhook/id");

    Resources {
        project: project.to_owned(),
        target,
        version,
        suite,
        dataset: dataset_id,
        dataset_item,
        prompt: prompt_id,
        judge: judge_id,
        calibration_item,
        queue: queue_id,
        annotation_item: annotation_item.id.to_string(),
        slo: slo_id,
        webhook: webhook_id,
        trace: "trace-a".to_owned(),
    }
}

#[tokio::test]
async fn every_library_route_answers_404_for_another_tenants_ids() {
    let app = TestApp::new().await;
    let (cookie_a, signup) = app.signup("owner-a@example.com", "Tenant A").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie_a, &org, "Support").await;
    let ids = seed(&app, &cookie_a, &org, &project).await;
    let (cookie_b, _) = app.signup("owner-b@example.com", "Tenant B").await;

    let p = &ids.project;
    let probes: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, format!("/v1/projects/{p}/datasets"), None),
        (
            Method::POST,
            format!("/v1/projects/{p}/datasets"),
            Some(json!({"key": "b", "name": "B"})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/datasets/{}", ids.dataset),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/datasets/{}/items", ids.dataset),
            Some(json!({"items": [{"input": "x"}]})),
        ),
        (
            Method::DELETE,
            format!(
                "/v1/projects/{p}/datasets/{}/items/{}",
                ids.dataset, ids.dataset_item
            ),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/datasets/{}/export.jsonl", ids.dataset),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/datasets/{}/to-suite", ids.dataset),
            Some(json!({"suiteId": ids.suite, "assert": []})),
        ),
        (Method::GET, format!("/v1/projects/{p}/prompts"), None),
        (
            Method::POST,
            format!("/v1/projects/{p}/prompts"),
            Some(json!({"key": "b", "name": "B"})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/prompts/prompt-a"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/prompts/{}/versions", ids.prompt),
            Some(json!({"template": "x"})),
        ),
        (
            Method::PUT,
            format!("/v1/projects/{p}/prompts/{}/labels/production", ids.prompt),
            Some(json!({"version": 1})),
        ),
        (
            Method::GET,
            format!(
                "/v1/projects/{p}/prompts/{}/labels/production/history",
                ids.prompt
            ),
            None,
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/prompts/{}/diff?from=1&to=1", ids.prompt),
            None,
        ),
        (Method::GET, format!("/v1/projects/{p}/judges"), None),
        (
            Method::POST,
            format!("/v1/projects/{p}/judges"),
            Some(json!({
                "key": "b",
                "name": "B",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {}
            })),
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{p}/judges/{}", ids.judge),
            Some(json!({"name": "B"})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/judges/{}/calibration-items", ids.judge),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/judges/{}/calibration-items", ids.judge),
            Some(json!({
                "assertion": {},
                "input": "b",
                "output": "b",
                "humanValue": 0.5
            })),
        ),
        (
            Method::PATCH,
            format!(
                "/v1/projects/{p}/judges/{}/calibration-items/{}",
                ids.judge, ids.calibration_item
            ),
            Some(json!({"humanValue": 0.2})),
        ),
        (
            Method::DELETE,
            format!(
                "/v1/projects/{p}/judges/{}/calibration-items/{}",
                ids.judge, ids.calibration_item
            ),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/judges/{}/calibrate", ids.judge),
            Some(json!({})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/annotation-queues"),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/annotation-queues"),
            Some(json!({"name": "B"})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/annotation-queues/{}/next", ids.queue),
            None,
        ),
        (
            Method::POST,
            format!(
                "/v1/projects/{p}/annotation-items/{}/labels",
                ids.annotation_item
            ),
            Some(json!({"values": {}})),
        ),
        (
            Method::POST,
            format!(
                "/v1/projects/{p}/annotation-items/{}/skip",
                ids.annotation_item
            ),
            Some(json!({})),
        ),
        (Method::GET, format!("/v1/projects/{p}/slos"), None),
        (
            Method::POST,
            format!("/v1/projects/{p}/slos"),
            Some(json!({
                "name": "B",
                "indicator": "error_rate",
                "comparator": "lte",
                "objective": 0.1,
                "windowMinutes": 60
            })),
        ),
        (
            Method::PATCH,
            format!("/v1/projects/{p}/slos/{}", ids.slo),
            Some(json!({"name": "B"})),
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{p}/slos/{}", ids.slo),
            None,
        ),
        (Method::GET, format!("/v1/projects/{p}/alerts"), None),
        (Method::GET, format!("/v1/projects/{p}/webhooks"), None),
        (
            Method::POST,
            format!("/v1/projects/{p}/webhooks"),
            Some(json!({"url": "https://example.com/b", "eventTypes": ["run.completed"]})),
        ),
        (
            Method::DELETE,
            format!("/v1/projects/{p}/webhooks/{}", ids.webhook),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/webhooks/{}/test", ids.webhook),
            Some(json!({})),
        ),
        (
            Method::GET,
            format!("/v1/projects/{p}/webhooks/{}/deliveries", ids.webhook),
            None,
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/playground/run"),
            Some(json!({"targetId": ids.target, "messages": []})),
        ),
        (
            Method::POST,
            format!("/v1/projects/{p}/traces/{}/replay", ids.trace),
            Some(json!({"targetVersionId": ids.version})),
        ),
    ];

    for (method, path, body) in probes {
        let reply = app
            .send(method.clone(), &path, body, Auth::Cookie(&cookie_b))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{method} {path} answered {} ({}), not 404",
            reply.status,
            reply.body
        );
        assert_eq!(reply.code(), "not_found", "{method} {path}");
    }

    // The import body is raw, so it needs its own probe.
    let imported = app
        .send_typed(
            Method::POST,
            &format!("/v1/projects/{p}/datasets/{}/import", ids.dataset),
            "{\"input\":\"x\"}\n".to_owned(),
            "application/x-ndjson",
            Auth::Cookie(&cookie_b),
        )
        .await;
    assert_eq!(imported.status, StatusCode::NOT_FOUND, "{}", imported.body);
    assert_eq!(imported.code(), "not_found");

    app.shutdown().await;
}

#[tokio::test]
async fn an_embed_token_cannot_read_the_library() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;

    let created = app
        .post(
            &format!("/v1/orgs/{org}/embed-keys"),
            json!({"name": "host"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let key_id = Uuid::parse_str(&common::id_of(&created.json(), "/embedKey/id")).unwrap();
    let secret = created.json()["secret"].as_str().unwrap().to_owned();

    let now = Utc::now().timestamp();
    let claims = EmbedClaims {
        iss: key_id.to_string(),
        org: Uuid::parse_str(&org).unwrap(),
        project: Uuid::parse_str(&project).unwrap(),
        target: None,
        views: vec!["agent_quality".to_owned(), "trace".to_owned()],
        permissions: vec!["read".to_owned()],
        sub: Some("host-user-1".to_owned()),
        iat: now,
        exp: now + 600,
    };
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(key_id.to_string());
    let token = jsonwebtoken::encode(
        &header,
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()).unwrap(),
    )
    .unwrap();

    let reply = app
        .get(
            &format!("/v1/projects/{project}/datasets"),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "permission_denied");

    app.shutdown().await;
}

#[tokio::test]
async fn a_read_scoped_key_can_read_but_not_write() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org = common::id_of(&signup, "/org/id");
    let project = app.create_project(&cookie, &org, "Support").await;
    let key = app.create_api_key(&cookie, &project, &["read"]).await;

    let read = app
        .get(
            &format!("/v1/projects/{project}/datasets"),
            Auth::Bearer(&key),
        )
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);

    let write = app
        .post(
            &format!("/v1/projects/{project}/datasets"),
            json!({"key": "new", "name": "New"}),
            Auth::Bearer(&key),
        )
        .await;
    assert_eq!(write.status, StatusCode::FORBIDDEN, "{}", write.body);
    assert_eq!(write.code(), "permission_denied");

    app.shutdown().await;
}

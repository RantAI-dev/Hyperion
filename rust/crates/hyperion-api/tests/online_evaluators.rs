#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Online evaluators, and how they treat ready-made judge templates.
mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp, id_of};
use serde_json::json;

struct Setup {
    app: TestApp,
    cookie: String,
    project_id: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    Setup {
        app,
        cookie,
        project_id,
    }
}

#[tokio::test]
async fn an_online_evaluator_rejects_templates_traces_cannot_score_and_pins_the_version() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/online-evaluators", setup.project_id);

    // A template that needs tool calls or retrieved context can never be satisfied by a trace, so
    // every score would be a guaranteed fail: refuse it at save, not at scoring time.
    for template in ["tool_selection", "faithfulness"] {
        let refused = setup
            .app
            .post(
                &path,
                json!({
                    "name": "bad",
                    "assertion": {"type": "template", "template": template},
                    "sampleRate": 0.5
                }),
                Auth::Cookie(&setup.cookie),
            )
            .await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "{template}: {}",
            refused.body
        );
        refused.assert_invalid_fields(&["/assertion"]);
    }

    // An unknown template is refused by the same server check suites run.
    let unknown = setup
        .app
        .post(
            &path,
            json!({
                "name": "bad",
                "assertion": {"type": "template", "template": "nope"},
                "sampleRate": 0.5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    unknown.assert_invalid_fields(&["/assertion/0/template"]);

    // An unpinned template is stored with the resolved version, so an upgrade does not move it.
    let created = setup
        .app
        .post(
            &path,
            json!({
                "name": "helpful",
                "assertion": {"type": "template", "template": "helpfulness"},
                "sampleRate": 0.5
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["assertion"]["template"], "helpfulness");
    assert_eq!(created.json()["assertion"]["version"], 1);
    let id = id_of(&created.json(), "/id");

    // Patching keeps an unpinned assertion pinned too.
    let repinned = setup
        .app
        .patch(
            &format!("{path}/{id}"),
            json!({"assertion": {"type": "template", "template": "conciseness"}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(repinned.status, StatusCode::OK, "{}", repinned.body);
    assert_eq!(repinned.json()["assertion"]["template"], "conciseness");
    assert_eq!(repinned.json()["assertion"]["version"], 1);

    setup.app.shutdown().await;
}

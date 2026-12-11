#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Suites as code, resolved inheritance with opt-outs, and cursor pagination.
mod common;

use axum::http::{Method, StatusCode};
use common::{Auth, TestApp};
use hyperion_core::suite::{CaseInput, CaseSpec, SuiteSpec};
use hyperion_core::{CasePolicy, SuiteDefaults};
use serde_json::json;

fn case(key: &str) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: Some(CaseInput::Text(format!("hello from {key}"))),
        simulate: None,
        attack: None,
        vars: Default::default(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }
}

fn spec(key: &str, cases: Vec<CaseSpec>) -> SuiteSpec {
    SuiteSpec {
        version: 1,
        key: key.to_owned(),
        name: key.to_owned(),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: Default::default(),
        cases,
    }
}

#[tokio::test]
async fn suite_source_round_trips_and_a_repeat_is_a_no_op() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    app.create_suite(
        &cookie,
        &project_id,
        "support-bot",
        "agent",
        Some(&target_id),
        &["publish", "manual"],
        None,
    )
    .await;

    let suites = app
        .get(
            &format!("/v1/projects/{project_id}/suites"),
            Auth::Cookie(&cookie),
        )
        .await;
    let suite_id = common::id_of(&suites.json(), "/data/0/id");
    // A `SuiteSpec` must carry at least one case (hyperion-core, since 7769a0b), so the suite is
    // given one before its source is read back.
    let created_case = app
        .post(
            &format!("/v1/projects/{project_id}/suites/{suite_id}/cases"),
            json!({"spec": case("refund")}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        created_case.status,
        StatusCode::CREATED,
        "{}",
        created_case.body
    );
    let source = app
        .get(
            &format!("/v1/projects/{project_id}/suites/{suite_id}/source"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(source.status, StatusCode::OK, "{}", source.body);
    assert!(
        source
            .header(axum::http::header::CONTENT_TYPE)
            .unwrap()
            .contains("yaml")
    );
    let parsed = SuiteSpec::from_yaml(&source.body).unwrap();
    assert_eq!(parsed.key, "support-bot");
    assert_eq!(parsed.cases.len(), 1);
    assert_eq!(parsed.cases[0].key, "refund");

    let pushed = spec("support-bot", vec![case("refund"), case("greeting")]);
    let body = serde_json::to_string(&pushed).unwrap();
    let path = format!(
        "/v1/projects/{project_id}/suites/by-key/support-bot/source?level=agent&targetKey=support-bot"
    );

    let first = app
        .send_raw(
            Method::PUT,
            &path,
            Some(body.clone()),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.json()["isChanged"], true);
    assert_eq!(first.json()["suite"]["caseCount"], 2);

    let again = app
        .send_raw(Method::PUT, &path, Some(body), Auth::Cookie(&cookie), true)
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert_eq!(again.json()["isChanged"], false);

    let suite_id = common::id_of(&again.json(), "/suite/id");
    let source = app
        .get(
            &format!("/v1/projects/{project_id}/suites/{suite_id}/source"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(source.status, StatusCode::OK);
    let parsed = SuiteSpec::from_yaml(&source.body).unwrap();
    assert_eq!(parsed.cases.len(), 2);
    assert_eq!(parsed.cases[0].key, "refund");

    app.shutdown().await;
}

#[tokio::test]
async fn resolved_origins_carry_platform_org_and_agent_cases_and_opt_outs() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;

    let (platform, _) = hyperion_db::repo::suites::upsert_platform_from_spec(
        &app.db.db,
        &spec("platform", vec![case("platform-case")]),
    )
    .await
    .unwrap();

    let org_suite = app
        .create_suite(
            &cookie,
            &project_id,
            "org-suite",
            "org",
            None,
            &["publish"],
            Some(&platform.id.to_string()),
        )
        .await;
    let case_reply = app
        .post(
            &format!("/v1/projects/{project_id}/suites/{org_suite}/cases"),
            json!({"spec": {"key": "org-case", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        case_reply.status,
        StatusCode::CREATED,
        "{}",
        case_reply.body
    );
    let org_case_id = common::id_of(&case_reply.json(), "/id");

    let agent_suite = app
        .create_suite(
            &cookie,
            &project_id,
            "agent-suite",
            "agent",
            Some(&target_id),
            &["publish"],
            Some(&org_suite),
        )
        .await;
    let own = app
        .post(
            &format!("/v1/projects/{project_id}/suites/{agent_suite}/cases"),
            json!({"spec": {"key": "agent-case", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.body);

    let opt_out = app
        .post(
            &format!("/v1/projects/{project_id}/suites/{agent_suite}/opt-outs"),
            json!({"caseId": org_case_id, "reason": "covered by the agent suite"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(opt_out.status, StatusCode::CREATED, "{}", opt_out.body);

    let resolved = app
        .get(
            &format!("/v1/projects/{project_id}/suites/{agent_suite}/resolved"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(resolved.status, StatusCode::OK, "{}", resolved.body);
    let body = resolved.json();
    let origins = body["origins"].as_array().unwrap();
    let keys: Vec<&str> = origins
        .iter()
        .map(|o| o["caseKey"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["platform-case", "org-case", "agent-case"]);
    assert_eq!(origins[0]["level"], "platform");
    assert_eq!(origins[1]["level"], "org");
    assert_eq!(origins[2]["level"], "agent");
    assert_eq!(origins[1]["isOptedOut"], true);
    assert_eq!(origins[1]["optOutReason"], "covered by the agent suite");
    assert_eq!(origins[0]["isOptedOut"], false);
    let spec_cases = body["spec"]["cases"].as_array().unwrap();
    assert_eq!(spec_cases.len(), 2, "the opted-out case is not in the spec");

    // The parent chain is root first.
    let detail = app
        .get(
            &format!("/v1/projects/{project_id}/suites/{agent_suite}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK);
    let chain = detail.json()["parentChain"].as_array().unwrap().clone();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0]["key"], "platform");
    assert_eq!(chain[1]["key"], "org-suite");

    app.shutdown().await;
}

#[tokio::test]
async fn a_limit_of_one_walks_every_page() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    for name in ["One", "Two", "Three"] {
        app.create_project(&cookie, &org_id, name).await;
    }

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let query = match &cursor {
            Some(cursor) => format!("?limit=1&cursor={cursor}"),
            None => "?limit=1".to_owned(),
        };
        let page = app
            .get(
                &format!("/v1/orgs/{org_id}/projects{query}"),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.body);
        let body = page.json();
        assert_eq!(body["data"].as_array().unwrap().len(), 1);
        seen.push(common::id_of(&body, "/data/0/id"));
        match body["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => break,
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 3);

    let negative = app
        .get(
            &format!("/v1/orgs/{org_id}/projects?limit=-1"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(negative.status, StatusCode::BAD_REQUEST);
    assert_eq!(negative.code(), "invalid_request");

    app.shutdown().await;
}

#[tokio::test]
async fn a_promptfoo_file_imports_as_suite_yaml_that_saves() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let path = format!("/v1/projects/{project_id}/suites/import");
    let promptfoo = include_str!("../../hyperion-core/tests/fixtures/import/promptfoo-full.yaml");

    let imported = app
        .post(
            &path,
            json!({"format": "promptfoo", "source": promptfoo, "key": "from-promptfoo"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{}", imported.body);
    let body = imported.json();
    assert!(body["caseCount"].as_u64().unwrap() > 0);
    assert!(body["warnings"].is_array());
    assert!(body["existingSuite"].is_null());
    let yaml = body["source"].as_str().unwrap().to_owned();
    let parsed = SuiteSpec::from_yaml(&yaml).unwrap();
    assert_eq!(parsed.key, "from-promptfoo");

    // The preview stored nothing; saving it is the ordinary source push.
    let saved = app
        .send_raw(
            Method::PUT,
            &format!("/v1/projects/{project_id}/suites/by-key/from-promptfoo/source?source=ui"),
            Some(yaml),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let again = app
        .post(
            &path,
            json!({"format": "promptfoo", "source": promptfoo, "key": "from-promptfoo"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        again.json()["existingSuite"]["id"],
        saved.json()["suite"]["id"],
        "a taken key is reported before a save would replace it"
    );
    assert_eq!(
        saved.json()["suite"]["caseCount"].as_u64(),
        body["caseCount"].as_u64()
    );
    // An import made in the web app stays editable there.
    assert_eq!(saved.json()["suite"]["source"], "ui");

    let deepeval = include_str!("../../hyperion-core/tests/fixtures/import/deepeval.json");
    let from_deepeval = app
        .post(
            &path,
            json!({"format": "deepeval", "source": deepeval, "key": "from-deepeval"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        from_deepeval.status,
        StatusCode::OK,
        "{}",
        from_deepeval.body
    );

    // A file that is not the named format, and a bad key, are refused at their fields.
    let garbled = app
        .post(
            &path,
            json!({"format": "deepeval", "source": "tests: [unclosed", "key": "x"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(garbled.status, StatusCode::BAD_REQUEST, "{}", garbled.body);
    assert_eq!(garbled.json()["error"]["errors"][0]["field"], "/source");
    assert!(!garbled.body.contains("unclosed"), "{}", garbled.body);

    let bad_key = app
        .post(
            &path,
            json!({"format": "promptfoo", "source": promptfoo, "key": "Not A Key"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(bad_key.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_key.json()["error"]["errors"][0]["field"], "/key");

    app.shutdown().await;
}

#[tokio::test]
async fn the_suite_list_filters_by_exact_key() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    for key in ["support-bot", "support-bot-extra"] {
        app.create_suite(
            &cookie,
            &project_id,
            key,
            "agent",
            Some(&target_id),
            &["manual"],
            None,
        )
        .await;
    }

    let exact = app
        .get(
            &format!("/v1/projects/{project_id}/suites?key=support-bot"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(exact.status, StatusCode::OK, "{}", exact.body);
    let body = exact.json();
    let data = body["data"].as_array().unwrap();
    assert_eq!(data.len(), 1, "{body}");
    assert_eq!(data[0]["key"], "support-bot");

    let none = app
        .get(
            &format!("/v1/projects/{project_id}/suites?key=nope"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(none.status, StatusCode::OK);
    assert!(none.json()["data"].as_array().unwrap().is_empty());

    app.shutdown().await;
}

fn simulated_case(key: &str) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: None,
        simulate: Some(hyperion_core::SimulateSpec {
            persona: "A customer".to_owned(),
            goal: "Get a refund".to_owned(),
            max_turns: 6,
            opening_message: Some("Hi".to_owned()),
            language: None,
        }),
        attack: None,
        vars: Default::default(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }
}

#[tokio::test]
async fn a_case_saving_a_broken_simulated_shape_is_refused() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    let suite_id = app
        .create_suite(
            &cookie,
            &project_id,
            "support-bot",
            "agent",
            Some(&target_id),
            &[],
            None,
        )
        .await;
    let path = format!("/v1/projects/{project_id}/suites/{suite_id}/cases");

    let mut specked = simulated_case("refund-chat");
    specked.simulate = None;
    let neither = app
        .post(
            &path,
            serde_json::json!({"spec": specked}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(neither.status, StatusCode::BAD_REQUEST, "{}", neither.body);
    neither.assert_invalid_fields(&["/spec"]);

    let mut both = simulated_case("refund-chat");
    both.input = Some(CaseInput::Text("hi".to_owned()));
    let both = app
        .post(
            &path,
            serde_json::json!({"spec": both}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(both.status, StatusCode::BAD_REQUEST, "{}", both.body);
    both.assert_invalid_fields(&["/spec"]);

    let mut huge_turns = simulated_case("refund-chat");
    huge_turns.simulate.as_mut().unwrap().max_turns = u32::MAX;
    let huge = app
        .post(
            &path,
            serde_json::json!({"spec": huge_turns}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(huge.status, StatusCode::BAD_REQUEST, "{}", huge.body);
    huge.assert_invalid_fields(&["/spec/simulate/maxTurns"]);

    let mut conv = simulated_case("refund-chat");
    conv.simulate = None;
    conv.input = Some(CaseInput::Text("hi".to_owned()));
    conv.assert = vec![hyperion_core::Assertion {
        kind: hyperion_core::AssertionKind::KnowledgeRetention,
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }];
    let single_turn = app
        .post(
            &path,
            serde_json::json!({"spec": conv}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(
        single_turn.status,
        StatusCode::BAD_REQUEST,
        "{}",
        single_turn.body
    );
    single_turn.assert_invalid_fields(&["/spec/assert/0"]);

    // A simulated case saves and reads back.
    let saved = app
        .post(
            &path,
            serde_json::json!({"spec": simulated_case("refund-chat")}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.body);
    assert!(saved.body.contains("persona"), "{}", saved.body);

    app.shutdown().await;
}

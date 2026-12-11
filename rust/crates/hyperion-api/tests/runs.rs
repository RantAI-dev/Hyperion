#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Runs: queue, list, read, cancel, trials, comparison, reports and the gate.

mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp, id_of, summary};
use serde_json::{Value, json};
use uuid::Uuid;

struct Setup {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    target_id: String,
    suite_id: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    let suite_id = app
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
            &format!("/v1/projects/{project_id}/suites/{suite_id}/cases"),
            json!({"spec": {"key": "greeting", "input": "hello"}}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(case.status, StatusCode::CREATED, "{}", case.body);
    Setup {
        app,
        cookie,
        org_id,
        project_id,
        target_id,
        suite_id,
    }
}

fn run_body(setup: &Setup) -> Value {
    json!({"suiteId": setup.suite_id, "targetId": setup.target_id})
}

#[tokio::test]
async fn a_run_records_ci_as_its_trigger_and_refuses_another() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);

    let mut ci_body = run_body(&setup);
    ci_body["trigger"] = json!("ci");
    let from_ci = setup
        .app
        .post(&path, ci_body, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(from_ci.status, StatusCode::ACCEPTED, "{}", from_ci.body);
    assert_eq!(from_ci.json()["trigger"], "ci");

    let default = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(default.json()["trigger"], "api");

    let mut unknown = run_body(&setup);
    unknown["trigger"] = json!("publish");
    let refused = setup
        .app
        .post(&path, unknown, Auth::Cookie(&setup.cookie))
        .await;
    refused.assert_invalid_fields(&["/trigger"]);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_run_stores_the_trials_it_was_asked_for() {
    let setup = setup().await;
    let mut body = run_body(&setup);
    body["trials"] = json!(3);
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            body,
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let run_id = id_of(&created.json(), "/id");

    let mut tx = setup.app.tenant(&setup.org_id).await;
    let trials: Option<i32> = sqlx::query_scalar("select trials_per_case from runs where id = $1")
        .bind(Uuid::parse_str(&run_id).unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(trials, Some(3), "the worker reads this to plan the run");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_created_run_is_queued_listed_and_has_one_job() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let body = created.json();
    assert_eq!(body["status"], "queued");
    assert_eq!(body["trigger"], "api");
    assert_eq!(body["suite"]["key"], "smoke");
    assert_eq!(body["target"]["key"], "support-bot");
    let run_id = id_of(&body, "/id");

    let listed = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);

    let read = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{run_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json()["id"], run_id);

    // The job row is in the same transaction as the run, with the fixed payload and dedupe key.
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let (kind, payload, dedupe): (String, Value, String) = sqlx::query_as(
        "select kind, payload, dedupe_key from jobs where org_id = $1 and project_id = $2",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(Uuid::parse_str(&setup.project_id).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(kind, "eval_run");
    assert_eq!(payload["runId"], run_id);
    assert_eq!(dedupe, format!("eval_run:{run_id}"));

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_dry_run_estimates_and_queues_nothing() {
    let setup = setup().await;
    // A judge assertion and a priced model make the estimate bigger than zero.
    let version = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/targets/{}/versions",
                setup.project_id, setup.target_id
            ),
            json!({"label": "v1", "model": "gpt-4o"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(version.status, StatusCode::CREATED, "{}", version.body);

    let mut body = run_body(&setup);
    body["isDryRun"] = json!(true);
    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            body,
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let estimate = reply.json();
    assert_eq!(estimate["cases"], 1);
    assert_eq!(estimate["trials"], 1);
    assert!(estimate["estimatedCostMicroUsd"].as_i64().is_some());

    let listed = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 0);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_budget_below_the_estimate_is_refused() {
    let setup = setup().await;
    let version = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/targets/{}/versions",
                setup.project_id, setup.target_id
            ),
            json!({"label": "v1", "model": "gpt-4o"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(version.status, StatusCode::CREATED, "{}", version.body);

    let mut body = run_body(&setup);
    body["budgetMicroUsd"] = json!(0);
    let refused = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            body,
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.code(), "budget_exceeded");
    assert!(
        refused
            .json()
            .pointer("/error/details/estimatedCostMicroUsd")
            .and_then(Value::as_i64)
            .is_some()
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn an_idempotency_key_replays_and_conflicts() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let body = run_body(&setup);
    let first = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(body.clone()),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "queue-1")],
        )
        .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{}", first.body);
    let run_id = id_of(&first.json(), "/id");

    let replay = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(body),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "queue-1")],
        )
        .await;
    assert_eq!(replay.status, StatusCode::ACCEPTED);
    assert_eq!(id_of(&replay.json(), "/id"), run_id);

    let mut other = run_body(&setup);
    other["trials"] = json!(2);
    let conflict = setup
        .app
        .send_with(
            Method::POST,
            &path,
            Some(other),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "queue-1")],
        )
        .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.code(), "conflict");

    // The key is scoped to the project: another project of the same org may use `queue-1` for its
    // own run and must not receive the first project's response.
    let other_project = setup
        .app
        .create_project(&setup.cookie, &setup.org_id, "Elsewhere")
        .await;
    let other_target = setup
        .app
        .create_target(&setup.cookie, &other_project, "other-bot")
        .await;
    let other_suite = setup
        .app
        .create_suite(
            &setup.cookie,
            &other_project,
            "other-smoke",
            "agent",
            Some(&other_target),
            &["manual"],
            None,
        )
        .await;
    let elsewhere = setup
        .app
        .send_with(
            Method::POST,
            &format!("/v1/projects/{other_project}/runs"),
            Some(json!({"suiteId": other_suite, "targetId": other_target})),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "queue-1")],
        )
        .await;
    assert_eq!(elsewhere.status, StatusCode::ACCEPTED, "{}", elsewhere.body);
    assert_ne!(id_of(&elsewhere.json(), "/id"), run_id);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_queued_run_cancels_but_a_finished_one_does_not() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let first = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let queued = id_of(&first.json(), "/id");
    let cancelled = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs/{queued}/cancel", setup.project_id),
            json!({}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.body);
    assert_eq!(cancelled.json()["status"], "cancelled");

    let second = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let finished = id_of(&second.json(), "/id");
    setup
        .app
        .finish_run(&setup.org_id, &finished, &summary(1.0, 1, 1), None, None)
        .await;
    let refused = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs/{finished}/cancel", setup.project_id),
            json!({}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), "conflict");

    setup.app.shutdown().await;
}

#[tokio::test]
async fn trials_are_ordered_by_case_then_index() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "zebra",
            0,
            true,
            "z",
            5,
        )
        .await;
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "alpha",
            1,
            false,
            "a1",
            7,
        )
        .await;
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "alpha",
            0,
            true,
            "a0",
            3,
        )
        .await;

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{run_id}/trials", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let data = reply.json()["data"].as_array().unwrap().clone();
    let keys: Vec<&str> = data
        .iter()
        .map(|trial| trial["caseKey"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["alpha", "alpha", "zebra"]);
    assert_eq!(data[0]["index"], 0);
    assert_eq!(data[1]["index"], 1);
    assert_eq!(data[0]["scores"].as_array().unwrap().len(), 1);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_run_compares_with_its_default_and_an_explicit_base() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let base = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let base_id = id_of(&base.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &base_id,
            "greeting",
            0,
            true,
            "hi",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &base_id, &summary(1.0, 1, 1), None, None)
        .await;

    let head = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let head_body = head.json();
    assert_eq!(head_body["baselineRunId"], base_id);
    let head_id = id_of(&head_body, "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &head_id,
            "greeting",
            0,
            false,
            "no",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &head_id, &summary(0.0, 1, 1), None, None)
        .await;

    let default = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{head_id}/compare", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(default.status, StatusCode::OK, "{}", default.body);
    let body = default.json();
    assert_eq!(body["baseRunId"], base_id);
    assert_eq!(body["headRunId"], head_id);
    assert!(body["reason"].is_null());
    assert_eq!(body["comparison"]["regressed"], 1);
    assert!((body["comparison"]["passRateDelta"].as_f64().unwrap() + 1.0).abs() < 1e-9);

    let explicit = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{head_id}/compare?baseRunId={base_id}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(explicit.status, StatusCode::OK);

    // A baseline from another suite is a bad request, not a comparison.
    let other_suite = setup
        .app
        .create_suite(
            &setup.cookie,
            &setup.project_id,
            "other",
            "agent",
            Some(&setup.target_id),
            &["manual"],
            None,
        )
        .await;
    let other = setup
        .app
        .post(
            &path,
            json!({"suiteId": other_suite, "targetId": setup.target_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let other_id = id_of(&other.json(), "/id");
    setup
        .app
        .finish_run(&setup.org_id, &other_id, &summary(1.0, 0, 0), None, None)
        .await;
    let wrong_suite = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{head_id}/compare?baseRunId={other_id}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(wrong_suite.status, StatusCode::BAD_REQUEST);
    assert_eq!(wrong_suite.code(), "invalid_request");

    // A side still running cannot be compared yet.
    let head_running = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let running_id = id_of(&head_running.json(), "/id");
    let early = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{base_id}/compare?baseRunId={running_id}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(early.status, StatusCode::CONFLICT, "{}", early.body);
    assert_eq!(early.code(), "run_not_finished");
    assert_eq!(early.json()["error"]["details"]["runId"], running_id);

    // A side that failed has no summary: an answer with a reason, not a 500.
    let failed = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let failed_id = id_of(&failed.json(), "/id");
    {
        let mut tx = setup.app.tenant(&setup.org_id).await;
        hyperion_db::repo::runs::finish(
            &mut tx,
            Uuid::parse_str(&setup.org_id).unwrap(),
            Uuid::parse_str(&failed_id).unwrap(),
            hyperion_core::RunStatus::Failed,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let empty = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{failed_id}/compare?baseRunId={base_id}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert!(empty.json()["comparison"].is_null());
    assert!(
        empty.json()["reason"].as_str().unwrap().contains("failed"),
        "{}",
        empty.body
    );

    setup.app.shutdown().await;
}

/// The full round trip: a stored run whose score came from a template assertion (v1) drops into
/// `scores.assertion`, `summarize` rebuilds the run summary with `templateVersions`, and the
/// compare endpoint reports the change against a v2 run. Two stored runs, through the database,
/// no synthetic shortcut around `scores.assertion`.
#[tokio::test]
async fn a_template_version_change_round_trips_through_runs_and_the_compare_endpoint() {
    use hyperion_core::{Score, ScoreSource, TargetOutput, TrialResult, summarize};

    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);

    let template_trial = |version: u32, is_passed: bool| -> TrialResult {
        TrialResult {
            case_key: "greeting".to_owned(),
            index: 0,
            output: Some(TargetOutput {
                text: "answer".to_owned(),
                latency_ms: 3,
                ..TargetOutput::default()
            }),
            scores: vec![Score {
                metric: "helpfulness".to_owned(),
                value: if is_passed { 1.0 } else { 0.0 },
                is_passed,
                source: ScoreSource::Judge,
                reason: None,
                cost_micro_usd: Some(hyperion_core::MicroUsd(0)),
                assertion: json!({
                    "type": "template", "template": "helpfulness",
                    "version": version, "language": "en",
                }),
            }],
            is_passed,
            error: None,
            judge_cost_micro_usd: Some(hyperion_core::MicroUsd(0)),
        }
    };

    let stored =
        async |app: &common::TestApp, path: String, version: u32, is_passed: bool| -> String {
            let created = app
                .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
                .await;
            assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
            let run_id = id_of(&created.json(), "/id");
            app.add_template_trial(
                &setup.org_id,
                &setup.project_id,
                &run_id,
                "greeting",
                0,
                is_passed,
                "helpfulness",
                "helpfulness",
                version,
            )
            .await;
            // The summary the worker stores: `summarize` reads the score's assertion snapshot.
            let trial = template_trial(version, is_passed);
            let outcomes = vec![hyperion_core::case_outcome(
                "greeting",
                std::slice::from_ref(&trial),
                0.5,
                false,
            )];
            let summary = summarize(std::slice::from_ref(&trial), &outcomes);
            assert_eq!(
                summary.template_versions,
                vec![hyperion_core::MetricTemplate {
                    metric: "helpfulness".to_owned(),
                    template: "helpfulness".to_owned(),
                    version,
                }],
                "the score snapshot must pin the version in the stored summary"
            );
            app.finish_run(&setup.org_id, &run_id, &summary, None, None)
                .await;
            run_id
        };

    let base_id = stored(&setup.app, path.clone(), 1, true).await;
    let head_id = stored(&setup.app, path.clone(), 2, false).await;

    // The score's own snapshot is stored in `scores.assertion` and the run's summary carries it
    // as `templateVersions`, read back through the run view.
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let snapshot: Value =
        sqlx::query_scalar("select assertion from scores where run_id = $1 limit 1")
            .bind(Uuid::parse_str(&base_id).unwrap())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        snapshot["version"], 1,
        "the v1 snapshot is stored end to end"
    );

    let run = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{base_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(run.status, StatusCode::OK, "{}", run.body);
    assert_eq!(
        run.json()["summary"]["templateVersions"],
        json!([{"metric": "helpfulness", "template": "helpfulness", "version": 1}]),
        "stored_report keeps the template versions in the summary"
    );

    let compared = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{head_id}/compare?baseRunId={base_id}",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(compared.status, StatusCode::OK, "{}", compared.body);
    let changes = compared.json()["comparison"]["templateChanges"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(changes.len(), 1, "{}", compared.body);
    assert_eq!(changes[0]["metric"], "helpfulness");
    assert_eq!(
        changes[0]["base"],
        json!([{"template": "helpfulness", "version": 1}])
    );
    assert_eq!(
        changes[0]["head"],
        json!([{"template": "helpfulness", "version": 2}])
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_html_report_escapes_trial_text_and_sets_a_csp() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "greeting",
            0,
            false,
            "<script>alert(1)</script>",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &run_id, &summary(0.0, 1, 1), None, None)
        .await;

    let reply = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{run_id}/report.html",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        Some("text/html; charset=utf-8")
    );
    assert!(
        reply
            .header(header::CONTENT_SECURITY_POLICY)
            .is_some_and(|csp| csp.contains("default-src 'none'"))
    );
    assert!(reply.body.contains("base-uri 'none'"));
    assert!(reply.body.contains("form-action 'none'"));
    assert!(!reply.body.contains("<script>alert(1)</script>"));
    assert!(reply.body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(reply.body.contains("smoke"));

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_junit_report_is_a_well_formed_testsuites_document() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "greeting",
            0,
            true,
            "hi",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &run_id, &summary(1.0, 1, 1), None, None)
        .await;

    let reply = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{run_id}/junit.xml", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.header(header::CONTENT_TYPE), Some("application/xml"));
    assert!(
        reply
            .body
            .starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>")
    );
    assert!(reply.body.contains("<testsuites"));
    assert!(reply.body.trim_end().ends_with("</testsuites>"));
    assert_eq!(
        reply.body.matches("<testsuites").count(),
        reply.body.matches("</testsuites>").count()
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_failed_or_cancelled_run_still_has_reports_and_a_gate() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let created = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "greeting",
            0,
            false,
            "hi",
            5,
        )
        .await;
    // A failed run carries no summary: the worker records one only for a run it could measure.
    {
        let mut tx = setup.app.tenant(&setup.org_id).await;
        hyperion_db::repo::runs::finish(
            &mut tx,
            Uuid::parse_str(&setup.org_id).unwrap(),
            Uuid::parse_str(&run_id).unwrap(),
            hyperion_core::RunStatus::Failed,
            None,
            None,
            None,
            Some(&json!({"code": "internal", "message": "Something went wrong on our side."})),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let html = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{run_id}/report.html",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body
            .contains("No summary: the run failed, so there is no summary."),
        "{}",
        html.body
    );
    assert!(html.body.contains("Run failed"), "{}", html.body);
    assert!(html.body.contains("greeting"), "{}", html.body);

    let junit = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{run_id}/junit.xml", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(junit.status, StatusCode::OK, "{}", junit.body);
    assert!(junit.body.contains("<testsuites"), "{}", junit.body);
    assert!(
        junit
            .body
            .contains("<property name=\"status\" value=\"failed\"/>"),
        "{}",
        junit.body
    );

    let gate = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(gate.status, StatusCode::OK, "{}", gate.body);
    assert_eq!(gate.json()["isPassed"], false);
    assert_eq!(gate.json()["reasons"][0]["code"], "run_not_successful");
    assert!(
        gate.json()["reasons"][0]["message"]
            .as_str()
            .unwrap()
            .contains("failed"),
        "{}",
        gate.body
    );

    // A succeeded run that somehow has no summary must not be a 500 either.
    let created = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let bare_id = id_of(&created.json(), "/id");
    {
        let mut tx = setup.app.tenant(&setup.org_id).await;
        hyperion_db::repo::runs::finish(
            &mut tx,
            Uuid::parse_str(&setup.org_id).unwrap(),
            Uuid::parse_str(&bare_id).unwrap(),
            hyperion_core::RunStatus::Succeeded,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let bare = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": bare_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(bare.status, StatusCode::OK, "{}", bare.body);
    assert_eq!(bare.json()["isPassed"], false);
    assert_eq!(bare.json()["reasons"][0]["code"], "run_not_successful");
    assert!(
        bare.json()["reasons"][0]["message"]
            .as_str()
            .unwrap()
            .contains("without a summary"),
        "{}",
        bare.body
    );

    // A cancelled run is the other way to stop without a summary.
    let created = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let cancelled_id = id_of(&created.json(), "/id");
    let cancelled = setup
        .app
        .post(
            &format!(
                "/v1/projects/{}/runs/{cancelled_id}/cancel",
                setup.project_id
            ),
            json!({}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.body);

    let html = setup
        .app
        .get(
            &format!(
                "/v1/projects/{}/runs/{cancelled_id}/report.html",
                setup.project_id
            ),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body
            .contains("No summary: the run was cancelled, so there is no summary."),
        "{}",
        html.body
    );

    let gate = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": cancelled_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(gate.status, StatusCode::OK, "{}", gate.body);
    assert_eq!(gate.json()["isPassed"], false);
    assert!(
        gate.json()["reasons"][0]["message"]
            .as_str()
            .unwrap()
            .contains("cancelled"),
        "{}",
        gate.body
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_gate_needs_a_finished_run_and_honours_an_override() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let created = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let run_id = id_of(&created.json(), "/id");

    let early = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(early.status, StatusCode::CONFLICT);
    assert_eq!(early.code(), "run_not_finished");
    assert_eq!(early.json()["error"]["details"]["runId"], run_id);

    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "greeting",
            0,
            true,
            "hi",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &run_id, &summary(1.0, 1, 1), None, None)
        .await;

    let passed = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id, "gate": {"minPassRate": 0.5}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(passed.status, StatusCode::OK, "{}", passed.body);
    assert_eq!(passed.json()["isPassed"], true);
    assert_eq!(passed.json()["runId"], run_id);

    let failed = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id, "gate": {"minPassRate": 1.1}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(failed.status, StatusCode::OK);
    assert_eq!(failed.json()["isPassed"], false);
    assert!(!failed.json()["reasons"].as_array().unwrap().is_empty());

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_suite_without_a_gate_cannot_pass_the_gate() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");
    setup
        .app
        .add_trial(
            &setup.org_id,
            &setup.project_id,
            &run_id,
            "greeting",
            0,
            true,
            "hi",
            5,
        )
        .await;
    setup
        .app
        .finish_run(&setup.org_id, &run_id, &summary(1.0, 1, 1), None, None)
        .await;

    // Every trial passed and the run succeeded, but the suite's gate is `{}`: the default
    // `GateSpec` must not stand in for one, or CI passes a suite that never asked to be gated.
    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["isPassed"], false);
    assert_eq!(reply.json()["reasons"][0]["code"], "no_gate");
    assert_eq!(
        reply.json()["reasons"][0]["message"],
        "This suite has no gate. Set one in the suite or pass `gate` in the request."
    );

    // A `gate` in the request is still an explicit choice, and it evaluates.
    let passed = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id, "gate": {"minPassRate": 0.5}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(passed.status, StatusCode::OK, "{}", passed.body);
    assert_eq!(passed.json()["isPassed"], true);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_stored_baseline_never_crosses_a_project() {
    let setup = setup().await;
    let other_project = setup
        .app
        .create_project(&setup.cookie, &setup.org_id, "Elsewhere")
        .await;
    let other_target = setup
        .app
        .create_target(&setup.cookie, &other_project, "other-bot")
        .await;
    let other_suite = setup
        .app
        .create_suite(
            &setup.cookie,
            &other_project,
            "other-smoke",
            "agent",
            Some(&other_target),
            &["manual"],
            None,
        )
        .await;

    // A succeeded run in the other project, on the other project's suite and target.
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let resolved = json!({"version": 1, "key": "other-smoke", "name": "Other", "cases": []});
    let foreign = hyperion_db::repo::runs::create(
        &mut tx,
        &hyperion_db::repo::runs::NewRun {
            org_id: Uuid::parse_str(&setup.org_id).unwrap(),
            project_id: Uuid::parse_str(&other_project).unwrap(),
            suite_id: Uuid::parse_str(&other_suite).unwrap(),
            target_id: Uuid::parse_str(&other_target).unwrap(),
            target_version_id: None,
            trigger: "api",
            resolved_suite: &resolved,
            baseline_run_id: None,
            estimated_cost_micro_usd: None,
            budget_micro_usd: None,
            trials_per_case: None,
            is_redteam: false,
            created_by: None,
        },
    )
    .await
    .unwrap();
    hyperion_db::repo::runs::finish(
        &mut tx,
        Uuid::parse_str(&setup.org_id).unwrap(),
        foreign.id,
        hyperion_core::RunStatus::Succeeded,
        Some(&summary(1.0, 0, 0)),
        None,
        None,
        None,
    )
    .await
    .unwrap();
    // This project's run points at the other project's suite and target; the baseline lookup must
    // not reach the other project's run with the same suite and target.
    let local = hyperion_db::repo::runs::create(
        &mut tx,
        &hyperion_db::repo::runs::NewRun {
            org_id: Uuid::parse_str(&setup.org_id).unwrap(),
            project_id: Uuid::parse_str(&setup.project_id).unwrap(),
            suite_id: Uuid::parse_str(&other_suite).unwrap(),
            target_id: Uuid::parse_str(&other_target).unwrap(),
            target_version_id: None,
            trigger: "api",
            resolved_suite: &resolved,
            baseline_run_id: None,
            estimated_cost_micro_usd: None,
            budget_micro_usd: None,
            trials_per_case: None,
            is_redteam: false,
            created_by: None,
        },
    )
    .await
    .unwrap();
    let baseline = hyperion_db::repo::runs::baseline_for(
        &mut tx,
        Uuid::parse_str(&setup.org_id).unwrap(),
        local.id,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(
        baseline.is_none(),
        "a baseline must be in the run's own project"
    );

    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_gate_wait_longer_than_the_request_budget_is_invalid() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");

    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id, "waitSeconds": 26}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    reply.assert_invalid_fields(&["/waitSeconds"]);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_gate_waits_for_a_run_that_finishes_while_it_polls() {
    let setup = setup().await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/runs", setup.project_id),
            run_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let run_id = id_of(&created.json(), "/id");

    let db = setup.app.db.db.clone();
    let org_id = Uuid::parse_str(&setup.org_id).unwrap();
    let run_uuid = Uuid::parse_str(&run_id).unwrap();
    let finished = summary(1.0, 1, 1);
    let writer = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let mut tx = db.tenant(org_id).await.unwrap();
        hyperion_db::repo::runs::finish(
            &mut tx,
            org_id,
            run_uuid,
            hyperion_core::RunStatus::Succeeded,
            Some(&finished),
            None,
            None,
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    });

    let reply = setup
        .app
        .post(
            &format!("/v1/projects/{}/gate", setup.project_id),
            json!({"runId": run_id, "waitSeconds": 2, "gate": {"minPassRate": 0.5}}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    writer.await.unwrap();
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["runId"], run_id);
    assert_eq!(reply.json()["isPassed"], true);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn another_tenant_sees_not_found_for_every_run_route() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/runs", setup.project_id);
    let created = setup
        .app
        .post(&path, run_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    let run_id = id_of(&created.json(), "/id");

    let (other_cookie, other) = setup.app.signup("other@example.com", "Other").await;
    let other_org = id_of(&other, "/org/id");
    let other_project = setup
        .app
        .create_project(&other_cookie, &other_org, "Elsewhere")
        .await;
    let other_target = setup
        .app
        .create_target(&other_cookie, &other_project, "other-bot")
        .await;
    let other_suite = setup
        .app
        .create_suite(
            &other_cookie,
            &other_project,
            "other-smoke",
            "agent",
            Some(&other_target),
            &["manual"],
            None,
        )
        .await;
    let other_run = setup
        .app
        .post(
            &format!("/v1/projects/{other_project}/runs"),
            json!({"suiteId": other_suite, "targetId": other_target}),
            Auth::Cookie(&other_cookie),
        )
        .await;
    let other_run_id = id_of(&other_run.json(), "/id");

    let reads: Vec<String> = vec![
        format!("/v1/projects/{0}/runs/{run_id}", setup.project_id),
        format!("/v1/projects/{0}/runs/{run_id}/trials", setup.project_id),
        format!("/v1/projects/{0}/runs/{run_id}/compare", setup.project_id),
        format!(
            "/v1/projects/{0}/runs/{run_id}/report.html",
            setup.project_id
        ),
        format!("/v1/projects/{0}/runs/{run_id}/junit.xml", setup.project_id),
    ];
    for path in reads {
        let reply = setup.app.get(&path, Auth::Cookie(&other_cookie)).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }

    // Mutations on another tenant's run are 404 too, not 403.
    for (path, body) in [
        (
            format!("/v1/projects/{0}/runs/{run_id}/cancel", setup.project_id),
            json!({}),
        ),
        (
            format!("/v1/projects/{0}/gate", setup.project_id),
            json!({"runId": run_id}),
        ),
    ] {
        let reply = setup
            .app
            .post(&path, body, Auth::Cookie(&other_cookie))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }

    // The other tenant's run is invisible through this project too.
    let hidden = setup
        .app
        .get(
            &format!("/v1/projects/{}/runs/{other_run_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);

    setup.app.shutdown().await;
}

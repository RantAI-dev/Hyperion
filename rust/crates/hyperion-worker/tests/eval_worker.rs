//! End-to-end eval jobs against a mock target.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use std::time::Duration;

use hyperion_db::models::run::ScoreRecord;
use hyperion_db::repo::{model_prices, runs, trials};
use hyperion_worker::JobError;
use hyperion_worker::config::WorkerConfig;
use support::{Fixture, case, contains, http_scorer, http_target, rubric, script_scorer, suite};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn target_server(output: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "output": output,
            "model": "gpt-4o-mini",
            "usage": {"input": 10, "output": 5}
        })))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn an_eval_run_writes_trials_scores_summary_gate_and_event() {
    let fixture = Fixture::new().await;
    let server = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "eval-suite",
        vec![case(
            "refund",
            "where is my refund?",
            vec![contains("refund")],
        )],
    );
    let suite_id = fixture
        .suite("eval-suite", serde_json::json!({"minPassRate": 1.0}))
        .await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .webhook("https://example.test/hook", &["run.completed"], "whsec")
        .await;
    let job_id = fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;
    assert_eq!(job.id, job_id);

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert!(run.summary.is_some(), "the summary is stored");
    assert!(run.gate_result.is_some(), "the gate is stored");
    assert_eq!(run.progress_done, 1);
    assert_eq!(run.progress_total, 1);
    assert!(
        run.cost_micro_usd.is_some_and(|cost| cost > 0),
        "the target costs money"
    );
    assert!(!run.is_cost_partial);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].is_passed);
    assert_eq!(
        fixture
            .count(
                "select count(*) from scores where trial_id = $1",
                rows[0].id
            )
            .await,
        1
    );

    let jobs = fixture.jobs_of_kind("webhook").await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].payload["eventType"], "run.completed");
    assert_eq!(jobs[0].payload["data"]["runId"], run_id.to_string());
    fixture.drop().await;
}

async fn target_server_with_model(model: &str, output: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "output": output,
            "model": model,
            "usage": {"input": 10, "output": 5}
        })))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn an_unpriced_model_stores_an_unknown_cost_not_zero() {
    let fixture = Fixture::new().await;
    // `gpt-5-mini` has no row in the price table this deployment ships.
    let server = target_server_with_model("gpt-5-mini", "looks fine").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite("unpriced-suite", vec![case("one", "q1", vec![])]);
    let suite_id = fixture.suite("unpriced-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert!(
        run.cost_micro_usd.is_none(),
        "an unpriced run has no cost, not zero"
    );
    assert!(run.is_cost_partial);
    assert!(rows[0].cost_micro_usd.is_none());
    let summary = run.summary.as_ref().unwrap().0.clone();
    assert!(summary.cost_micro_usd.is_none());
    assert!(summary.is_cost_partial);
    fixture.drop().await;
}

#[tokio::test]
async fn a_price_an_admin_stores_prices_the_next_run() {
    let fixture = Fixture::new().await;
    let mut system = fixture.db().system().await.unwrap();
    model_prices::replace_all(
        &mut system,
        &[model_prices::NewPrice {
            provider: "openai".to_owned(),
            model_prefix: "gpt-5-mini".to_owned(),
            input_micro_usd_per_mtok: 250_000,
            output_micro_usd_per_mtok: 2_000_000,
        }],
    )
    .await
    .unwrap();
    system.commit().await.unwrap();
    let server = target_server_with_model("gpt-5-mini", "looks fine").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite("priced-suite", vec![case("one", "q1", vec![])]);
    let suite_id = fixture.suite("priced-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert!(run.cost_micro_usd.is_some_and(|cost| cost > 0));
    assert!(!run.is_cost_partial);
    fixture.drop().await;
}

#[tokio::test]
async fn a_run_pinned_to_three_trials_runs_every_case_three_times() {
    let fixture = Fixture::new().await;
    let server = target_server("anything").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "trials-suite",
        vec![
            case("one", "q1", vec![contains("anything")]),
            case("two", "q2", vec![contains("anything")]),
        ],
    );
    let suite_id = fixture.suite("trials-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture.pin_trials(run_id, 3).await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert_eq!(run.progress_total, 6);
    assert_eq!(rows.len(), 6, "two cases at three trials each");
    let ones = rows.iter().filter(|trial| trial.case_key == "one").count();
    let twos = rows.iter().filter(|trial| trial.case_key == "two").count();
    assert_eq!((ones, twos), (3, 3));
    fixture.drop().await;
}

#[tokio::test]
async fn a_suite_with_no_gate_stores_no_gate_result() {
    let fixture = Fixture::new().await;
    let server = target_server("anything").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite("ungated-suite", vec![case("one", "q1", vec![])]);
    // The suites API stores `{}` when the owner configured no thresholds.
    let suite_id = fixture.suite("ungated-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert!(run.summary.is_some());
    assert!(
        run.gate_result.is_none(),
        "a suite with no thresholds must not store a passing gate"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_budget_below_the_estimate_stops_before_the_first_trial() {
    let fixture = Fixture::new().await;
    let server = target_server("anything").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "budget-suite",
        vec![
            case("one", "q1", vec![contains("anything")]),
            case("two", "q2", vec![contains("anything")]),
        ],
    );
    let suite_id = fixture.suite("budget-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(
            suite_id,
            target_id,
            version_id,
            &spec,
            "queued",
            Some(1),
            None,
        )
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(run.error.as_ref().unwrap()["code"], "budget_exceeded");
    // An HTTP target cannot be priced up front, so the runner runs one trial to learn its cost
    // and then stops: it must not run the second case.
    assert!(rows.len() < 2, "the budget stopped the run early");
    fixture.drop().await;
}

#[tokio::test]
async fn the_same_job_twice_writes_no_duplicate_trials() {
    let fixture = Fixture::new().await;
    let server = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "twice-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("twice-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();
    fixture.process(&job).await.unwrap();

    assert_eq!(
        fixture
            .count("select count(*) from trials where run_id = $1", run_id)
            .await,
        1
    );
    assert_eq!(
        fixture
            .count("select count(*) from scores where run_id = $1", run_id)
            .await,
        1
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_failing_run_compares_with_a_passing_baseline_and_regresses() {
    let fixture = Fixture::new().await;
    let passing = target_server("a refund is on the way").await;
    let failing = target_server("I do not know").await;
    let (target_id, version_one) = fixture
        .target("http", http_target(&format!("{}/t", passing.uri())), None)
        .await;
    let version_two = fixture
        .target_version(
            target_id,
            serde_json::json!({"url": format!("{}/t", failing.uri())}),
        )
        .await;
    let spec = suite(
        "compare-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture
        .suite("compare-suite", serde_json::json!({"minPassRate": 1.0}))
        .await;
    fixture
        .webhook(
            "https://example.test/hook",
            &["run.completed", "run.regressed"],
            "whsec",
        )
        .await;
    let baseline = fixture
        .run(
            suite_id,
            target_id,
            version_one,
            &spec,
            "queued",
            None,
            None,
        )
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": baseline}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let head = fixture
        .run(
            suite_id,
            target_id,
            version_two,
            &spec,
            "queued",
            None,
            Some(baseline),
        )
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": head}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, head)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    let gate = run.gate_result.as_ref().unwrap();
    assert_eq!(gate["isPassed"], false);
    let comparison = run.comparison.as_ref().unwrap();
    assert_eq!(comparison["regressed"], 1);
    let events = fixture.jobs_of_kind("webhook").await;
    assert!(
        events
            .iter()
            .any(|job| job.payload["eventType"] == "run.regressed"),
        "a regression emits its own event"
    );
    assert!(
        events
            .iter()
            .any(|job| job.payload["eventType"] == "run.completed")
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_cancelled_run_stops_before_every_trial_ran() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(600))
                .set_body_json(serde_json::json!({"output": "a refund", "model": "gpt-4o-mini"})),
        )
        .mount(&server)
        .await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let mut spec = suite(
        "cancel-suite",
        vec![
            case("one", "q1", vec![contains("refund")]),
            case("two", "q2", vec![contains("refund")]),
            case("three", "q3", vec![contains("refund")]),
            case("four", "q4", vec![contains("refund")]),
        ],
    );
    spec.defaults.concurrency = 1;
    let suite_id = fixture.suite("cancel-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;

    let worker = fixture.worker();
    let handle = tokio::spawn(async move { worker.handle(&job).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    fixture
        .sql("update runs set status = 'cancelled' where true")
        .await;
    tokio::time::timeout(Duration::from_secs(15), handle)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "cancelled");
    assert!(
        rows.len() < 4,
        "the watcher stopped the run before every trial"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_job_for_one_org_cannot_read_another_orgs_run() {
    let fixture = Fixture::new().await;
    let (other_org, other_project) = hyperion_db::testing::seed_org(fixture.db(), "other").await;
    let other_run = Uuid::now_v7();
    {
        let mut tx = fixture.db().tenant(other_org).await.unwrap();
        let (target_id, version_id) = insert_run_deps(&mut tx, other_org, other_project).await;
        sqlx::query(
            "insert into runs
               (id, org_id, project_id, suite_id, target_id, target_version_id, status, trigger,
                resolved_suite)
             values ($1, $2, $3, $4, $5, $6, 'queued', 'manual', '{}')",
        )
        .bind(other_run)
        .bind(other_org)
        .bind(other_project)
        .bind(suite_for_org(&mut tx, other_org, other_project).await)
        .bind(target_id)
        .bind(version_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": other_run}), None)
        .await;
    let job = fixture.claim().await;

    let error: JobError = fixture.process(&job).await.unwrap_err();
    assert_eq!(error.code, "not_found");

    let mut tx = fixture.db().tenant(other_org).await.unwrap();
    let run = runs::get(&mut tx, other_org, other_run)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "queued");
    fixture.drop().await;
}

async fn insert_run_deps(tx: &mut hyperion_db::Tx, org: Uuid, project: Uuid) -> (Uuid, Uuid) {
    let target_id = Uuid::now_v7();
    let version_id = Uuid::now_v7();
    sqlx::query(
        "insert into targets (id, org_id, project_id, key, name, kind, config)
         values ($1, $2, $3, 't', 't', 'http', '{}')",
    )
    .bind(target_id)
    .bind(org)
    .bind(project)
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "insert into target_versions (id, org_id, project_id, target_id, version)
         values ($1, $2, $3, $4, 1)",
    )
    .bind(version_id)
    .bind(org)
    .bind(project)
    .bind(target_id)
    .execute(&mut **tx)
    .await
    .unwrap();
    (target_id, version_id)
}

async fn suite_for_org(tx: &mut hyperion_db::Tx, org: Uuid, project: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into suites (id, org_id, project_id, level, key, name)
         values ($1, $2, $3, 'org', 's', 's')",
    )
    .bind(id)
    .bind(org)
    .bind(project)
    .execute(&mut **tx)
    .await
    .unwrap();
    id
}

async fn judge_server(model: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": model,
            "choices": [{"message": {"content": "{\"reason\": \"clear\", \"score\": 5}"}}],
            "usage": {"prompt_tokens": 800, "completion_tokens": 300}
        })))
        .mount(&server)
        .await;
    server
}

/// A judge that also plays the simulated user: simulator calls (whose system prompt says
/// "simulated user") get `<<done>>`; assertions get a perfect rubric.
async fn simulator_judge_server(model: &str) -> MockServer {
    let model = model.to_owned();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |request: &wiremock::Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let blob = body["messages"].to_string();
            let content = if blob.contains("simulated user") {
                "<<done>>".to_owned()
            } else {
                "{\"reason\": \"clear\", \"score\": 5}".to_owned()
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model": model,
                "choices": [{"message": {"content": content}}],
                "usage": {"prompt_tokens": 800, "completion_tokens": 300}
            }))
        })
        .mount(&server)
        .await;
    server
}

/// Runs one judged case and returns the run and the judge that scored it.
async fn run_with_judge(fixture: &Fixture, judge_model: &str) -> (Uuid, Uuid) {
    let target = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", target.uri())), None)
        .await;
    let judge = judge_server(judge_model).await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge_id = fixture
        .judge(&format!("{}/v1", judge.uri()), judge_model, "JUDGE_KEY")
        .await;
    let spec = suite(
        "judged-suite",
        vec![case(
            "refund",
            "where is my refund?",
            vec![rubric("Explains the refund.")],
        )],
    );
    let suite_id = fixture.suite("judged-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();
    (run_id, judge_id)
}

async fn scores_of(fixture: &Fixture, run_id: Uuid) -> Vec<ScoreRecord> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scores = sqlx::query_as::<_, ScoreRecord>(
        "select * from scores where run_id = $1 order by created_at, id",
    )
    .bind(run_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    scores
}

#[tokio::test]
async fn a_judged_eval_score_records_the_judge_and_its_cost() {
    let fixture = Fixture::new().await;
    let (run_id, judge_id) = run_with_judge(&fixture, "gpt-4o-mini").await;

    let scores = scores_of(&fixture, run_id).await;
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "judge");
    assert_eq!(scores[0].judge_id, Some(judge_id));
    assert!(
        scores[0].cost_micro_usd.is_some_and(|cost| cost > 0),
        "the judge call's cost lands on its score"
    );

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rows[0].judge_cost_micro_usd, scores[0].cost_micro_usd);
    fixture.drop().await;
}

#[tokio::test]
async fn an_unpriced_judge_eval_score_records_an_unknown_cost() {
    let fixture = Fixture::new().await;
    let (run_id, judge_id) = run_with_judge(&fixture, "unpriced-model").await;

    let scores = scores_of(&fixture, run_id).await;
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "judge");
    assert_eq!(scores[0].judge_id, Some(judge_id));
    assert_eq!(
        scores[0].cost_micro_usd, None,
        "a model with no price row costs an unknown amount, not nothing"
    );

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rows[0].judge_cost_micro_usd, None);
    fixture.drop().await;
}

#[tokio::test]
async fn a_rule_score_costs_nothing_and_names_no_judge() {
    let fixture = Fixture::new().await;
    let target = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", target.uri())), None)
        .await;
    let spec = suite(
        "rule-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("rule-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let scores = scores_of(&fixture, run_id).await;
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "rule");
    assert_eq!(scores[0].cost_micro_usd, Some(0));
    assert_eq!(scores[0].judge_id, None);
    fixture.drop().await;
}

#[tokio::test]
async fn a_worker_whose_lease_was_taken_writes_no_run_and_no_event() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(600))
                .set_body_json(serde_json::json!({
                    "output": "a refund",
                    "model": "gpt-4o-mini",
                    "usage": {"input": 10, "output": 5}
                })),
        )
        .mount(&server)
        .await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "lease-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("lease-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .webhook("https://example.test/hook", &["run.completed"], "whsec")
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let kinds = vec!["eval_run".to_owned()];
    let first = hyperion_db::repo::jobs::claim(fixture.db(), "worker-a", &kinds)
        .await
        .unwrap()
        .unwrap();
    let mut config = WorkerConfig::for_test("postgres://unused");
    config.worker_id = "worker-a".to_owned();
    // No beat during the test, so only the test decides when the lease looks stale.
    config.heartbeat_seconds = 300;
    let worker_a = fixture.worker_with(config);

    let running = tokio::spawn(async move { worker_a.handle(&first).await });
    tokio::time::sleep(Duration::from_millis(250)).await;
    // The queue decides worker-a is gone, hands the job to worker-b, and worker-a finishes late.
    fixture
        .sql("update jobs set locked_at = now() - interval '1 hour' where true")
        .await;
    hyperion_db::repo::jobs::requeue_stale(fixture.db(), 60)
        .await
        .unwrap();
    let second = hyperion_db::repo::jobs::claim(fixture.db(), "worker-b", &kinds)
        .await
        .unwrap()
        .unwrap();

    let error = tokio::time::timeout(Duration::from_secs(15), running)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.lease_lost, "worker-a knows it lost the job");

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "running", "worker-a wrote no terminal state");
    assert!(run.summary.is_none());
    assert!(run.finished_at.is_none());
    assert!(
        fixture.jobs_of_kind("webhook").await.is_empty(),
        "worker-a queued no event"
    );

    let mut config = WorkerConfig::for_test("postgres://unused");
    config.worker_id = "worker-b".to_owned();
    let worker_b = fixture.worker_with(config);
    worker_b.handle(&second).await.unwrap();
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        run.status, "succeeded",
        "the worker that owns the lease finishes it: {:?}",
        run.error
    );
    assert_eq!(fixture.jobs_of_kind("webhook").await.len(), 1);
    fixture.drop().await;
}

#[tokio::test]
async fn a_script_assertion_smuggled_past_the_api_is_a_trial_error() {
    // Defence in depth: the API refuses script scorers, but a suite written straight into the
    // database must meet the same refusal at run time, not a silent pass.
    let fixture = Fixture::new().await;
    let server = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "smuggled",
        vec![case(
            "refund",
            "where is my refund?",
            vec![script_scorer(&["python3", "score.py"])],
        )],
    );
    let suite_id = fixture.suite("smuggled", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(rows.len(), 1);
    let error = rows[0].error.as_deref().unwrap();
    assert!(error.contains("Script scorers run only"), "{error}");
    assert_eq!(
        fixture
            .count(
                "select count(*) from scores where trial_id = $1",
                rows[0].id
            )
            .await,
        0,
        "a refused trial stores no score"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn an_http_scorer_scores_the_trial_with_source_code() {
    let fixture = Fixture::new().await;
    let server = target_server("a refund is on the way").await;
    Mock::given(method("POST"))
        .and(path("/score"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"score": 0.7, "reason": "clear enough"})),
        )
        .mount(&server)
        .await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "scored",
        vec![case(
            "refund",
            "where is my refund?",
            vec![http_scorer(&format!("{}/score", server.uri()))],
        )],
    );
    let suite_id = fixture
        .suite("scored", serde_json::json!({"minPassRate": 1.0}))
        .await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    let scores: Vec<ScoreRecord> =
        sqlx::query_as("select * from scores where trial_id = $1 order by created_at, id")
            .bind(rows[0].id)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded");
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].metric, "http");
    assert_eq!(scores[0].source, "code");
    assert!((scores[0].value - 0.7).abs() < 1e-9);
    assert!(scores[0].is_passed);
    assert_eq!(scores[0].reason.as_deref(), Some("clear enough"));
    fixture.drop().await;
}

#[tokio::test]
async fn a_simulated_case_runs_through_the_eval_worker() {
    let fixture = Fixture::new().await;
    let target = target_server("a refund is on the way").await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", target.uri())), None)
        .await;
    // The judge model both scores assertions and plays the user; after the first answer it
    // answers `<<done>>`, so the conversation ends as goal_met with one target call.
    let judge = simulator_judge_server("gpt-4o-mini").await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(
            &format!("{}/v1", judge.uri()),
            "receipt-simulator",
            "JUDGE_KEY",
        )
        .await;
    let spec = suite(
        "simulated-suite",
        vec![hyperion_core::CaseSpec {
            key: "refund-chat".to_owned(),
            description: None,
            input: None,
            simulate: Some(hyperion_core::SimulateSpec {
                persona: "A customer".to_owned(),
                goal: "Get a refund".to_owned(),
                max_turns: 6,
                opening_message: Some("Hi, my order arrived damaged.".to_owned()),
                language: None,
            }),
            attack: None,
            vars: Default::default(),
            expected: None,
            context: Vec::new(),
            assert: vec![contains("refund")],
            tags: Vec::new(),
            policy: hyperion_core::CasePolicy::Default,
            trials: None,
            source_trace_id: None,
        }],
    );
    let suite_id = fixture
        .suite("simulated-suite", serde_json::json!({}))
        .await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let job = fixture.claim_kind("eval_run").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    let rows = trials::list(&mut tx, fixture.org, run_id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "succeeded", "{:?}", rows[0].error);
    assert_eq!(rows.len(), 1);
    let output = rows[0].output.as_ref().unwrap();
    assert_eq!(output.text, "a refund is on the way");
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::GoalMet)
    );
    // Opening plus one answer, both on the transcript.
    assert_eq!(output.conversation.as_ref().unwrap().len(), 2);
    assert!(rows[0].is_passed);
    fixture.drop().await;
}

//! The loop itself: claiming, finishing, and returning work to the queue on shutdown.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use std::time::Duration;

use hyperion_db::repo::jobs;
use hyperion_worker::config::WorkerConfig;
use hyperion_worker::job_loop::run_until;
use support::{Fixture, case, contains, http_target, suite};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn target_server(delay: Duration) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(ResponseTemplate::new(200).set_delay(delay).set_body_json(
            serde_json::json!({
                "output": "a refund",
                "model": "gpt-4o-mini",
                "usage": {"input": 10, "output": 5}
            }),
        ))
        .mount(&server)
        .await;
    server
}

async fn locked_at(fixture: &Fixture, id: uuid::Uuid) -> Option<chrono::DateTime<chrono::Utc>> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    job.locked_at
}

async fn job_status(fixture: &Fixture, id: uuid::Uuid) -> String {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    job.status
}

#[tokio::test]
async fn the_loop_claims_runs_and_marks_the_job_succeeded() {
    let fixture = Fixture::new().await;
    let server = target_server(Duration::ZERO).await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "loop-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("loop-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    let job_id = fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;

    let mut config = WorkerConfig::for_test("postgres://unused");
    config.poll_interval = Duration::from_millis(20);
    let worker = fixture.worker_with(config);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run_until(worker, async move {
        let _ = stopped.await;
    }));

    let mut status = String::new();
    for _ in 0..100 {
        status = job_status(&fixture, job_id).await;
        if status == "succeeded" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, "succeeded");
    fixture.drop().await;
}

#[tokio::test]
async fn shutdown_returns_a_running_job_to_the_queue() {
    let fixture = Fixture::new().await;
    let server = target_server(Duration::from_secs(5)).await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "shutdown-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("shutdown-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    let job_id = fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;

    let mut config = WorkerConfig::for_test("postgres://unused");
    config.poll_interval = Duration::from_millis(20);
    config.stop_timeout_seconds = 1;
    let worker = fixture.worker_with(config);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run_until(worker, async move {
        let _ = stopped.await;
    }));

    let mut status = String::new();
    for _ in 0..100 {
        status = job_status(&fixture, job_id).await;
        if status == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, "running");
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(8), handle)
        .await
        .unwrap()
        .unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, job_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(job.status, "queued");
    assert!(job.locked_by.is_none());
    fixture.drop().await;
}

/// An owner connection to the same throwaway database. The app role cannot change a table, and one
/// test has to make a write fail the way an outage would.
async fn owner_pool(fixture: &Fixture) -> sqlx::PgPool {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let name = sqlx::query_scalar::<_, String>("select current_database()")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let base = std::env::var("HYPERION_TEST_DATABASE_URL").unwrap();
    let (head, _) = base.rsplit_once('/').unwrap();
    sqlx::PgPool::connect(&format!("{head}/{name}"))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_whose_job_runs_out_of_attempts_is_finished_not_left_running() {
    let fixture = Fixture::new().await;
    let server = target_server(Duration::ZERO).await;
    let (target_id, version_id) = fixture
        .target("http", http_target(&format!("{}/t", server.uri())), None)
        .await;
    let spec = suite(
        "give-up-suite",
        vec![case("refund", "where?", vec![contains("refund")])],
    );
    let suite_id = fixture.suite("give-up-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(suite_id, target_id, version_id, &spec, "queued", None, None)
        .await;
    fixture
        .webhook("https://example.test/hook", &["run.completed"], "whsec")
        .await;
    let job_id = fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    fixture
        .sql("update jobs set max_attempts = 1 where true")
        .await;
    // The run's observer cannot write a trial, so every attempt fails retryably and the only
    // attempt is the last one.
    let owner = owner_pool(&fixture).await;
    sqlx::query("alter table trials rename to trials_unavailable")
        .execute(&owner)
        .await
        .unwrap();

    let mut config = WorkerConfig::for_test("postgres://unused");
    config.poll_interval = Duration::from_millis(20);
    let worker = fixture.worker_with(config);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run_until(worker, async move {
        let _ = stopped.await;
    }));
    let mut status = String::new();
    for _ in 0..100 {
        status = job_status(&fixture, job_id).await;
        if status == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, "failed", "the last attempt gave up");

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let run = hyperion_db::repo::runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "failed", "the run does not stay running");
    assert_eq!(run.error.as_ref().unwrap()["code"], "internal");
    assert!(run.finished_at.is_some());
    let events = fixture.jobs_of_kind("webhook").await;
    assert!(
        events
            .iter()
            .any(|job| job.payload["eventType"] == "run.completed"
                && job.payload["data"]["status"] == "failed"),
        "the give-up emits run.completed with its status"
    );
    owner.close().await;
    fixture.drop().await;
}

#[tokio::test]
async fn a_panicking_handler_stops_the_beat_and_the_job_leaves_running() {
    let fixture = Fixture::new().await;
    let job_id = fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": uuid::Uuid::now_v7(),
                "eventId": uuid::Uuid::now_v7(),
                "eventType": "run.completed",
                "occurredAt": "2026-12-11T08:30:00.000Z",
                "data": {}
            }),
            None,
        )
        .await;
    fixture
        .sql("update jobs set max_attempts = 1 where true")
        .await;
    let job = fixture.claim().await;
    let mut config = WorkerConfig::for_test("postgres://unused");
    config.heartbeat_seconds = 1;
    let worker = fixture.worker_with(config);

    let result = hyperion_worker::job_loop::run_supervised(&worker, &job, async {
        panic!("the handler panicked");
    })
    .await;
    let error = result.unwrap_err();
    assert_eq!(error.code, "internal");
    assert!(error.retryable, "a panic is worth another attempt");

    let before = locked_at(&fixture, job_id).await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(
        before,
        locked_at(&fixture, job_id).await,
        "the beat stopped with the handler instead of keeping the job alive"
    );

    hyperion_worker::job_loop::finish_attempt(&worker, &job, Err(error)).await;
    assert_eq!(job_status(&fixture, job_id).await, "failed");
    fixture.drop().await;
}

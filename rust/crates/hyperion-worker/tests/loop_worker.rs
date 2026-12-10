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

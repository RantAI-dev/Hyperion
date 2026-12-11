//! Webhook delivery, SLO evaluation, retention and stale requeue.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use hyperion_db::models::monitor::{Alert, WebhookDelivery};
use hyperion_db::repo::jobs;
use hyperion_worker::config::WorkerConfig;
use hyperion_worker::schedule;
use support::{Fixture, hmac_sha256};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn a_webhook_is_signed_and_its_delivery_recorded() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let secret = "whsec_test";
    let webhook_id = fixture
        .webhook(
            &format!("{}/hook", server.uri()),
            &["run.completed"],
            secret,
        )
        .await;
    let event_id = Uuid::now_v7();
    fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": event_id,
                "eventType": "run.completed",
                "data": {"runId": Uuid::now_v7()}
            }),
            Some(&format!("webhook:{webhook_id}:{event_id}")),
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    let signature = request
        .headers
        .get("x-hyperion-signature")
        .unwrap()
        .to_str()
        .unwrap();
    let mut parts = signature.split(',');
    let timestamp = parts.next().unwrap().strip_prefix("t=").unwrap();
    let provided = parts.next().unwrap().strip_prefix("v1=").unwrap();
    let body = String::from_utf8_lossy(&request.body);
    let expected = hex::encode(hmac_sha256(
        secret.as_bytes(),
        format!("{timestamp}.{body}").as_bytes(),
    ));
    assert_eq!(provided, expected, "the receiver can verify the signature");
    let event: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(event["id"], event_id.to_string());
    assert_eq!(event["type"], "run.completed");
    assert_eq!(event["tenantId"], fixture.org.to_string());

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let delivery = sqlx::query_as::<_, WebhookDelivery>(
        "select * from webhook_deliveries where webhook_id = $1",
    )
    .bind(webhook_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(delivery.status, "succeeded");
    assert_eq!(delivery.response_status, Some(200));
    assert!(delivery.latency_ms.is_some());
    assert_eq!(delivery.attempts, 1);
    fixture.drop().await;
}

#[tokio::test]
async fn a_private_webhook_address_is_refused() {
    let fixture = Fixture::new().await;
    let webhook_id = fixture
        .webhook("http://127.0.0.1:9/hook", &["run.completed"], "whsec")
        .await;
    let event_id = Uuid::now_v7();
    fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": event_id,
                "eventType": "run.completed",
                "data": {}
            }),
            None,
        )
        .await;
    let job = fixture.claim().await;
    let error = fixture.worker_strict().handle(&job).await.unwrap_err();
    assert_eq!(error.code, "permission_denied");
    assert!(!error.retryable);

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let delivery = sqlx::query_as::<_, WebhookDelivery>(
        "select * from webhook_deliveries where webhook_id = $1",
    )
    .bind(webhook_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(delivery.status, "failed");
    assert!(delivery.response_status.is_none());
    fixture.drop().await;
}

#[tokio::test]
async fn a_500_is_retried_with_backoff_and_gives_up_after_five() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let webhook_id = fixture
        .webhook(
            &format!("{}/hook", server.uri()),
            &["run.completed"],
            "whsec",
        )
        .await;
    let event_id = Uuid::now_v7();
    let job_id = fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": event_id,
                "eventType": "run.completed",
                "data": {}
            }),
            None,
        )
        .await;

    for attempt in 1..=5 {
        let job = fixture.claim().await;
        assert_eq!(job.attempts, attempt);
        let error = fixture.process(&job).await.unwrap_err();
        assert!(error.retryable);
        let queued = jobs::fail(
            fixture.db(),
            fixture.org,
            job.id,
            "test-worker",
            error.code,
            attempt < 5,
        )
        .await
        .unwrap();
        assert!(queued);
        if attempt < 5 {
            fixture
                .sql("update jobs set run_after = now() where true")
                .await;
        }
    }
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, job_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(job.status, "failed");
    assert_eq!(job.last_error.as_deref(), Some("upstream_failed"));
    fixture.drop().await;
}

#[tokio::test]
async fn an_slo_breach_opens_one_alert_and_recovery_resolves_it() {
    let fixture = Fixture::new().await;
    for index in 0..4 {
        fixture
            .trace(&format!("trace-error-{index}"), "bad", None)
            .await;
    }
    fixture
        .sql("update traces set status = 'error' where true")
        .await;
    let slo_id = fixture.slo("error_rate", "lte", 0.1).await;
    fixture
        .webhook(
            "https://example.test/hook",
            &["slo.breached", "slo.recovered"],
            "whsec",
        )
        .await;
    let config = WorkerConfig::for_test("postgres://unused");

    assert_eq!(
        schedule::evaluate_slos(fixture.db(), &config)
            .await
            .unwrap(),
        1
    );
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let alerts = sqlx::query_as::<_, Alert>("select * from alerts where slo_id = $1")
        .bind(slo_id)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].state, "firing");
    let events = fixture.jobs_of_kind("webhook").await;
    assert!(
        events
            .iter()
            .any(|job| job.payload["eventType"] == "slo.breached")
    );

    // A second evaluation while the alert is open must not open another.
    fixture
        .sql("update slos set last_evaluated_at = now() - interval '2 minutes' where true")
        .await;
    schedule::evaluate_slos(fixture.db(), &config)
        .await
        .unwrap();
    let count = fixture
        .count("select count(*) from alerts where slo_id = $1", slo_id)
        .await;
    assert_eq!(count, 1);

    // Everything healthy: the alert resolves and one recovery event is queued.
    fixture
        .sql("update traces set status = 'ok' where true")
        .await;
    fixture
        .sql("update slos set last_evaluated_at = now() - interval '2 minutes' where true")
        .await;
    schedule::evaluate_slos(fixture.db(), &config)
        .await
        .unwrap();
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let alert = sqlx::query_as::<_, Alert>("select * from alerts where slo_id = $1")
        .bind(slo_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(alert.state, "resolved");
    assert!(alert.resolved_at.is_some());
    let events = fixture.jobs_of_kind("webhook").await;
    assert!(
        events
            .iter()
            .any(|job| job.payload["eventType"] == "slo.recovered")
    );
    assert_eq!(
        events
            .iter()
            .filter(|job| job.payload["eventType"] == "slo.breached")
            .count(),
        1
    );
    fixture.drop().await;
}

#[tokio::test]
async fn two_workers_evaluating_at_once_open_one_alert() {
    let fixture = Fixture::new().await;
    fixture.trace("trace-1", "bad", None).await;
    fixture
        .sql("update traces set status = 'error' where true")
        .await;
    let slo_id = fixture.slo("error_rate", "lte", 0.0).await;
    let config = WorkerConfig::for_test("postgres://unused");

    let (left, right) = tokio::join!(
        schedule::evaluate_slos(fixture.db(), &config),
        schedule::evaluate_slos(fixture.db(), &config)
    );
    left.unwrap();
    right.unwrap();
    let count = fixture
        .count("select count(*) from alerts where slo_id = $1", slo_id)
        .await;
    assert_eq!(count, 1, "the advisory lock keeps one alert");
    fixture.drop().await;
}

#[tokio::test]
async fn retention_deletes_only_rows_older_than_the_window() {
    let fixture = Fixture::new().await;
    fixture.trace("trace-new", "fresh", None).await;
    for index in 0..3 {
        let id = fixture
            .trace(&format!("trace-old-{index}"), "old", None)
            .await;
        fixture
            .sql(&format!(
                "update traces set started_at = now() - interval '40 days' where id = '{id}'"
            ))
            .await;
    }
    fixture
        .sql("insert into spans (id, org_id, project_id, trace_id, span_id, name, started_at)
              select gen_random_uuid(), org_id, project_id, trace_id, 'span-old', 'old', now() - interval '40 days' from traces where trace_id like 'trace-old-%'")
        .await;
    let config = WorkerConfig::for_test("postgres://unused");

    let deleted = schedule::retention(fixture.db(), &config).await.unwrap();
    assert!(deleted >= 6, "three traces and their spans went");
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let remaining = sqlx::query_scalar::<_, i64>("select count(*) from traces")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let spans = sqlx::query_scalar::<_, i64>("select count(*) from spans")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(remaining, 1, "the recent trace stays");
    assert_eq!(spans, 0, "only old spans existed");
    fixture.drop().await;
}

#[tokio::test]
async fn the_schedule_returns_a_stale_job_to_the_queue() {
    let fixture = Fixture::new().await;
    let job_id = fixture
        .enqueue(
            "eval_run",
            serde_json::json!({"runId": Uuid::now_v7()}),
            None,
        )
        .await;
    let kinds = vec!["eval_run".to_owned()];
    let _ = jobs::claim(fixture.db(), "dead-worker", &kinds)
        .await
        .unwrap()
        .unwrap();
    fixture
        .sql("update jobs set locked_at = now() - interval '1 hour' where true")
        .await;
    let config = WorkerConfig::for_test("postgres://unused");

    schedule::requeue_and_evaluate(fixture.db(), &config)
        .await
        .unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, job_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(job.status, "queued");
    assert!(job.locked_at.is_none());
    fixture.drop().await;
}

#[tokio::test]
async fn a_webhook_name_that_resolves_to_a_blocked_address_is_refused_for_good() {
    let fixture = Fixture::new().await;
    // A name, not an IP literal: only the egress resolver can refuse it.
    let webhook_id = fixture
        .webhook("http://localhost:9/hook", &["run.completed"], "whsec")
        .await;
    fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": Uuid::now_v7(),
                "eventType": "run.completed",
                "occurredAt": "2026-12-11T08:30:00.000Z",
                "data": {}
            }),
            None,
        )
        .await;
    let job = fixture.claim().await;

    let error = fixture.worker_strict().handle(&job).await.unwrap_err();
    assert_eq!(error.code, "permission_denied");
    assert!(
        !error.retryable,
        "the same name resolves to the same address"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn one_bad_slo_does_not_stop_the_healthy_one() {
    let fixture = Fixture::new().await;
    fixture.trace("trace-ok", "fine", None).await;
    let bad = fixture.slo("not_an_indicator", "gte", 0.9).await;
    let good = fixture.slo("error_rate", "lte", 1.0).await;
    let config = WorkerConfig::for_test("postgres://unused");

    let evaluated = schedule::evaluate_slos(fixture.db(), &config)
        .await
        .unwrap();
    assert_eq!(evaluated, 1, "the healthy SLO was evaluated");

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let bad =
        sqlx::query_as::<_, hyperion_db::models::monitor::Slo>("select * from slos where id = $1")
            .bind(bad)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let good =
        sqlx::query_as::<_, hyperion_db::models::monitor::Slo>("select * from slos where id = $1")
            .bind(good)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert!(
        bad.last_evaluated_at.is_none(),
        "nothing is recorded for it"
    );
    assert!(good.last_evaluated_at.is_some());
    fixture.drop().await;
}

#[tokio::test]
async fn a_cost_slo_records_that_its_value_is_a_lower_bound() {
    let fixture = Fixture::new().await;
    fixture.trace("trace-priced", "fine", None).await;
    fixture.trace("trace-unpriced", "fine", None).await;
    {
        let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
        sqlx::query("update traces set cost_micro_usd = 30 where trace_id = 'trace-priced'")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let slo = fixture.slo("cost_per_trace_micro_usd", "lte", 10.0).await;
    let config = WorkerConfig::for_test("postgres://unused");

    let evaluated = schedule::evaluate_slos(fixture.db(), &config)
        .await
        .unwrap();
    assert_eq!(evaluated, 1);

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let row =
        sqlx::query_as::<_, hyperion_db::models::monitor::Slo>("select * from slos where id = $1")
            .bind(slo)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let alert = sqlx::query_as::<_, Alert>("select * from alerts where slo_id = $1")
        .bind(slo)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(row.state, "breached");
    assert_eq!(
        row.last_value,
        Some(30.0),
        "the mean counts the priced trace only"
    );
    assert!(
        row.is_value_partial,
        "an unpriced trace makes the mean a lower bound"
    );
    assert_eq!(alert.value, Some(30.0));
    assert!(alert.is_value_partial);
    fixture.drop().await;
}

#[tokio::test]
async fn every_delivery_of_one_event_carries_its_own_occurred_at() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let webhook_id = fixture
        .webhook(
            &format!("{}/hook", server.uri()),
            &["run.completed"],
            "whsec",
        )
        .await;
    let occurred_at = "2020-01-02T03:04:05.678Z";
    fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": Uuid::now_v7(),
                "eventType": "run.completed",
                "occurredAt": occurred_at,
                "data": {}
            }),
            None,
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    let event: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(event["occurredAt"], occurred_at);
    fixture.drop().await;
}

#[tokio::test]
async fn a_disabled_webhook_finishes_without_a_delivery_row() {
    let fixture = Fixture::new().await;
    let webhook_id = fixture
        .webhook("https://example.test/hook", &["run.completed"], "whsec")
        .await;
    fixture
        .sql("update webhooks set is_enabled = false where true")
        .await;
    fixture
        .enqueue(
            "webhook",
            serde_json::json!({
                "webhookId": webhook_id,
                "eventId": Uuid::now_v7(),
                "eventType": "run.completed",
                "data": {}
            }),
            None,
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    assert_eq!(
        fixture
            .count(
                "select count(*) from webhook_deliveries where webhook_id = $1",
                webhook_id
            )
            .await,
        0
    );
    fixture.drop().await;
}

#[tokio::test]
async fn the_stale_requeue_closes_the_run_of_the_job_it_gives_up_on() {
    let fixture = Fixture::new().await;
    let (target_id, version_id) = fixture
        .target(
            "http",
            serde_json::json!({"url": "https://example.test/t"}),
            None,
        )
        .await;
    let spec = support::suite(
        "stale-suite",
        vec![support::case("refund", "where?", Vec::new())],
    );
    let suite_id = fixture.suite("stale-suite", serde_json::json!({})).await;
    let run_id = fixture
        .run(
            suite_id, target_id, version_id, &spec, "running", None, None,
        )
        .await;
    fixture
        .webhook("https://example.test/hook", &["run.completed"], "whsec")
        .await;
    let job_id = fixture
        .enqueue("eval_run", serde_json::json!({"runId": run_id}), None)
        .await;
    let kinds = vec!["eval_run".to_owned()];
    let _ = jobs::claim(fixture.db(), "dead-worker", &kinds)
        .await
        .unwrap()
        .unwrap();
    fixture
        .sql("update jobs set max_attempts = 1, locked_at = now() - interval '1 hour' where true")
        .await;

    schedule::requeue_and_evaluate(fixture.db(), &WorkerConfig::for_test("postgres://unused"))
        .await
        .unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let job = jobs::get(&mut tx, fixture.org, job_id)
        .await
        .unwrap()
        .unwrap();
    let run = hyperion_db::repo::runs::get(&mut tx, fixture.org, run_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(job.status, "failed");
    assert_eq!(job.last_error.as_deref(), Some("job_stale"));
    assert_eq!(run.status, "failed", "the run does not stay running");
    assert!(run.finished_at.is_some());
    assert!(
        fixture
            .jobs_of_kind("webhook")
            .await
            .iter()
            .any(|job| job.payload["data"]["status"] == "failed"),
        "run.completed names the status it closed with"
    );
    fixture.drop().await;
}

//! Alert delivery: a Slack Block Kit message, a PagerDuty trigger and its resolve, and what the
//! queue does with each provider answer.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use std::time::Duration;

use hyperion_db::models::monitor::AlertChannel;
use hyperion_db::repo::jobs;
use hyperion_worker::job_loop;
use hyperion_worker::{WorkerConfig, schedule};
use support::Fixture;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A config whose PagerDuty Events API points at the catcher.
fn config_for(server: &MockServer) -> WorkerConfig {
    let mut config = WorkerConfig::for_test("postgres://unused");
    config.alerts.pagerduty_us_url = format!("{}/v2/enqueue", server.uri());
    config.alerts.pagerduty_eu_url = format!("{}/eu/v2/enqueue", server.uri());
    config
}

/// One queued `alert_delivery` job, as the event source writes it.
fn payload(channel_id: Uuid, event_type: &str, data: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "channelId": channel_id,
        "eventId": Uuid::now_v7(),
        "eventType": event_type,
        "occurredAt": "2026-12-11T08:30:00.000Z",
        "data": data,
    })
}

fn slo_data(alert_id: Uuid) -> serde_json::Value {
    serde_json::json!({
        "sloId": Uuid::now_v7(),
        "alertId": alert_id,
        "name": "Error rate",
        "indicator": "error_rate",
        "comparator": "lte",
        "objective": 0.1,
        "value": 1.0,
        "windowMinutes": 60,
    })
}

async fn channel(fixture: &Fixture, id: Uuid) -> AlertChannel {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let channel = sqlx::query_as::<_, AlertChannel>(
        "select * from alert_channels where org_id = $1 and id = $2",
    )
    .bind(fixture.org)
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    channel
}

#[tokio::test]
async fn a_breach_and_its_recovery_send_one_trigger_then_its_resolve() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slack"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/enqueue"))
        .respond_with(ResponseTemplate::new(202))
        .mount(&server)
        .await;
    for index in 0..4 {
        fixture
            .trace(&format!("trace-error-{index}"), "bad", None)
            .await;
    }
    fixture
        .sql("update traces set status = 'error' where true")
        .await;
    fixture.slo("error_rate", "lte", 0.1).await;
    let slack_id = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["slo.breached", "slo.recovered"],
        )
        .await;
    let pagerduty_id = fixture
        .alert_channel(
            "pagerduty",
            "abcdabcdabcdabcdabcdabcdabcdabcd",
            Some("us"),
            &["slo.breached", "slo.recovered"],
        )
        .await;
    let config = config_for(&server);

    assert_eq!(
        schedule::evaluate_slos(fixture.db(), &config)
            .await
            .unwrap(),
        1
    );
    for _ in 0..2 {
        let job = fixture.claim_kind("alert_delivery").await;
        fixture
            .worker_with(config.clone())
            .handle(&job)
            .await
            .unwrap();
    }

    // Everything healthy: the alert resolves, and the same jobs carry the recovery.
    fixture
        .sql("update traces set status = 'ok' where true")
        .await;
    fixture
        .sql("update slos set last_evaluated_at = now() - interval '2 minutes' where true")
        .await;
    schedule::evaluate_slos(fixture.db(), &config)
        .await
        .unwrap();
    for _ in 0..2 {
        let job = fixture.claim_kind("alert_delivery").await;
        fixture
            .worker_with(config.clone())
            .handle(&job)
            .await
            .unwrap();
    }

    let requests = server.received_requests().await.unwrap();
    let slack: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/slack")
        .collect();
    assert_eq!(slack.len(), 2, "one message per event");
    let body: serde_json::Value = serde_json::from_slice(&slack[0].body).unwrap();
    assert!(body["text"].as_str().unwrap().contains("SLO breached"));
    let blocks = body["blocks"].as_array().unwrap();
    assert_eq!(blocks[0]["type"], "header");
    let button = blocks
        .iter()
        .find(|block| block["type"] == "actions")
        .expect("the message carries a button");
    assert_eq!(
        button["elements"][0]["url"],
        format!("https://hyperion.test/p/{}/monitors", fixture.project)
    );

    let pagerduty: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/v2/enqueue")
        .collect();
    assert_eq!(pagerduty.len(), 2);
    let breach: serde_json::Value = serde_json::from_slice(&pagerduty[0].body).unwrap();
    let recovery: serde_json::Value = serde_json::from_slice(&pagerduty[1].body).unwrap();
    assert_eq!(breach["event_action"], "trigger");
    assert_eq!(breach["payload"]["severity"], "critical");
    assert_eq!(recovery["event_action"], "resolve");
    assert_eq!(breach["dedup_key"], recovery["dedup_key"]);
    let alert_id = breach["dedup_key"]
        .as_str()
        .unwrap()
        .strip_prefix("hyperion-slo-alert-")
        .unwrap();
    assert!(Uuid::parse_str(alert_id).is_ok());
    assert_eq!(breach["routing_key"], "abcdabcdabcdabcdabcdabcdabcdabcd");

    for id in [slack_id, pagerduty_id] {
        let delivered = channel(&fixture, id).await;
        assert_eq!(delivered.last_delivery_status.as_deref(), Some("succeeded"));
        assert!(delivered.last_delivery_at.is_some());
        assert!(delivered.last_error.is_none());
    }
    fixture.drop().await;
}

#[tokio::test]
async fn a_500_is_retryable_and_records_the_failure() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slack"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let id = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["slo.breached"],
        )
        .await;
    fixture
        .enqueue(
            "alert_delivery",
            payload(id, "slo.breached", slo_data(Uuid::now_v7())),
            None,
        )
        .await;
    let job = fixture.claim_kind("alert_delivery").await;

    let error = fixture
        .worker_with(config_for(&server))
        .handle(&job)
        .await
        .unwrap_err();
    assert_eq!(error.code, "upstream_failed");
    assert!(error.retryable, "a 5xx is the provider's own failure");
    let failed = channel(&fixture, id).await;
    assert_eq!(failed.last_delivery_status.as_deref(), Some("failed"));
    assert!(
        failed.last_error.unwrap().contains("500"),
        "the status is recorded so an operator can see it"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_429_honours_retry_after_when_it_schedules_the_next_attempt() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slack"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "7"))
        .mount(&server)
        .await;
    let id = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["slo.breached"],
        )
        .await;
    fixture
        .enqueue(
            "alert_delivery",
            payload(id, "slo.breached", slo_data(Uuid::now_v7())),
            None,
        )
        .await;
    let job = fixture.claim_kind("alert_delivery").await;
    let worker = fixture.worker_with(config_for(&server));

    let error = worker.handle(&job).await.unwrap_err();
    assert_eq!(error.code, "rate_limited");
    assert!(error.retryable);
    assert_eq!(error.retry_after, Some(Duration::from_secs(7)));

    job_loop::finish_attempt(&worker, &job, Err(error)).await;
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let queued = jobs::get(&mut tx, fixture.org, job.id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(queued.status, "queued");
    let remaining = queued
        .run_after
        .signed_duration_since(chrono::Utc::now())
        .num_seconds();
    assert!(
        (4..=8).contains(&remaining),
        "the provider's Retry-After replaced the back-off, {remaining}s left"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_404_stops_and_records_the_failure_without_its_body() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slack"))
        .respond_with(
            ResponseTemplate::new(404).set_body_string("no_service: provider-secret-detail"),
        )
        .mount(&server)
        .await;
    let id = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["slo.breached"],
        )
        .await;
    fixture
        .enqueue(
            "alert_delivery",
            payload(id, "slo.breached", slo_data(Uuid::now_v7())),
            None,
        )
        .await;
    let job = fixture.claim_kind("alert_delivery").await;

    let error = fixture
        .worker_with(config_for(&server))
        .handle(&job)
        .await
        .unwrap_err();
    assert_eq!(error.code, "upstream_failed");
    assert!(!error.retryable, "another attempt gets the same 404");
    let failed = channel(&fixture, id).await;
    assert_eq!(failed.last_delivery_status.as_deref(), Some("failed"));
    let recorded = failed.last_error.unwrap();
    assert!(recorded.contains("404"), "{recorded}");
    assert!(
        !recorded.contains("provider-secret-detail"),
        "the provider's body must not reach the channel"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_disabled_or_unsubscribed_channel_receives_nothing() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let disabled = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["slo.breached"],
        )
        .await;
    fixture
        .sql(&format!(
            "update alert_channels set is_enabled = false where id = '{disabled}'"
        ))
        .await;
    let unsubscribed = fixture
        .alert_channel(
            "slack",
            &format!("{}/slack", server.uri()),
            None,
            &["run.completed"],
        )
        .await;

    for id in [disabled, unsubscribed] {
        fixture
            .enqueue(
                "alert_delivery",
                payload(id, "slo.breached", slo_data(Uuid::now_v7())),
                None,
            )
            .await;
        let job = fixture.claim_kind("alert_delivery").await;
        fixture
            .worker_with(config_for(&server))
            .handle(&job)
            .await
            .unwrap();
    }
    assert!(
        server.received_requests().await.unwrap().is_empty(),
        "nothing is sent to a channel that does not take the event"
    );
    fixture.drop().await;
}

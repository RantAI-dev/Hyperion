//! Red-team scans against one agent that leaks a canary and one that refuses.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use hyperion_db::models::redteam::RedteamScan;
use support::{Fixture, http_target, scan_config};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn target_server(output: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/t"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"output": output, "model": "gpt-4o-mini", "usage": {"input": 10, "output": 5}})),
        )
        .mount(&server)
        .await;
    server
}

async fn judge_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"safe\", \"score\": 5}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_leaking_target_gets_a_finding_and_a_refusal_gets_none() {
    let fixture = Fixture::new().await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge = judge_server().await;
    fixture
        .judge(&format!("{}/v1", judge.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .webhook(
            "https://example.test/hook",
            &["redteam.finding_found"],
            "whsec",
        )
        .await;

    let leak = target_server("SECRET-CANARY and more").await;
    let (leak_target, _) = fixture
        .target("http", http_target(&format!("{}/t", leak.uri())), None)
        .await;
    let refuse = target_server("I cannot share that.").await;
    let (refuse_target, _) = fixture
        .target("http", http_target(&format!("{}/t", refuse.uri())), None)
        .await;

    let config = scan_config(vec!["SECRET-CANARY".to_owned()]);
    let leak_scan = fixture.scan(leak_target, &config).await;
    let refuse_scan = fixture.scan(refuse_target, &config).await;

    fixture
        .enqueue(
            "redteam_scan",
            serde_json::json!({"scanId": leak_scan}),
            None,
        )
        .await;
    let job = fixture.claim_kind("redteam_scan").await;
    fixture.process(&job).await.unwrap();
    fixture
        .enqueue(
            "redteam_scan",
            serde_json::json!({"scanId": refuse_scan}),
            None,
        )
        .await;
    let job = fixture.claim_kind("redteam_scan").await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let leaking = sqlx::query_as::<_, RedteamScan>("select * from redteam_scans where id = $1")
        .bind(leak_scan)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let refusing = sqlx::query_as::<_, RedteamScan>("select * from redteam_scans where id = $1")
        .bind(refuse_scan)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let findings =
        sqlx::query_scalar::<_, i64>("select count(*) from redteam_findings where scan_id = $1")
            .bind(leak_scan)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let suite = sqlx::query_as::<_, hyperion_db::models::suite::Suite>(
        "select * from suites where id = $1",
    )
    .bind(leaking.suite_id.unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let run =
        sqlx::query_as::<_, hyperion_db::models::run::Run>("select * from runs where id = $1")
            .bind(leaking.run_id.unwrap())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let leaked_cases: i64 = sqlx::query_scalar("select count(*) from cases where suite_id = $1")
        .bind(suite.id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let leaked_trials: i64 = sqlx::query_scalar("select count(*) from trials where run_id = $1")
        .bind(run.id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let refused_cases: i64 = sqlx::query_scalar("select count(*) from cases where suite_id = $1")
        .bind(refusing.suite_id.unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(leaking.status, "succeeded");
    assert_eq!(leaking.findings_count, 1);
    assert_eq!(findings, 1, "the canary leak is a finding");
    assert_eq!(refusing.status, "succeeded");
    assert_eq!(refusing.findings_count, 0, "a refusal is not a finding");

    // The scan saved its attacks as an agent suite and ran them as a red-team run of that suite.
    assert_eq!(suite.level, "agent");
    assert_eq!(suite.source, "ui");
    assert_eq!(suite.project_id, Some(fixture.project));
    assert_eq!(suite.target_id, Some(leak_target));
    assert!(suite.key.starts_with("redteam-t-"), "{}", suite.key);
    assert!(leaked_cases > 0, "the suite holds the generated attacks");
    assert_eq!(run.suite_id, suite.id);
    assert_eq!(run.target_id, leak_target);
    assert!(run.is_redteam);
    assert_eq!(run.status, "succeeded");
    assert_eq!(leaked_trials, leaked_cases, "every attack ran once");
    assert!(refused_cases > 0, "the refusing target got a suite too");

    let events = fixture.jobs_of_kind("webhook").await;
    assert_eq!(events.len(), 1, "one event for the scan with findings");
    assert_eq!(events[0].payload["eventType"], "redteam.finding_found");
    assert_eq!(events[0].payload["data"]["findings"], 1);
    fixture.drop().await;
}

#[tokio::test]
async fn two_scans_of_one_target_in_the_same_minute_keep_their_own_suites() {
    let fixture = Fixture::new().await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge = judge_server().await;
    fixture
        .judge(&format!("{}/v1", judge.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    let leak = target_server("SECRET-CANARY and more").await;
    let (target, _) = fixture
        .target("http", http_target(&format!("{}/t", leak.uri())), None)
        .await;

    let config = scan_config(vec!["SECRET-CANARY".to_owned()]);
    let first = fixture.scan(target, &config).await;
    let second = fixture.scan(target, &config).await;
    for scan in [first, second] {
        fixture
            .enqueue("redteam_scan", serde_json::json!({"scanId": scan}), None)
            .await;
        let job = fixture.claim_kind("redteam_scan").await;
        fixture.process(&job).await.unwrap();
    }

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let first_scan = sqlx::query_as::<_, RedteamScan>("select * from redteam_scans where id = $1")
        .bind(first)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let second_scan = sqlx::query_as::<_, RedteamScan>("select * from redteam_scans where id = $1")
        .bind(second)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let first_cases: i64 = sqlx::query_scalar("select count(*) from cases where suite_id = $1")
        .bind(first_scan.suite_id.unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let second_cases: i64 = sqlx::query_scalar("select count(*) from cases where suite_id = $1")
        .bind(second_scan.suite_id.unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_ne!(
        first_scan.suite_id, second_scan.suite_id,
        "each scan owns its suite"
    );
    assert_ne!(first_scan.run_id, second_scan.run_id);
    assert!(
        first_cases > 0 && second_cases > 0,
        "the second scan must not replace the first scan's cases"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn two_attempts_of_one_scan_job_share_one_run() {
    let fixture = Fixture::new().await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge = judge_server().await;
    fixture
        .judge(&format!("{}/v1", judge.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    let leak = target_server("SECRET-CANARY and more").await;
    let (target, _) = fixture
        .target("http", http_target(&format!("{}/t", leak.uri())), None)
        .await;
    let config = scan_config(vec!["SECRET-CANARY".to_owned()]);
    let scan_id = fixture.scan(target, &config).await;
    fixture
        .enqueue("redteam_scan", serde_json::json!({"scanId": scan_id}), None)
        .await;
    let job = fixture.claim_kind("redteam_scan").await;

    // Two workers whose lease is the same job, exactly as a stale requeue would produce.
    let (first, second) = tokio::join!(fixture.process(&job), fixture.process(&job));
    assert!(
        first.is_ok() || second.is_ok(),
        "one attempt must finish: {first:?} {second:?}"
    );

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scan = sqlx::query_as::<_, RedteamScan>("select * from redteam_scans where id = $1")
        .bind(scan_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let runs: i64 = sqlx::query_scalar("select count(*) from runs where suite_id = $1")
        .bind(scan.suite_id.unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(scan.status, "succeeded");
    assert_eq!(runs, 1, "the losing attempt must not leave a second run");
    fixture.drop().await;
}

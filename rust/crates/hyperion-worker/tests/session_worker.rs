//! Online evaluation over a whole conversation: idleness, filters, sampling and truncation.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use std::time::Duration;

use chrono::{DateTime, Utc};
use hyperion_db::models::run::ScoreRecord;
use hyperion_db::repo::{jobs, online_session_evals};
use hyperion_db::testing::seed_org;
use hyperion_worker::schedule;
use serde_json::json;
use support::Fixture;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn scores(fixture: &Fixture) -> Vec<ScoreRecord> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let rows = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    rows
}

/// Moves a trace's server arrival time, which is what makes a session due.
async fn set_arrival(fixture: &Fixture, trace_id: &str, minutes_ago: i64) {
    fixture
        .sql(&format!(
            "update traces set created_at = now() - interval '{minutes_ago} minutes' where trace_id = '{trace_id}'"
        ))
        .await;
}

async fn arrival(fixture: &Fixture, trace_id: &str) -> DateTime<Utc> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let at = sqlx::query_scalar("select created_at from traces where trace_id = $1")
        .bind(trace_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    at
}

async fn state(fixture: &Fixture, evaluator_id: Uuid, session_id: &str) -> (String, DateTime<Utc>) {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let row = sqlx::query_as(
        "select outcome, through_created_at from online_session_evals
         where online_evaluator_id = $1 and session_id = $2",
    )
    .bind(evaluator_id)
    .bind(session_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    row
}

async fn state_opt(
    fixture: &Fixture,
    evaluator_id: Uuid,
    session_id: &str,
) -> Option<(String, DateTime<Utc>)> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let row = sqlx::query_as(
        "select outcome, through_created_at from online_session_evals
         where online_evaluator_id = $1 and session_id = $2",
    )
    .bind(evaluator_id)
    .bind(session_id)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    row
}

async fn judge_response(server: &MockServer, status: u16) {
    let template = ResponseTemplate::new(status).set_delay(Duration::from_millis(200));
    let template = if status == 200 {
        template.set_body_json(json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"fine\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        }))
    } else {
        template
    };
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(template)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_session_evaluator_scores_the_conversation_once() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("a1", "s-1", "hello", "Sorry, no.", 20, None)
        .await;
    fixture
        .session_trace("a2", "s-1", "please", "Refund approved.", 10, None)
        .await;
    let evaluator = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "starts_with", "value": "Refund"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    // A trace-scoped evaluator reads a single trace and must not score a session job.
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "refund"}),
            1.0,
            serde_json::json!({}),
            "trace",
            30,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-1"}),
            Some("online_eval:session:s-1"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    fixture.process(&job).await.unwrap();

    let rows = scores(&fixture).await;
    assert_eq!(rows.len(), 1, "one session score, even after a retry");
    let score = &rows[0];
    assert_eq!(score.session_id.as_deref(), Some("s-1"));
    assert_eq!(score.trace_id, None);
    assert_eq!(score.online_evaluator_id, Some(evaluator));
    assert_eq!(score.metric, "starts_with");
    assert!(score.is_passed, "the rule reads the last assistant message");
    fixture.drop().await;
}

#[tokio::test]
async fn a_session_waits_for_its_idle_window_and_respects_filter_and_sample() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("b1", "s-recent", "hello", "Refund approved.", 2, None)
        .await;
    fixture
        .session_trace(
            "b2",
            "s-filtered",
            "hello",
            "Refund approved.",
            20,
            Some("agent"),
        )
        .await;
    fixture
        .session_trace("b3", "s-never", "hello", "Refund approved.", 20, None)
        .await;
    fixture
        .session_trace(
            "b4",
            "s-match",
            "hello",
            "Refund approved.",
            20,
            Some("another-agent"),
        )
        .await;
    let matching = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "Refund"}),
            1.0,
            serde_json::json!({"targetKey": "another-agent"}),
            "session",
            5,
        )
        .await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "Refund"}),
            0.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;

    for session in ["s-recent", "s-filtered", "s-never", "s-match"] {
        fixture
            .enqueue(
                "online_eval",
                serde_json::json!({"sessionId": session}),
                Some(&format!("online_eval:session:{session}")),
            )
            .await;
    }
    for _ in 0..4 {
        let job = fixture.claim().await;
        fixture.process(&job).await.unwrap();
    }

    let rows = scores(&fixture).await;
    assert_eq!(
        rows.len(),
        1,
        "a recent session, another target, and a zero sample score nothing"
    );
    assert_eq!(rows[0].session_id.as_deref(), Some("s-match"));
    assert_eq!(rows[0].online_evaluator_id, Some(matching));
    fixture.drop().await;
}

#[tokio::test]
async fn a_long_session_is_scored_on_its_most_recent_part_and_says_it_was_truncated() {
    let fixture = Fixture::new().await;
    for index in 0..201 {
        let output = if index == 200 {
            "Refund approved.".to_owned()
        } else {
            format!("turn {index}")
        };
        fixture
            .session_trace(
                &format!("c{index:03}"),
                "s-long",
                &format!("question {index}"),
                &output,
                30,
                None,
            )
            .await;
    }
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "Refund"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-long"}),
            Some("online_eval:session:s-long"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let rows = scores(&fixture).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].is_passed);
    let reason = rows[0].reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains("truncated"),
        "a shortened conversation says so: {reason}"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn the_scheduler_queues_one_deduplicated_job_per_due_session() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("d1", "s-due", "hello", "Refund approved.", 10, None)
        .await;
    fixture
        .session_trace("d2", "s-recent", "hello", "Refund approved.", 1, None)
        .await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "refund"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;

    assert_eq!(
        schedule::enqueue_due_sessions(fixture.db(), 100)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        schedule::enqueue_due_sessions(fixture.db(), 100)
            .await
            .unwrap(),
        0,
        "a deduplicated job is not counted as queued"
    );
    let jobs = fixture.jobs_of_kind("online_eval").await;
    assert_eq!(jobs.len(), 1, "the due session has one queued job");
    assert_eq!(jobs[0].payload["sessionId"], "s-due");
    assert_eq!(
        jobs[0].dedupe_key.as_deref(),
        Some(format!("online_eval:session:{}:s-due", fixture.project).as_str())
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_trace_arriving_mid_scoring_is_due_again_and_rescored() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    judge_response(&server, 200).await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .session_trace("m1", "s-mid", "hello", "first answer", 20, None)
        .await;
    set_arrival(&fixture, "m1", 20).await;
    let evaluator_id = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "helpful"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-mid"}),
            Some("online_eval:session:s-mid"),
        )
        .await;
    let job = fixture.claim().await;

    let process = fixture.process(&job);
    let insert = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fixture
            .session_trace("m2", "s-mid", "more", "second answer", 10, None)
            .await;
        set_arrival(&fixture, "m2", 10).await;
    };
    let (result, ()) = tokio::join!(process, insert);
    result.unwrap();

    let (outcome, through) = state(&fixture, evaluator_id, "s-mid").await;
    assert_eq!(outcome, "scored");
    assert_eq!(
        through,
        arrival(&fixture, "m1").await,
        "the first attempt recorded only what it read"
    );
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let due = online_session_evals::due_sessions(&mut tx, fixture.org, fixture.project, 100)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        due,
        vec!["s-mid".to_owned()],
        "the trace that arrived during the judge call is due next tick"
    );

    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-mid"}),
            Some("online_eval:session:s-mid:2"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    let (outcome, through) = state(&fixture, evaluator_id, "s-mid").await;
    assert_eq!(outcome, "scored");
    assert_eq!(through, arrival(&fixture, "m2").await);
    assert_eq!(scores(&fixture).await.len(), 1, "one score, replaced");
    fixture.drop().await;
}

#[tokio::test]
async fn a_terminal_judge_failure_is_recorded_and_wait_for_a_new_trace() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    judge_response(&server, 400).await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .session_trace("f1", "s-fail", "hello", "answer", 20, None)
        .await;
    set_arrival(&fixture, "f1", 20).await;
    let evaluator_id = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "helpful"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-fail"}),
            Some("online_eval:session:s-fail"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let (outcome, through) = state(&fixture, evaluator_id, "s-fail").await;
    assert_eq!(outcome, "failed");
    assert_eq!(through, arrival(&fixture, "f1").await);
    assert!(scores(&fixture).await.is_empty());
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    assert!(
        online_session_evals::due_sessions(&mut tx, fixture.org, fixture.project, 100)
            .await
            .unwrap()
            .is_empty(),
        "a terminal failure is not retried every tick"
    );
    tx.commit().await.unwrap();

    fixture
        .session_trace("f2", "s-fail", "again", "answer", 10, None)
        .await;
    set_arrival(&fixture, "f2", 10).await;
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, fixture.org, fixture.project, 100)
            .await
            .unwrap(),
        vec!["s-fail".to_owned()],
        "a newer arrival makes it eligible again"
    );
    tx.commit().await.unwrap();
    fixture.drop().await;
}

#[tokio::test]
async fn the_scheduler_skips_filtered_and_sampled_out_sessions_and_caps_a_tick() {
    let fixture = Fixture::new().await;
    for (trace_id, session, minutes) in [("c1", "s-1", 30), ("c2", "s-2", 20), ("c3", "s-3", 10)] {
        fixture
            .session_trace(trace_id, session, "hello", "answer", minutes, Some("agent"))
            .await;
        set_arrival(&fixture, trace_id, minutes).await;
    }
    fixture
        .session_trace("c4", "s-other", "hello", "answer", 20, Some("other"))
        .await;
    set_arrival(&fixture, "c4", 20).await;
    fixture
        .session_trace("c5", "s-sampled", "hello", "answer", 20, Some("sampled"))
        .await;
    set_arrival(&fixture, "c5", 20).await;
    let evaluator = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "answer"}),
            1.0,
            serde_json::json!({"targetKey": "agent"}),
            "session",
            5,
        )
        .await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "answer"}),
            0.0,
            serde_json::json!({"targetKey": "sampled"}),
            "session",
            5,
        )
        .await;

    assert_eq!(
        schedule::enqueue_due_sessions(fixture.db(), 2)
            .await
            .unwrap(),
        2
    );
    let jobs = fixture.jobs_of_kind("online_eval").await;
    let queued: Vec<&str> = jobs
        .iter()
        .filter_map(|job| job.payload["sessionId"].as_str())
        .collect();
    assert_eq!(
        queued,
        vec!["s-1", "s-2"],
        "oldest due first, capped at two"
    );
    assert!(
        !queued.contains(&"s-other") && !queued.contains(&"s-sampled"),
        "the filter and the sample are applied before queueing"
    );

    // Handled sessions leave the backlog; the next tick drains the third.
    for (session, trace_id) in [("s-1", "c1"), ("s-2", "c2")] {
        let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
        online_session_evals::record(
            &mut tx,
            &online_session_evals::NewSessionEval {
                org_id: fixture.org,
                project_id: fixture.project,
                online_evaluator_id: evaluator,
                session_id: session,
                through_created_at: arrival(&fixture, trace_id).await,
                through_trace_count: 1,
                outcome: "scored",
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(
        schedule::enqueue_due_sessions(fixture.db(), 2)
            .await
            .unwrap(),
        1
    );
    let jobs = fixture.jobs_of_kind("online_eval").await;
    assert!(
        jobs.iter().any(|job| job.payload["sessionId"] == "s-3"),
        "the backlog drains oldest first across ticks"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn one_broken_project_does_not_block_another_projects_sessions() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("ok1", "s-ok", "hello", "answer", 20, None)
        .await;
    set_arrival(&fixture, "ok1", 20).await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "answer"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;

    let (broken_org, broken_project) = seed_org(fixture.db(), "broken").await;
    let mut tx = fixture.db().tenant(broken_org).await.unwrap();
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, session_id, external_user_id, name, input, output,
            started_at, created_at)
         values ($1, $2, $3, 'bad', 's-bad', 'user', 'trace', 'hi', 'answer',
                 now() - interval '20 minutes', now() - interval '20 minutes')",
    )
    .bind(Uuid::now_v7())
    .bind(broken_org)
    .bind(broken_project)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "insert into online_evaluators
           (id, org_id, project_id, name, assertion, sample_rate, filter, scope, session_idle_minutes)
         values ($1, $2, $3, 'bad', $4, 1.0, '{\"tags\":\"not-an-array\"}', 'session', 5)",
    )
    .bind(Uuid::now_v7())
    .bind(broken_org)
    .bind(broken_project)
    .bind(json!({"type": "contains", "value": "answer"}))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let queued = schedule::enqueue_due_sessions(fixture.db(), 100)
        .await
        .unwrap();
    assert!(queued >= 1);
    let jobs = fixture.jobs_of_kind("online_eval").await;
    assert!(
        jobs.iter().any(|job| job.payload["sessionId"] == "s-ok"),
        "the healthy project still queues"
    );
    let mut tx = fixture.db().tenant(broken_org).await.unwrap();
    let broken_jobs: i64 = sqlx::query_scalar(
        "select count(*)::bigint from jobs where org_id = $1 and kind = 'online_eval'",
    )
    .bind(broken_org)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(broken_jobs, 0);
    fixture.drop().await;
}

#[tokio::test]
async fn a_conversation_metric_gets_the_session_as_conversation() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"remembers\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .session_trace(
            "k1",
            "s-know",
            "My name is Budi.",
            "Nice to meet you.",
            20,
            None,
        )
        .await;
    fixture
        .session_trace(
            "k2",
            "s-know",
            "What is my name?",
            "You are Budi.",
            10,
            None,
        )
        .await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "knowledge_retention"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-know"}),
            Some("online_eval:session:s-know"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8_lossy(&requests[0].body);
    assert!(body.contains("<conversation>"), "{body}");
    assert!(body.contains("My name is Budi."), "{body}");
    assert!(body.contains("What is my name?"), "{body}");
    assert!(body.contains("You are Budi."), "{body}");
    let rows = scores(&fixture).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].metric, "knowledge_retention");
    assert!(rows[0].is_passed);
    fixture.drop().await;
}

async fn judge_status_case(
    status: u16,
) -> (
    Fixture,
    Result<(), hyperion_worker::JobError>,
    Option<(String, DateTime<Utc>)>,
) {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    judge_response(&server, status).await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .session_trace("status", "s-status", "hello", "answer", 20, None)
        .await;
    set_arrival(&fixture, "status", 20).await;
    let evaluator_id = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "helpful"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-status"}),
            Some("online_eval:session:s-status"),
        )
        .await;
    let job = fixture.claim().await;
    let result = fixture.process(&job).await;
    let mark = state_opt(&fixture, evaluator_id, "s-status").await;
    (fixture, result, mark)
}

#[tokio::test]
async fn a_429_judge_is_retryable_and_writes_no_mark() {
    let (fixture, result, mark) = judge_status_case(429).await;
    let error = result.expect_err("a rate limit retries");
    assert!(error.retryable);
    assert!(mark.is_none());
    fixture.drop().await;
}

#[tokio::test]
async fn a_408_judge_is_retryable_and_writes_no_mark() {
    let (fixture, result, mark) = judge_status_case(408).await;
    let error = result.expect_err("a request timeout retries");
    assert!(error.retryable);
    assert!(mark.is_none());
    fixture.drop().await;
}

#[tokio::test]
async fn a_5xx_judge_is_retryable_and_writes_no_mark() {
    let (fixture, result, mark) = judge_status_case(500).await;
    let error = result.expect_err("a server error retries");
    assert!(error.retryable);
    assert!(mark.is_none());
    fixture.drop().await;
}

#[tokio::test]
async fn a_400_judge_is_terminal_and_marks_failed() {
    let (fixture, result, mark) = judge_status_case(400).await;
    result.expect("a bad request is recorded, not retried");
    let (outcome, _) = mark.expect("the terminal failure is marked");
    assert_eq!(outcome, "failed");
    fixture.drop().await;
}

#[tokio::test]
async fn a_401_judge_rescores_after_its_judge_is_updated() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    judge_response(&server, 401).await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge_id = fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    fixture
        .session_trace("a1", "s-auth", "hello", "answer", 20, None)
        .await;
    set_arrival(&fixture, "a1", 20).await;
    let evaluator_id = fixture
        .scoped_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "helpful"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-auth"}),
            Some("online_eval:session:s-auth"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    let (outcome, _) = state(&fixture, evaluator_id, "s-auth").await;
    assert_eq!(outcome, "failed");

    fixture
        .sql(&format!(
            "update judges set name = 'fixed' where id = '{judge_id}'"
        ))
        .await;
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, fixture.org, fixture.project, 100)
            .await
            .unwrap(),
        vec!["s-auth".to_owned()]
    );
    tx.commit().await.unwrap();

    server.reset().await;
    judge_response(&server, 200).await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-auth"}),
            Some("online_eval:session:s-auth:fixed"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    let (outcome, _) = state(&fixture, evaluator_id, "s-auth").await;
    assert_eq!(outcome, "scored");
    assert_eq!(scores(&fixture).await.len(), 1);
    fixture.drop().await;
}

#[tokio::test]
async fn a_code_scorer_that_cannot_build_marks_failed_and_waits() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("h1", "s-http", "hello", "answer", 20, None)
        .await;
    set_arrival(&fixture, "h1", 20).await;
    let evaluator_id = fixture
        .scoped_evaluator(
            serde_json::json!({
                "type": "http",
                "url": "https://example.com/score",
                "headers": {"authorization": "Bearer {{ secrets.MISSING }}"}
            }),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"sessionId": "s-http"}),
            Some("online_eval:session:s-http"),
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let (outcome, _) = state(&fixture, evaluator_id, "s-http").await;
    assert_eq!(outcome, "failed");
    assert!(scores(&fixture).await.is_empty());
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    assert!(
        online_session_evals::due_sessions(&mut tx, fixture.org, fixture.project, 100)
            .await
            .unwrap()
            .is_empty(),
        "a scorer config failure is not retried every minute"
    );
    tx.commit().await.unwrap();
    fixture.drop().await;
}

#[tokio::test]
async fn one_unqueueable_session_does_not_roll_back_the_project_batch() {
    let fixture = Fixture::new().await;
    fixture
        .session_trace("blocked", "s-blocked", "hello", "answer", 20, None)
        .await;
    fixture
        .session_trace("good", "s-good", "hello", "answer", 10, None)
        .await;
    fixture
        .scoped_evaluator(
            serde_json::json!({"type": "contains", "value": "answer"}),
            1.0,
            serde_json::json!({}),
            "session",
            5,
        )
        .await;

    // The dedupe index is global, not per org. An active job in another org with this session's
    // key makes this project's enqueue fail without an active row to return.
    let (other_org, other_project) = seed_org(fixture.db(), "other").await;
    let mut tx = fixture.db().tenant(other_org).await.unwrap();
    let blocked_key = format!("online_eval:session:{}:s-blocked", fixture.project);
    jobs::enqueue(
        &mut tx,
        &jobs::NewJob {
            org_id: other_org,
            project_id: Some(other_project),
            kind: "online_eval",
            payload: &json!({"sessionId": "s-blocked"}),
            dedupe_key: Some(&blocked_key),
            run_after: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let queued = schedule::enqueue_due_sessions(fixture.db(), 100)
        .await
        .unwrap();
    assert_eq!(
        queued, 1,
        "only the session whose job row was inserted counts"
    );
    let jobs = fixture.jobs_of_kind("online_eval").await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].payload["sessionId"], "s-good");
    fixture.drop().await;
}

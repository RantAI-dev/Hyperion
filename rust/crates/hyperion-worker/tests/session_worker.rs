//! Online evaluation over a whole conversation: idleness, filters, sampling and truncation.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use hyperion_db::models::run::ScoreRecord;
use hyperion_worker::schedule;
use support::Fixture;

async fn scores(fixture: &Fixture) -> Vec<ScoreRecord> {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let rows = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    rows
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

    schedule::enqueue_due_sessions(fixture.db()).await.unwrap();
    schedule::enqueue_due_sessions(fixture.db()).await.unwrap();
    let jobs = fixture.jobs_of_kind("online_eval").await;
    assert_eq!(jobs.len(), 1, "the due session has one queued job");
    assert_eq!(jobs[0].payload["sessionId"], "s-due");
    assert_eq!(
        jobs[0].dedupe_key.as_deref(),
        Some(format!("online_eval:session:{}:s-due", fixture.project).as_str())
    );
    fixture.drop().await;
}

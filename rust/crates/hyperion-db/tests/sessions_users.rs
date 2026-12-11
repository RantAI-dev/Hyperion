//! Session scores and the end-user aggregate: one score per evaluator and session, replaced when
//! the conversation grows, and users grouped by external id inside a window.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

use chrono::{DateTime, TimeDelta, Utc};
use hyperion_core::ScoreSource;
use hyperion_db::Tx;
use hyperion_db::repo::{end_users, online_session_evals, scores, traces};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

async fn tx(test: &TestDb, org: Uuid) -> Tx {
    test.db.tenant(org).await.unwrap()
}

struct TraceRow<'a> {
    trace_id: &'a str,
    user: Option<&'a str>,
    session: Option<&'a str>,
    minutes_ago: i64,
    status: &'a str,
    cost: Option<i64>,
    tokens_in: i64,
    tokens_out: i64,
}

#[allow(clippy::too_many_arguments, reason = "one row of the fixture")]
async fn insert_trace(tx: &mut Tx, org: Uuid, project: Uuid, row: &TraceRow<'_>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, session_id, external_user_id, name, status,
            input, output, cost_micro_usd, tokens_input, tokens_output, started_at)
         values ($1, $2, $3, $4, $5, $6, 'trace', $7, 'question', 'answer', $8, $9, $10,
                 now() - make_interval(mins => $11::int))",
    )
    .bind(id)
    .bind(org)
    .bind(project)
    .bind(row.trace_id)
    .bind(row.session)
    .bind(row.user)
    .bind(row.status)
    .bind(row.cost)
    .bind(row.tokens_in)
    .bind(row.tokens_out)
    .bind(row.minutes_ago)
    .execute(&mut **tx)
    .await
    .unwrap();
    id
}

/// Moves a trace's server arrival time, which is what session scheduling measures.
async fn set_arrival(tx: &mut Tx, trace_id: &str, minutes_ago: i64) {
    sqlx::query(
        "update traces set created_at = now() - make_interval(mins => $2::int)
         where trace_id = $1",
    )
    .bind(trace_id)
    .bind(minutes_ago)
    .execute(&mut **tx)
    .await
    .unwrap();
}

async fn arrival(tx: &mut Tx, trace_id: &str) -> DateTime<Utc> {
    sqlx::query_scalar("select created_at from traces where trace_id = $1")
        .bind(trace_id)
        .fetch_one(&mut **tx)
        .await
        .unwrap()
}

/// Writes the state row the worker would write after handling `through`.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per state field a test wants to set"
)]
async fn mark(
    tx: &mut Tx,
    org: Uuid,
    project: Uuid,
    evaluator_id: Uuid,
    session_id: &str,
    through: DateTime<Utc>,
    trace_count: i32,
    outcome: &str,
) {
    online_session_evals::record(
        tx,
        &online_session_evals::NewSessionEval {
            org_id: org,
            project_id: project,
            online_evaluator_id: evaluator_id,
            session_id,
            through_created_at: through,
            through_trace_count: trace_count,
            outcome,
        },
    )
    .await
    .unwrap();
}

struct FailedFixture {
    evaluator: Uuid,
    judge: Uuid,
}

/// A session marked terminally failed, with a judge attached so judge/secret updates can be tested.
async fn failed_fixture(
    tx: &mut Tx,
    org: Uuid,
    project: Uuid,
    session: &str,
    trace_id: &str,
) -> FailedFixture {
    insert_trace(
        tx,
        org,
        project,
        &TraceRow {
            trace_id,
            user: Some("user-a"),
            session: Some(session),
            minutes_ago: 20,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    set_arrival(tx, trace_id, 20).await;
    let evaluator_id = evaluator(tx, org, project, "session", 5).await;
    let judge_id = Uuid::now_v7();
    sqlx::query(
        "insert into judges (id, org_id, project_id, key, name, provider, model)
         values ($1, $2, $3, 'j', 'J', 'openai', 'gpt-4o-mini')",
    )
    .bind(judge_id)
    .bind(org)
    .bind(project)
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query("update online_evaluators set judge_id = $2 where id = $1")
        .bind(evaluator_id)
        .bind(judge_id)
        .execute(&mut **tx)
        .await
        .unwrap();
    let at = arrival(tx, trace_id).await;
    mark(tx, org, project, evaluator_id, session, at, 1, "failed").await;
    FailedFixture {
        evaluator: evaluator_id,
        judge: judge_id,
    }
}

async fn update_evaluator_name(tx: &mut Tx, evaluator_id: Uuid) {
    sqlx::query("update online_evaluators set name = 'renamed' where id = $1")
        .bind(evaluator_id)
        .execute(&mut **tx)
        .await
        .unwrap();
}

async fn evaluator(tx: &mut Tx, org: Uuid, project: Uuid, scope: &str, idle: i32) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into online_evaluators
           (id, org_id, project_id, name, assertion, sample_rate, filter, scope, session_idle_minutes)
         values ($1, $2, $3, 'evaluator', $4, 1.0, '{}', $5, $6)",
    )
    .bind(id)
    .bind(org)
    .bind(project)
    .bind(json!({"type": "contains", "value": "answer"}))
    .bind(scope)
    .bind(idle)
    .execute(&mut **tx)
    .await
    .unwrap();
    id
}

async fn session_score(
    tx: &mut Tx,
    org: Uuid,
    project: Uuid,
    evaluator_id: Uuid,
    session_id: &str,
    value: f64,
    passed: bool,
) {
    let new = scores::NewScore {
        org_id: org,
        project_id: project,
        run_id: None,
        trial_id: None,
        trace_id: None,
        session_id: Some(session_id),
        span_id: None,
        metric: "contains",
        value,
        is_passed: passed,
        source: ScoreSource::Rule,
        reason: None,
        judge_id: None,
        user_id: None,
        online_evaluator_id: Some(evaluator_id),
        cost_micro_usd: Some(0),
        assertion: None,
    };
    let score = scores::upsert_session(tx, &new).await.unwrap();
    assert_eq!(score.session_id.as_deref(), Some(session_id));
    assert_eq!(score.trace_id, None);
}

#[tokio::test]
async fn a_session_score_is_replaced_and_counts_for_an_slo() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    for (trace_id, minutes) in [("a", 20), ("b", 10)] {
        insert_trace(
            &mut tx,
            org,
            project,
            &TraceRow {
                trace_id,
                user: Some("user-a"),
                session: Some("s-1"),
                minutes_ago: minutes,
                status: "ok",
                cost: Some(10),
                tokens_in: 1,
                tokens_out: 1,
            },
        )
        .await;
    }
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    session_score(&mut tx, org, project, evaluator_id, "s-1", 1.0, true).await;
    // The first verdict is older than a one-hour SLO window; a rescore must become a new verdict
    // in the window, not keep the old `created_at`.
    sqlx::query(
        "update scores set created_at = now() - interval '2 hours' where session_id = 's-1'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let before = traces::indicator(&mut tx, org, project, None, 60, "online_pass_rate")
        .await
        .unwrap();
    assert_eq!(before.value, None, "the old verdict is outside the window");

    session_score(&mut tx, org, project, evaluator_id, "s-1", 0.0, false).await;
    // One row, replaced in place: the unique index makes the second insert an update.
    let count: i64 =
        sqlx::query_scalar("select count(*)::bigint from scores where session_id = 's-1'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(count, 1);
    let stored: (f64, bool) =
        sqlx::query_as("select value, is_passed from scores where session_id = 's-1'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(stored, (0.0, false));
    let created: DateTime<Utc> =
        sqlx::query_scalar("select created_at from scores where session_id = 's-1'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert!(
        Utc::now() - created < TimeDelta::try_minutes(1).unwrap(),
        "a rescore is a new verdict at the time it was made"
    );

    let indicator = traces::indicator(&mut tx, org, project, None, 60, "online_pass_rate")
        .await
        .unwrap();
    assert_eq!(
        indicator.value,
        Some(0.0),
        "the rescored session score is counted in the SLO window"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_session_is_due_by_arrival_time_and_again_after_a_newer_arrival() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "old",
            user: Some("user-a"),
            session: Some("s-1"),
            minutes_ago: 10,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    set_arrival(&mut tx, "old", 10).await;
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-1".to_owned()]
    );

    let old_arrival = arrival(&mut tx, "old").await;
    mark(
        &mut tx,
        org,
        project,
        evaluator_id,
        "s-1",
        old_arrival,
        1,
        "scored",
    )
    .await;
    assert!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap()
            .is_empty(),
        "a handled session is not due again without a newer arrival"
    );

    // A late trace: its client start time is older than the conversation already scored, but it
    // arrived after the watermark, so it must still trigger a rescore.
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "late",
            user: Some("user-a"),
            session: Some("s-1"),
            minutes_ago: 30,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    set_arrival(&mut tx, "late", 6).await;
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-1".to_owned()],
        "an old started_at does not hide a newer arrival"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn session_scheduling_honours_filter_sample_cap_and_horizon() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    for (trace_id, session, minutes, target) in [
        ("old", "s-old", 30, Some("agent")),
        ("mid", "s-mid", 20, Some("agent")),
        ("new", "s-new", 10, Some("agent")),
        ("other", "s-other", 10, Some("another-agent")),
        ("ancient", "s-ancient", 1446, Some("agent")),
    ] {
        insert_trace(
            &mut tx,
            org,
            project,
            &TraceRow {
                trace_id,
                user: Some("user-a"),
                session: Some(session),
                minutes_ago: minutes,
                status: "ok",
                cost: None,
                tokens_in: 0,
                tokens_out: 0,
            },
        )
        .await;
        set_arrival(&mut tx, trace_id, minutes).await;
        if let Some(target) = target {
            sqlx::query("update traces set target_key = $2 where trace_id = $1")
                .bind(trace_id)
                .bind(target)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    sqlx::query("update online_evaluators set filter = $2 where id = $1")
        .bind(evaluator_id)
        .bind(json!({"targetKey": "agent"}))
        .execute(&mut *tx)
        .await
        .unwrap();

    // Oldest due first, and the cap is the limit, so a backlog drains in order.
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 2)
            .await
            .unwrap(),
        vec!["s-old".to_owned(), "s-mid".to_owned()]
    );
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-old".to_owned(), "s-mid".to_owned(), "s-new".to_owned()],
        "another target and a session outside the idle-window-plus-one-day horizon are skipped"
    );

    // Sampling is per session and stable: zero never queues a scoreable session.
    sqlx::query("update online_evaluators set sample_rate = 0 where id = $1")
        .bind(evaluator_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap()
            .is_empty()
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_skipped_session_is_due_when_sample_or_filter_accepts_it_again() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    for (trace_id, session, target) in [
        ("sampled", "s-sampled", "agent"),
        ("filtered", "s-filtered", "agent"),
    ] {
        insert_trace(
            &mut tx,
            org,
            project,
            &TraceRow {
                trace_id,
                user: Some("user-a"),
                session: Some(session),
                minutes_ago: 20,
                status: "ok",
                cost: None,
                tokens_in: 0,
                tokens_out: 0,
            },
        )
        .await;
        set_arrival(&mut tx, trace_id, 20).await;
        sqlx::query("update traces set target_key = $2 where trace_id = $1")
            .bind(trace_id)
            .bind(target)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let sampled = evaluator(&mut tx, org, project, "session", 5).await;
    let filtered = evaluator(&mut tx, org, project, "session", 5).await;
    sqlx::query("update online_evaluators set sample_rate = 0 where id = $1")
        .bind(sampled)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("update online_evaluators set filter = $2 where id = $1")
        .bind(filtered)
        .bind(json!({"targetKey": "another-agent"}))
        .execute(&mut *tx)
        .await
        .unwrap();
    let sampled_arrival = arrival(&mut tx, "sampled").await;
    let filtered_arrival = arrival(&mut tx, "filtered").await;
    mark(
        &mut tx,
        org,
        project,
        sampled,
        "s-sampled",
        sampled_arrival,
        1,
        "skipped",
    )
    .await;
    mark(
        &mut tx,
        org,
        project,
        filtered,
        "s-filtered",
        filtered_arrival,
        1,
        "skipped",
    )
    .await;
    assert!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap()
            .is_empty(),
        "neither the sample nor the filter accepts them yet"
    );

    sqlx::query("update online_evaluators set sample_rate = 1.0 where id = $1")
        .bind(sampled)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("update online_evaluators set filter = '{}' where id = $1")
        .bind(filtered)
        .execute(&mut *tx)
        .await
        .unwrap();
    let due = online_session_evals::due_sessions(&mut tx, org, project, 100)
        .await
        .unwrap();
    assert_eq!(due.len(), 2);
    assert!(due.contains(&"s-sampled".to_owned()));
    assert!(due.contains(&"s-filtered".to_owned()));
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_failed_session_is_due_after_its_evaluator_changes() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut first = tx(&test, org).await;
    let evidence = failed_fixture(&mut first, org, project, "s-eval", "t-eval").await;
    first.commit().await.unwrap();
    let mut tx = tx(&test, org).await;
    update_evaluator_name(&mut tx, evidence.evaluator).await;
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-eval".to_owned()],
        "the evaluator update makes a failed session due"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_failed_session_is_due_after_its_judge_changes() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut first = tx(&test, org).await;
    let evidence = failed_fixture(&mut first, org, project, "s-judge", "t-judge").await;
    first.commit().await.unwrap();
    let mut tx = tx(&test, org).await;
    sqlx::query("update judges set name = 'updated' where id = $1")
        .bind(evidence.judge)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-judge".to_owned()],
        "the judge update makes a failed session due"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_failed_session_is_due_after_a_secret_changes() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut first = tx(&test, org).await;
    let _evidence = failed_fixture(&mut first, org, project, "s-secret", "t-secret").await;
    first.commit().await.unwrap();
    let mut tx = tx(&test, org).await;
    sqlx::query(
        "insert into secrets (id, org_id, project_id, name, ciphertext)
         values ($1, $2, $3, 'JUDGE_KEY', decode('00', 'hex'))",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(project)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-secret".to_owned()],
        "a project secret update makes a failed session due"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_late_commit_with_an_older_arrival_is_due_by_trace_count() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "first",
            user: Some("user-a"),
            session: Some("s-late"),
            minutes_ago: 20,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    set_arrival(&mut tx, "first", 20).await;
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    let first = arrival(&mut tx, "first").await;
    mark(
        &mut tx,
        org,
        project,
        evaluator_id,
        "s-late",
        first,
        1,
        "scored",
    )
    .await;
    assert!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap()
            .is_empty()
    );

    // The ingest transaction started before the worker's read but committed after it. Its
    // created_at is older than the watermark, so only the trace count can reveal it.
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "late",
            user: Some("user-a"),
            session: Some("s-late"),
            minutes_ago: 30,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    set_arrival(&mut tx, "late", 30).await;
    assert_eq!(
        online_session_evals::due_sessions(&mut tx, org, project, 100)
            .await
            .unwrap(),
        vec!["s-late".to_owned()],
        "a higher trace count makes the session due even with an older arrival"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn the_session_sample_is_roughly_uniform() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    let share = sqlx::query_scalar::<_, f64>(
        "select avg(case when hyperion_session_sample($1, 's-' || g, 0.1) then 1.0 else 0.0 end)::float8
         from generate_series(1, 10000) g",
    )
    .bind(evaluator_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(
        (0.08..0.12).contains(&share),
        "about 10% of sessions sample at 0.1, got {share}"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_users_cursor_freezes_the_resolved_window() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "recent",
            user: Some("user-recent"),
            session: Some("s-recent"),
            minutes_ago: 30,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    let now = Utc::now();
    // A default-window query: no explicit from/to, so the fingerprint hashes their absence.
    let filters = end_users::UserFilters {
        from: now - TimeDelta::try_days(30).unwrap(),
        to: now,
        from_param: None,
        to_param: None,
        prefix: None,
        target_key: None,
        sort: end_users::UserSort::LastSeen,
    };
    // A cursor from an older page whose resolved window ends an hour ago; the recent trace is
    // outside it, but it is inside a freshly resolved thirty-day window.
    let cursor = end_users::UserCursor {
        sort: end_users::UserSort::LastSeen,
        value: "9999999999".to_owned(),
        external_user_id: String::new(),
        fingerprint: end_users::query_fingerprint(&filters),
        from: now - TimeDelta::try_hours(2).unwrap(),
        to: now - TimeDelta::try_hours(1).unwrap(),
    };
    let (rows, _) = end_users::list(&mut tx, org, project, &filters, 10, Some(&cursor.encode()))
        .await
        .unwrap();
    assert!(
        rows.is_empty(),
        "page two uses the cursor's frozen window, not a new default"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_users_cursor_must_be_numeric_and_belong_to_the_same_query() {
    let filters = end_users::UserFilters {
        from: "2026-11-11T08:30:00.000Z".parse().unwrap(),
        to: "2026-12-11T08:30:00.000Z".parse().unwrap(),
        from_param: Some("2026-11-11T08:30:00.000Z".parse().unwrap()),
        to_param: Some("2026-12-11T08:30:00.000Z".parse().unwrap()),
        prefix: Some("user-a"),
        target_key: None,
        sort: end_users::UserSort::LastSeen,
    };
    let code = |value: &str, sort: end_users::UserSort, external: &str| end_users::UserCursor {
        sort,
        value: value.to_owned(),
        external_user_id: external.to_owned(),
        fingerprint: end_users::query_fingerprint(&filters),
        from: filters.from,
        to: filters.to,
    };
    let valid = code("1765000000.000000", end_users::UserSort::LastSeen, "user-a");
    assert!(
        end_users::UserCursor::decode(
            &valid.encode(),
            end_users::UserSort::LastSeen,
            &end_users::query_fingerprint(&filters)
        )
        .is_ok()
    );

    let forged = code("not-a-number", end_users::UserSort::LastSeen, "user-a");
    assert!(matches!(
        end_users::UserCursor::decode(
            &forged.encode(),
            end_users::UserSort::LastSeen,
            &end_users::query_fingerprint(&filters)
        ),
        Err(hyperion_db::DbError::InvalidCursor)
    ));

    let other_query = end_users::UserFilters {
        prefix: Some("user-b"),
        ..filters
    };
    assert!(matches!(
        end_users::UserCursor::decode(
            &valid.encode(),
            end_users::UserSort::LastSeen,
            &end_users::query_fingerprint(&other_query)
        ),
        Err(hyperion_db::DbError::InvalidCursor)
    ));
}

#[tokio::test]
async fn end_users_aggregate_their_window_and_page_by_the_chosen_sort() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    let first = insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "a1",
            user: Some("user-a"),
            session: Some("s-a"),
            minutes_ago: 20,
            status: "error",
            cost: Some(100),
            tokens_in: 10,
            tokens_out: 20,
        },
    )
    .await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "a2",
            user: Some("user-a"),
            session: Some("s-a"),
            minutes_ago: 10,
            status: "ok",
            cost: None,
            tokens_in: 1,
            tokens_out: 2,
        },
    )
    .await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "b1",
            user: Some("user-b"),
            session: Some("s-b"),
            minutes_ago: 30,
            status: "ok",
            cost: Some(50),
            tokens_in: 3,
            tokens_out: 4,
        },
    )
    .await;
    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "anon",
            user: None,
            session: Some("s-anon"),
            minutes_ago: 5,
            status: "ok",
            cost: Some(999),
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    for (value, comment) in [(1, "good"), (-1, "bad")] {
        sqlx::query(
            "insert into feedback (id, org_id, project_id, trace_id, value, comment)
             values ($1, $2, $3, 'a1', $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(project)
        .bind(value)
        .bind(comment)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    let scored = scores::NewScore {
        org_id: org,
        project_id: project,
        run_id: None,
        trial_id: None,
        trace_id: Some("a1"),
        session_id: None,
        span_id: None,
        metric: "contains",
        value: 1.0,
        is_passed: true,
        source: ScoreSource::Rule,
        reason: None,
        judge_id: None,
        user_id: None,
        online_evaluator_id: None,
        cost_micro_usd: Some(0),
        assertion: None,
    };
    scores::insert(&mut tx, &scored).await.unwrap();
    let session_evaluator = evaluator(&mut tx, org, project, "session", 5).await;
    session_score(&mut tx, org, project, session_evaluator, "s-a", 1.0, true).await;

    let now = Utc::now();
    let filters = end_users::UserFilters {
        from: now - TimeDelta::try_hours(1).unwrap(),
        to: now + TimeDelta::try_minutes(1).unwrap(),
        from_param: Some(now - TimeDelta::try_hours(1).unwrap()),
        to_param: Some(now + TimeDelta::try_minutes(1).unwrap()),
        prefix: None,
        target_key: None,
        sort: end_users::UserSort::LastSeen,
    };
    let (page, next) = end_users::list(&mut tx, org, project, &filters, 1, None)
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].external_user_id, "user-a");
    assert!(next.is_some(), "a second user follows");

    let (second, next) = end_users::list(&mut tx, org, project, &filters, 1, next.as_deref())
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].external_user_id, "user-b");
    assert!(next.is_none());

    let (all, _) = end_users::list(&mut tx, org, project, &filters, 10, None)
        .await
        .unwrap();
    let user_a = all
        .iter()
        .find(|row| row.external_user_id == "user-a")
        .unwrap();
    assert_eq!(user_a.trace_count, 2);
    assert_eq!(user_a.session_count, 1);
    assert_eq!(user_a.error_count, 1);
    assert_eq!(user_a.cost_micro_usd, Some(100));
    assert!(
        user_a.is_cost_partial,
        "a trace with an unknown cost makes the total a lower bound"
    );
    assert_eq!((user_a.tokens_input, user_a.tokens_output), (11, 22));
    assert_eq!((user_a.feedback_positive, user_a.feedback_negative), (1, 1));
    assert_eq!((user_a.score_count, user_a.score_passed), (2, 2));
    assert_eq!(
        all.len(),
        2,
        "a trace without an external user id is not a user"
    );

    let prefixed = end_users::UserFilters {
        prefix: Some("user-a"),
        ..filters
    };
    let (matching, _) = end_users::list(&mut tx, org, project, &prefixed, 10, None)
        .await
        .unwrap();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].external_user_id, "user-a");

    let by_cost = end_users::UserFilters {
        sort: end_users::UserSort::Cost,
        ..filters
    };
    let (by_cost, _) = end_users::list(&mut tx, org, project, &by_cost, 10, None)
        .await
        .unwrap();
    assert_eq!(by_cost[0].external_user_id, "user-a");
    assert_eq!(by_cost[1].external_user_id, "user-b");

    let one = end_users::get(
        &mut tx,
        org,
        project,
        "user-a",
        filters.from,
        filters.to,
        None,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(one.trace_count, 2);
    assert!(
        end_users::get(
            &mut tx,
            org,
            project,
            "nobody",
            filters.from,
            filters.to,
            None
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        end_users::exists(&mut tx, org, project, "user-a", None)
            .await
            .unwrap()
    );
    let _ = first;
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_stale_session_attempt_cannot_lower_the_watermark() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    let now = Utc::now();
    let attempt =
        |through: DateTime<Utc>, outcome: &'static str| online_session_evals::NewSessionEval {
            org_id: org,
            project_id: project,
            online_evaluator_id: evaluator_id,
            session_id: "s-1",
            through_created_at: through,
            through_trace_count: 1,
            outcome,
        };
    assert!(
        online_session_evals::record(
            &mut tx,
            &attempt(now - TimeDelta::try_minutes(10).unwrap(), "scored")
        )
        .await
        .unwrap()
    );
    assert!(
        !online_session_evals::record(
            &mut tx,
            &attempt(now - TimeDelta::try_minutes(20).unwrap(), "skipped")
        )
        .await
        .unwrap(),
        "an older attempt is stale and writes nothing"
    );
    assert!(
        online_session_evals::record(
            &mut tx,
            &attempt(now - TimeDelta::try_minutes(5).unwrap(), "failed")
        )
        .await
        .unwrap()
    );
    let (outcome, through): (String, DateTime<Utc>) = sqlx::query_as(
        "select outcome, through_created_at from online_session_evals
         where online_evaluator_id = $1 and session_id = 's-1'",
    )
    .bind(evaluator_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(outcome, "failed");
    assert_eq!(
        through.timestamp_micros(),
        (now - TimeDelta::try_minutes(5).unwrap()).timestamp_micros()
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

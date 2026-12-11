//! Session scores and the end-user aggregate: one score per evaluator and session, replaced when
//! the conversation grows, and users grouped by external id inside a window.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

use chrono::{TimeDelta, Utc};
use hyperion_core::ScoreSource;
use hyperion_db::Tx;
use hyperion_db::repo::{end_users, online_evaluators, scores, traces};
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

    let indicator = traces::indicator(&mut tx, org, project, None, 60, "online_pass_rate")
        .await
        .unwrap();
    assert_eq!(
        indicator.value,
        Some(0.0),
        "the replaced session score is the one counted"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_session_is_due_after_its_idle_window_and_again_after_a_newer_trace() {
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
    let evaluator_id = evaluator(&mut tx, org, project, "session", 5).await;
    assert_eq!(
        online_evaluators::due_sessions(&mut tx, org, project)
            .await
            .unwrap(),
        vec!["s-1".to_owned()]
    );

    // The score was written eight minutes ago, after a trace from ten minutes ago but before the
    // conversation's next turn: inserting `updated_at` directly stands in for time passing.
    sqlx::query(
        "insert into scores
           (id, org_id, project_id, session_id, metric, value, is_passed, source,
            online_evaluator_id, created_at, updated_at)
         values ($1, $2, $3, 's-1', 'contains', 1.0, true, 'rule', $4,
                 now() - interval '8 minutes', now() - interval '8 minutes')",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(project)
    .bind(evaluator_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert!(
        online_evaluators::due_sessions(&mut tx, org, project)
            .await
            .unwrap()
            .is_empty(),
        "a scored session is not due again without new traffic"
    );

    insert_trace(
        &mut tx,
        org,
        project,
        &TraceRow {
            trace_id: "new",
            user: Some("user-a"),
            session: Some("s-1"),
            minutes_ago: 6,
            status: "ok",
            cost: None,
            tokens_in: 0,
            tokens_out: 0,
        },
    )
    .await;
    assert_eq!(
        online_evaluators::due_sessions(&mut tx, org, project)
            .await
            .unwrap(),
        vec!["s-1".to_owned()],
        "a newer trace makes the session due again"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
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
    };
    scores::insert(&mut tx, &scored).await.unwrap();
    let session_evaluator = evaluator(&mut tx, org, project, "session", 5).await;
    session_score(&mut tx, org, project, session_evaluator, "s-a", 1.0, true).await;

    let now = Utc::now();
    let filters = end_users::UserFilters {
        from: now - TimeDelta::try_hours(1).unwrap(),
        to: now + TimeDelta::try_minutes(1).unwrap(),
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

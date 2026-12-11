//! The repositories the worker uses that had no caller before: traces, monitors, webhooks,
//! red-team scans, idempotent trial and score writes, and the job release.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use chrono::Utc;
use hyperion_core::ScoreSource;
use hyperion_db::Tx;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::{
    jobs, judges, monitors, online_evaluators, orgs, projects, redteam, scores, traces, trials,
};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

async fn tx(test: &TestDb, org: Uuid) -> Tx {
    test.db.tenant(org).await.unwrap()
}

async fn insert_trace(
    tx: &mut Tx,
    org: Uuid,
    project: Uuid,
    trace_id: &str,
    status: &str,
    age: &str,
) {
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, name, status, started_at, duration_ms, cost_micro_usd)
         values ($1, $2, $3, $4, 'trace', $5, now() - $6::interval, 100, 5)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(project)
    .bind(trace_id)
    .bind(status)
    .bind(age)
    .execute(&mut **tx)
    .await
    .unwrap();
}

struct RunDeps {
    target: Uuid,
    run: Uuid,
}

async fn run_deps(tx: &mut Tx, org: Uuid, project: Uuid) -> RunDeps {
    let suite = Uuid::now_v7();
    let target = Uuid::now_v7();
    let version = Uuid::now_v7();
    let run = Uuid::now_v7();
    sqlx::query(
        "insert into suites (id, org_id, project_id, level, key, name)
         values ($1, $2, $3, 'org', 's', 's')",
    )
    .bind(suite)
    .bind(org)
    .bind(project)
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "insert into targets (id, org_id, project_id, key, name, kind, config)
         values ($1, $2, $3, 't', 't', 'http', '{}')",
    )
    .bind(target)
    .bind(org)
    .bind(project)
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "insert into target_versions (id, org_id, project_id, target_id, version)
         values ($1, $2, $3, $4, 1)",
    )
    .bind(version)
    .bind(org)
    .bind(project)
    .bind(target)
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "insert into runs
           (id, org_id, project_id, suite_id, target_id, target_version_id, status, trigger,
            resolved_suite)
         values ($1, $2, $3, $4, $5, $6, 'queued', 'manual', '{}')",
    )
    .bind(run)
    .bind(org)
    .bind(project)
    .bind(suite)
    .bind(target)
    .bind(version)
    .execute(&mut **tx)
    .await
    .unwrap();
    RunDeps { target, run }
}

#[tokio::test]
async fn indicators_use_production_traces_inside_the_window_only() {
    let test = TestDb::new().await;
    let (org_a, project_a) = seed_org(&test.db, "a").await;
    let (org_b, project_b) = seed_org(&test.db, "b").await;
    let mut a = tx(&test, org_a).await;
    insert_trace(&mut a, org_a, project_a, "t-ok", "ok", "1 minute").await;
    insert_trace(&mut a, org_a, project_a, "t-bad", "error", "2 minutes").await;
    insert_trace(&mut a, org_a, project_a, "t-old", "error", "2 hours").await;
    let rate = traces::indicator(&mut a, org_a, project_a, None, 60, "error_rate")
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(
        (rate - 0.5).abs() < 1e-9,
        "one of two recent traces errored"
    );
    let p95 = traces::indicator(&mut a, org_a, project_a, None, 60, "latency_p95_ms")
        .await
        .unwrap();
    assert_eq!(p95.value, Some(100.0));
    assert!(!p95.is_partial);
    let evaluator = Uuid::now_v7();
    sqlx::query(
        "insert into scores
           (id, org_id, project_id, trace_id, metric, value, is_passed, source, online_evaluator_id)
         values ($1, $2, $3, 't-ok', 'quality', 0.8, true, 'rule', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(org_a)
    .bind(project_a)
    .bind(evaluator)
    .execute(&mut *a)
    .await
    .unwrap();
    assert_eq!(
        traces::indicator(&mut a, org_a, project_a, None, 60, "online_pass_rate")
            .await
            .unwrap()
            .value,
        Some(1.0)
    );
    assert_eq!(
        traces::indicator(&mut a, org_a, project_a, None, 60, "online_metric:quality")
            .await
            .unwrap()
            .value,
        Some(0.8)
    );
    assert!(
        traces::indicator(&mut a, org_a, project_a, None, 1, "nope")
            .await
            .is_err()
    );
    // The contract names these two indicators differently; the old spellings are not aliases.
    for old in ["online_score:quality", "cost_micro_usd_per_trace"] {
        assert!(
            traces::indicator(&mut a, org_a, project_a, None, 60, old)
                .await
                .is_err(),
            "{old} is not an indicator the contract defines"
        );
    }
    assert!(
        traces::indicator(
            &mut a,
            org_a,
            project_a,
            None,
            60,
            "cost_per_trace_micro_usd"
        )
        .await
        .unwrap()
        .value
        .is_some(),
        "the cost indicator is the contract's spelling"
    );
    a.commit().await.unwrap();

    let mut b = tx(&test, org_b).await;
    assert!(
        traces::indicator(&mut b, org_b, project_b, None, 60, "error_rate")
            .await
            .unwrap()
            .value
            .is_none(),
        "another tenant has no traces here"
    );
    b.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_cost_indicator_over_an_unpriced_trace_is_a_lower_bound() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(&mut tx, org, project, "t-priced", "ok", "1 minute").await;
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, name, status, started_at, duration_ms, cost_micro_usd)
         values ($1, $2, $3, 't-unpriced', 'trace', 'ok', now() - '1 minute'::interval, 100, null)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(project)
    .execute(&mut *tx)
    .await
    .unwrap();

    let cost = traces::indicator(&mut tx, org, project, None, 60, "cost_per_trace_micro_usd")
        .await
        .unwrap();
    assert_eq!(
        cost.value,
        Some(5.0),
        "the mean counts the priced trace only"
    );
    assert!(
        cost.is_partial,
        "an unpriced trace makes the priced mean a lower bound"
    );

    // With no priced trace, there is no value at all, but it is still a lower bound of nothing.
    sqlx::query("update traces set cost_micro_usd = null where trace_id = 't-priced'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let unpriced = traces::indicator(&mut tx, org, project, None, 60, "cost_per_trace_micro_usd")
        .await
        .unwrap();
    assert_eq!(unpriced.value, None);
    assert!(unpriced.is_partial);

    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn code_scores_count_toward_the_online_indicators() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(&mut tx, org, project, "t1", "ok", "1 minute").await;
    insert_trace(&mut tx, org, project, "t2", "ok", "1 minute").await;

    let code = || scores::NewScore {
        org_id: org,
        project_id: project,
        run_id: None,
        trial_id: None,
        trace_id: Some("t1"),
        session_id: None,
        span_id: None,
        metric: "spawn_answer",
        value: 1.0,
        is_passed: true,
        source: ScoreSource::Code,
        reason: None,
        judge_id: None,
        user_id: None,
        online_evaluator_id: None,
        cost_micro_usd: Some(0),
        assertion: None,
    };
    scores::insert(&mut tx, &code()).await.unwrap();
    // A human score on a trace is not an online signal and stays out.
    scores::insert(
        &mut tx,
        &scores::NewScore {
            metric: "human_rating",
            value: 0.0,
            is_passed: false,
            source: ScoreSource::Human,
            ..code()
        },
    )
    .await
    .unwrap();

    let passed = traces::indicator(&mut tx, org, project, None, 60, "online_pass_rate")
        .await
        .unwrap();
    assert_eq!(passed.value, Some(1.0), "the code score counts as a pass");
    // Two scores on traces, one of them code: the metric mean counts the code one only.
    let metric = traces::indicator(
        &mut tx,
        org,
        project,
        None,
        60,
        "online_metric:spawn_answer",
    )
    .await
    .unwrap();
    assert_eq!(metric.value, Some(1.0));
    let other = traces::indicator(
        &mut tx,
        org,
        project,
        None,
        60,
        "online_metric:human_rating",
    )
    .await
    .unwrap();
    assert_eq!(other.value, None, "a human score names no online metric");

    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn an_offline_trial_code_score_does_not_move_the_online_indicators() {
    // Only scores on a trace are production signals. A code score from an eval-run trial
    // (`run_id` set, `trace_id` null) must not drive online_pass_rate or online_metric:<m>.
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut tx = tx(&test, org).await;
    insert_trace(&mut tx, org, project, "t1", "ok", "1 minute").await;

    // One production score: a pass. Without it the indicators are null.
    let deps = run_deps(&mut tx, org, project).await;
    // A trial so the offline score sits on a run, the way the eval worker writes its scores.
    let trial = Uuid::now_v7();
    sqlx::query("insert into trials (id, org_id, project_id, run_id, case_key, index, output, is_passed, cost_micro_usd, judge_cost_micro_usd)
                 values ($1, $2, $3, $4, 'c', 0, '{}', true, 0, 0)")
        .bind(trial)
        .bind(org)
        .bind(project)
        .bind(deps.run)
        .execute(&mut *tx)
        .await
        .unwrap();

    // The offline code score: fails, and must not drag the rate down.
    scores::insert(
        &mut tx,
        &scores::NewScore {
            org_id: org,
            project_id: project,
            run_id: Some(deps.run),
            trial_id: Some(trial),
            trace_id: None,
            session_id: None,
            span_id: None,
            metric: "spawn_answer",
            value: 0.0,
            is_passed: false,
            source: ScoreSource::Code,
            reason: None,
            judge_id: None,
            user_id: None,
            online_evaluator_id: None,
            cost_micro_usd: Some(0),
            assertion: None,
        },
    )
    .await
    .unwrap();

    let passed = traces::indicator(&mut tx, org, project, None, 60, "online_pass_rate")
        .await
        .unwrap();
    assert_eq!(
        passed.value, None,
        "no production score yet, so no pass rate"
    );
    let metric = traces::indicator(
        &mut tx,
        org,
        project,
        None,
        60,
        "online_metric:spawn_answer",
    )
    .await
    .unwrap();
    assert_eq!(metric.value, None, "the trial score names no online metric");

    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_retried_trial_and_online_score_are_written_once() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut t = tx(&test, org).await;
    let deps = run_deps(&mut t, org, project).await;
    let scores = [hyperion_core::Score {
        metric: "contains".to_owned(),
        value: 1.0,
        is_passed: true,
        source: ScoreSource::Rule,
        reason: None,
        cost_micro_usd: Some(hyperion_core::MicroUsd(0)),
        assertion: serde_json::Value::Null,
    }];
    let new = || trials::NewTrial {
        org_id: org,
        project_id: project,
        run_id: deps.run,
        case_key: "case",
        index: 0,
        output: None,
        is_passed: true,
        error: None,
        latency_ms: Some(1),
        cost_micro_usd: Some(0),
        judge_cost_micro_usd: Some(0),
        trace_id: None,
        judge_id: None,
        scores: &scores,
    };
    assert!(
        trials::insert_or_ignore(&mut t, new())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        trials::insert_or_ignore(&mut t, new())
            .await
            .unwrap()
            .is_none()
    );
    let count = sqlx::query_scalar::<_, i64>("select count(*) from scores where run_id = $1")
        .bind(deps.run)
        .fetch_one(&mut *t)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let evaluator = Uuid::now_v7();
    let score = || scores::NewScore {
        org_id: org,
        project_id: project,
        run_id: None,
        trial_id: None,
        trace_id: Some("trace"),
        session_id: None,
        span_id: None,
        metric: "contains",
        value: 1.0,
        is_passed: true,
        source: ScoreSource::Rule,
        reason: None,
        judge_id: None,
        user_id: None,
        online_evaluator_id: Some(evaluator),
        cost_micro_usd: Some(0),
        assertion: None,
    };
    assert!(scores::insert_if_absent(&mut t, &score()).await.unwrap());
    assert!(!scores::insert_if_absent(&mut t, &score()).await.unwrap());
    t.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_job_can_be_released_and_an_slo_never_opens_two_alerts() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let kinds = vec!["eval_run".to_owned()];
    let mut t = tx(&test, org).await;
    let job_id = jobs::enqueue(
        &mut t,
        &jobs::NewJob {
            org_id: org,
            project_id: Some(project),
            kind: "eval_run",
            payload: &json!({"runId": Uuid::now_v7()}),
            dedupe_key: None,
            run_after: None,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();
    let claimed: ClaimedJob = jobs::claim(&test.db, "worker", &kinds)
        .await
        .unwrap()
        .unwrap();
    assert!(
        jobs::release(&test.db, org, claimed.id, "worker")
            .await
            .unwrap()
    );
    assert!(
        !jobs::release(&test.db, org, claimed.id, "worker")
            .await
            .unwrap()
    );
    let mut t = tx(&test, org).await;
    let job = jobs::get(&mut t, org, job_id).await.unwrap().unwrap();
    assert_eq!(job.status, "queued");

    let slo_id = Uuid::now_v7();
    sqlx::query(
        "insert into slos (id, org_id, project_id, name, indicator, comparator, objective, window_minutes)
         values ($1, $2, $3, 'slo', 'error_rate', 'lte', 0.1, 60)",
    )
    .bind(slo_id)
    .bind(org)
    .bind(project)
    .execute(&mut *t)
    .await
    .unwrap();
    let due = monitors::due_slos(&mut t, org, project, 30).await.unwrap();
    assert_eq!(due.len(), 1);
    assert!(monitors::try_lock(&mut t, slo_id).await.unwrap());
    let first = monitors::open_alert(&mut t, org, project, slo_id, Some(1.0), false)
        .await
        .unwrap();
    assert!(first.is_some());
    assert!(
        monitors::open_alert(&mut t, org, project, slo_id, Some(1.0), false)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        monitors::resolve_open_alert(&mut t, org, slo_id)
            .await
            .unwrap()
            .is_some()
    );
    monitors::set_state(&mut t, org, slo_id, "ok", Some(0.0), false)
        .await
        .unwrap();
    t.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn webhooks_judges_and_scans_stay_inside_the_tenant() {
    let test = TestDb::new().await;
    let (org_a, project_a) = seed_org(&test.db, "a").await;
    let (org_b, _) = seed_org(&test.db, "b").await;
    let mut a = tx(&test, org_a).await;
    let deps = run_deps(&mut a, org_a, project_a).await;

    let webhook_id = Uuid::now_v7();
    sqlx::query(
        "insert into webhooks (id, org_id, project_id, url, secret_ciphertext, event_types)
         values ($1, $2, $3, 'https://example.test/hook', '\\x00'::bytea, '{run.completed}')",
    )
    .bind(webhook_id)
    .bind(org_a)
    .bind(project_a)
    .execute(&mut *a)
    .await
    .unwrap();
    assert_eq!(
        monitors::webhooks_for_event(&mut a, org_a, "run.completed")
            .await
            .unwrap()
            .len(),
        1
    );
    let delivery = monitors::begin_delivery(
        &mut a,
        org_a,
        webhook_id,
        Uuid::now_v7(),
        "run.completed",
        &json!({"id": "e"}),
    )
    .await
    .unwrap();
    monitors::finish_delivery(
        &mut a,
        org_a,
        delivery.id,
        "succeeded",
        1,
        Some(200),
        Some(3),
        None,
    )
    .await
    .unwrap();

    let judge_id = Uuid::now_v7();
    sqlx::query(
        "insert into judges (id, org_id, project_id, key, name, provider, model, config, is_default)
         values ($1, $2, $3, 'j', 'j', 'openai', 'gpt-4o-mini', '{}', true)",
    )
    .bind(judge_id)
    .bind(org_a)
    .bind(project_a)
    .execute(&mut *a)
    .await
    .unwrap();
    let item = Uuid::now_v7();
    sqlx::query(
        "insert into judge_calibration_items
           (id, org_id, judge_id, assertion, input, output, human_value)
         values ($1, $2, $3, '{}', 'in', 'out', 1.0)",
    )
    .bind(item)
    .bind(org_a)
    .bind(judge_id)
    .execute(&mut *a)
    .await
    .unwrap();
    assert_eq!(
        judges::default_for_project(&mut a, org_a, project_a)
            .await
            .unwrap()
            .unwrap()
            .id,
        judge_id
    );
    assert_eq!(
        judges::calibration_items(&mut a, org_a, judge_id)
            .await
            .unwrap()
            .len(),
        1
    );
    judges::set_item_score(&mut a, org_a, item, 0.75, "ok")
        .await
        .unwrap();
    judges::set_agreement(&mut a, org_a, judge_id, &json!({"n": 1}))
        .await
        .unwrap();

    let scan = Uuid::now_v7();
    sqlx::query(
        "insert into redteam_scans (id, org_id, project_id, target_id, config, status)
         values ($1, $2, $3, $4, '{}', 'queued')",
    )
    .bind(scan)
    .bind(org_a)
    .bind(project_a)
    .bind(deps.target)
    .execute(&mut *a)
    .await
    .unwrap();
    redteam::insert_finding(
        &mut a, org_a, scan, None, "pii_leak", "direct", "en", "high", "x", false,
    )
    .await
    .unwrap();
    assert_eq!(
        redteam::findings(&mut a, org_a, scan).await.unwrap().len(),
        1
    );
    assert_eq!(
        redteam::clear_findings(&mut a, org_a, scan).await.unwrap(),
        1
    );
    assert!(
        online_evaluators::list_enabled(&mut a, org_a, project_a)
            .await
            .unwrap()
            .is_empty()
    );
    a.commit().await.unwrap();

    let mut b = tx(&test, org_b).await;
    assert!(redteam::get(&mut b, org_b, scan).await.unwrap().is_none());
    assert!(
        judges::get(&mut b, org_b, judge_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        monitors::get_webhook(&mut b, org_b, webhook_id)
            .await
            .unwrap()
            .is_none()
    );
    b.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn retention_deletes_batches_and_the_sweep_sees_every_org() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let mut t = tx(&test, org).await;
    insert_trace(&mut t, org, project, "old", "ok", "40 days").await;
    insert_trace(&mut t, org, project, "new", "ok", "1 day").await;
    let cutoff = Utc::now() - chrono::TimeDelta::days(30);
    let deleted = traces::delete_older_than(&mut t, org, project, cutoff, 5_000)
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    t.commit().await.unwrap();
    let mut system = test.db.system().await.unwrap();
    assert!(orgs::all_ids(&mut system).await.unwrap().contains(&org));
    system.commit().await.unwrap();
    let mut t = tx(&test, org).await;
    assert_eq!(projects::all(&mut t, org).await.unwrap().len(), 1);
    t.commit().await.unwrap();
    test.drop_db().await;
}

//! Runs, trials, scores, cases and the management calls around them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use chrono::{Duration, Utc};
use hyperion_core::{
    CaseInput, CaseSpec, MicroUsd, RunStatus, RunSummary, Score, ScoreSource, SuiteDefaults,
};
use hyperion_db::DbError;
use hyperion_db::models::run::RunFilters;
use hyperion_db::page::PageRequest;
use hyperion_db::repo::{cases, jobs, runs, scores, suites, target_versions, targets, trials};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

fn summary() -> RunSummary {
    RunSummary {
        cases: 1,
        cases_passed: 1,
        trials: 1,
        trials_passed: 1,
        pass_rate: 1.0,
        ci_low: 1.0,
        ci_high: 1.0,
        errors: 0,
        cost_micro_usd: Some(MicroUsd(150)),
        is_cost_partial: false,
        latency_p50_ms: 10,
        latency_p95_ms: 10,
        metric_means: Vec::new(),
        template_versions: Vec::new(),
    }
}

struct Fixture {
    org_id: Uuid,
    project_id: Uuid,
    target_id: Uuid,
    suite_id: Uuid,
}

async fn fixture(test: &TestDb) -> Fixture {
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let mut tx = db.tenant(org_id).await.unwrap();
    let target = targets::create(
        &mut tx,
        &targets::NewTarget {
            org_id,
            project_id,
            key: "bot",
            name: "Bot",
            description: "the bot",
            kind: "http",
            config: &json!({ "url": "https://example.test" }),
            is_redteam_allowed: false,
        },
    )
    .await
    .unwrap();
    let defaults = SuiteDefaults::default();
    let suite = suites::create(
        &mut tx,
        &suites::NewSuite {
            org_id: Some(org_id),
            project_id: Some(project_id),
            target_id: Some(target.id),
            parent_suite_id: None,
            level: "agent",
            key: "smoke",
            name: "Smoke",
            description: "",
            defaults: &defaults,
            triggers: &["manual".to_owned()],
            gate: &json!({}),
            is_auto_attached: false,
            source: "ui",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Fixture {
        org_id,
        project_id,
        target_id: target.id,
        suite_id: suite.id,
    }
}

async fn new_run(test: &TestDb, fixture: &Fixture, version_id: Option<Uuid>) -> Uuid {
    let mut tx = test.db.tenant(fixture.org_id).await.unwrap();
    let run = runs::create(
        &mut tx,
        &runs::NewRun {
            org_id: fixture.org_id,
            project_id: fixture.project_id,
            suite_id: fixture.suite_id,
            target_id: fixture.target_id,
            target_version_id: version_id,
            trigger: "manual",
            resolved_suite: &json!({ "key": "smoke" }),
            baseline_run_id: None,
            estimated_cost_micro_usd: Some(1000),
            budget_micro_usd: Some(5000),
            trials_per_case: None,
            is_redteam: false,
            created_by: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    run.id
}

#[tokio::test]
async fn a_run_moves_from_queued_to_a_finished_summary_with_a_baseline() {
    let test = TestDb::new().await;
    let db = &test.db;
    let fixture = fixture(&test).await;

    let mut tx = db.tenant(fixture.org_id).await.unwrap();
    let first_version = target_versions::create(
        &mut tx,
        &target_versions::NewTargetVersion {
            org_id: fixture.org_id,
            project_id: fixture.project_id,
            target_id: fixture.target_id,
            label: "v1",
            model: Some("gpt-4.1-mini"),
            prompt_revisions: &json!({}),
            tool_set: &json!([]),
            kb_snapshot_hash: None,
            change_kinds: &[],
            config_override: &json!({}),
            metadata: &json!({}),
        },
    )
    .await
    .unwrap();
    let second_version = target_versions::create(
        &mut tx,
        &target_versions::NewTargetVersion {
            org_id: fixture.org_id,
            project_id: fixture.project_id,
            target_id: fixture.target_id,
            label: "v2",
            model: None,
            prompt_revisions: &json!({}),
            tool_set: &json!([]),
            kb_snapshot_hash: None,
            change_kinds: &[],
            config_override: &json!({}),
            metadata: &json!({}),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let first = new_run(&test, &fixture, Some(first_version.id)).await;
    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let running = runs::set_running(&mut tx, fixture.org_id, first)
            .await
            .unwrap();
        assert_eq!(running.status, "running");
        assert!(running.started_at.is_some());
        let progressed = runs::set_progress(&mut tx, fixture.org_id, first, 1, 2)
            .await
            .unwrap();
        assert_eq!(progressed.progress_done, 1);
        assert_eq!(progressed.progress_total, 2);
        runs::add_cost(&mut tx, fixture.org_id, first, Some(100))
            .await
            .unwrap();
        let finished = runs::add_cost(&mut tx, fixture.org_id, first, Some(50))
            .await
            .unwrap();
        assert_eq!(finished.cost_micro_usd, Some(150));
        let finished = runs::finish(
            &mut tx,
            fixture.org_id,
            first,
            RunStatus::Succeeded,
            Some(&summary()),
            Some(&json!({ "isPassed": true })),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(finished.status, "succeeded");
        assert!(finished.summary.is_some());
        assert!(finished.finished_at.is_some());

        let refused = runs::cancel(&mut tx, fixture.org_id, first).await;
        assert!(matches!(
            refused,
            Err(DbError::Conflict(ref name)) if name == "run_not_cancellable"
        ));
        tx.commit().await.unwrap();
    }

    let second = new_run(&test, &fixture, Some(second_version.id)).await;
    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let baseline = runs::baseline_for(&mut tx, fixture.org_id, second)
            .await
            .unwrap()
            .expect("the older version's success is the baseline");
        assert_eq!(baseline.id, first);

        // Pin creation times so "latest" does not depend on two transactions sharing a clock tick.
        sqlx::query("update runs set created_at = $2 where id = $1")
            .bind(first)
            .bind(Utc::now() - Duration::hours(2))
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("update runs set created_at = $2 where id = $1")
            .bind(second)
            .bind(Utc::now() - Duration::hours(1))
            .execute(&mut *tx)
            .await
            .unwrap();
        let latest = runs::latest_for_target(&mut tx, fixture.org_id, fixture.target_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.id, second);

        let page = runs::list(
            &mut tx,
            fixture.org_id,
            fixture.project_id,
            &RunFilters {
                suite_id: Some(fixture.suite_id),
                target_id: None,
                status: Some("succeeded"),
            },
            &PageRequest::clamped(None, None).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(page.data.len(), 1);
        assert_eq!(page.data[0].id, first);

        // A queued run can be cancelled.
        let third = {
            let mut tx2 = db.tenant(fixture.org_id).await.unwrap();
            let run = runs::create(
                &mut tx2,
                &runs::NewRun {
                    org_id: fixture.org_id,
                    project_id: fixture.project_id,
                    suite_id: fixture.suite_id,
                    target_id: fixture.target_id,
                    target_version_id: None,
                    trigger: "manual",
                    resolved_suite: &json!({}),
                    baseline_run_id: None,
                    estimated_cost_micro_usd: None,
                    budget_micro_usd: None,
                    trials_per_case: None,
                    is_redteam: false,
                    created_by: None,
                },
            )
            .await
            .unwrap();
            tx2.commit().await.unwrap();
            run.id
        };
        let cancelled = runs::cancel(&mut tx, fixture.org_id, third).await.unwrap();
        assert_eq!(cancelled.status, "cancelled");
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn cases_suites_targets_and_versions_round_trip() {
    let test = TestDb::new().await;
    let db = &test.db;
    let fixture = fixture(&test).await;

    let case_spec = CaseSpec {
        key: "greeting".to_owned(),
        description: None,
        input: Some(CaseInput::Text("hello".to_owned())),
        simulate: None,
        attack: None,
        vars: std::collections::BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: Vec::new(),
        policy: hyperion_core::CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    };
    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let case = cases::create(
            &mut tx,
            Some(fixture.org_id),
            fixture.suite_id,
            &case_spec,
            0,
        )
        .await
        .unwrap();
        assert_eq!(
            cases::list(&mut tx, fixture.org_id, fixture.suite_id, false)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            cases::get(&mut tx, fixture.org_id, case.id)
                .await
                .unwrap()
                .is_some()
        );
        let changed = cases::update(&mut tx, fixture.org_id, case.id, &case_spec)
            .await
            .unwrap();
        assert_eq!(changed.key, "greeting");
        let from_trace = cases::create_from_trace(
            &mut tx,
            fixture.org_id,
            fixture.suite_id,
            &CaseSpec {
                key: "from-trace".to_owned(),
                source_trace_id: Some("trace-1".to_owned()),
                ..case_spec.clone()
            },
            "trace-1",
        )
        .await
        .unwrap();
        assert_eq!(from_trace.position, 1);
        assert_eq!(from_trace.source_trace_id.as_deref(), Some("trace-1"));

        let opt_out = cases::opt_out(
            &mut tx,
            fixture.org_id,
            fixture.suite_id,
            case.id,
            "covered elsewhere",
            None,
        )
        .await
        .unwrap();
        assert_eq!(opt_out.reason, "covered elsewhere");
        assert_eq!(
            cases::opt_outs(&mut tx, fixture.org_id, fixture.suite_id)
                .await
                .unwrap()
                .len(),
            1
        );

        cases::archive(&mut tx, fixture.org_id, case.id)
            .await
            .unwrap();
        let archived = cases::list(&mut tx, fixture.org_id, fixture.suite_id, true)
            .await
            .unwrap();
        assert!(
            archived
                .iter()
                .any(|row| row.id == case.id && row.is_archived)
        );
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let page = PageRequest::clamped(None, None).unwrap();
        assert!(
            suites::by_key(&mut tx, fixture.org_id, Some(fixture.project_id), "smoke")
                .await
                .unwrap()
                .is_some()
        );
        let listed = suites::list(
            &mut tx,
            fixture.org_id,
            &suites::SuiteFilter {
                project_id: Some(fixture.project_id),
                ..suites::SuiteFilter::default()
            },
            &page,
        )
        .await
        .unwrap();
        assert_eq!(listed.data.len(), 1);
        let updated = suites::update(
            &mut tx,
            fixture.org_id,
            fixture.suite_id,
            &suites::SuiteUpdate {
                name: Some("Renamed"),
                is_auto_attached: Some(true),
                ..suites::SuiteUpdate {
                    name: None,
                    description: None,
                    defaults: None,
                    triggers: None,
                    gate: None,
                    is_auto_attached: None,
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.name, "Renamed");
        assert_eq!(updated.revision, 2);
        assert!(
            suites::archive(&mut tx, fixture.org_id, fixture.suite_id)
                .await
                .unwrap()
                .is_archived
        );

        assert!(
            targets::by_key(&mut tx, fixture.org_id, fixture.project_id, "bot")
                .await
                .unwrap()
                .is_some()
        );
        let archived_target = targets::update(
            &mut tx,
            fixture.org_id,
            fixture.target_id,
            &targets::TargetUpdate {
                name: "Bot v2",
                description: "changed",
                config: &json!({ "url": "https://example.test/v2" }),
                is_redteam_allowed: true,
                is_archived: true,
            },
        )
        .await
        .unwrap();
        assert!(archived_target.is_archived);
        let visible = targets::list(&mut tx, fixture.org_id, fixture.project_id, false, &page)
            .await
            .unwrap();
        assert!(visible.data.is_empty());
        let all = targets::list(&mut tx, fixture.org_id, fixture.project_id, true, &page)
            .await
            .unwrap();
        assert_eq!(all.data.len(), 1);

        let versions = target_versions::list(&mut tx, fixture.org_id, fixture.target_id, &page)
            .await
            .unwrap();
        assert!(versions.data.is_empty());
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn trials_scores_and_cancelling_a_runs_jobs() {
    let test = TestDb::new().await;
    let db = &test.db;
    let fixture = fixture(&test).await;
    let run_id = new_run(&test, &fixture, None).await;

    let score = Score {
        metric: "contains".to_owned(),
        value: 1.0,
        is_passed: true,
        source: ScoreSource::Rule,
        reason: Some("the answer mentions the refund".to_owned()),
        cost_micro_usd: Some(MicroUsd(0)),
        assertion: serde_json::Value::Null,
    };
    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let trial = trials::insert(
            &mut tx,
            trials::NewTrial {
                org_id: fixture.org_id,
                project_id: fixture.project_id,
                run_id,
                case_key: "greeting",
                index: 0,
                output: None,
                is_passed: true,
                error: None,
                latency_ms: Some(12),
                cost_micro_usd: Some(3),
                judge_cost_micro_usd: Some(0),
                trace_id: Some("trace-1"),
                judge_id: None,
                scores: std::slice::from_ref(&score),
            },
        )
        .await
        .unwrap();
        assert!(trial.is_passed);

        let listed = trials::list(&mut tx, fixture.org_id, run_id).await.unwrap();
        assert_eq!(listed.len(), 1);
        let (indexed, indexed_scores) = trials::index(&mut tx, fixture.org_id, trial.id)
            .await
            .unwrap();
        assert_eq!(indexed.case_key, "greeting");
        assert_eq!(indexed_scores.len(), 1);
        assert_eq!(indexed_scores[0].metric, "contains");

        assert_eq!(
            scores::list_for_run(&mut tx, fixture.org_id, run_id)
                .await
                .unwrap()
                .len(),
            1
        );
        scores::insert(
            &mut tx,
            &scores::NewScore {
                org_id: fixture.org_id,
                project_id: fixture.project_id,
                run_id: None,
                trial_id: None,
                trace_id: Some("trace-9"),
                session_id: None,
                span_id: None,
                metric: "toxicity",
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Judge,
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
        assert_eq!(
            scores::list_for_trace(&mut tx, fixture.org_id, "trace-9")
                .await
                .unwrap()
                .len(),
            1
        );
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(fixture.org_id).await.unwrap();
        let job_id = jobs::enqueue(
            &mut tx,
            &jobs::NewJob {
                org_id: fixture.org_id,
                project_id: Some(fixture.project_id),
                kind: "eval_run",
                payload: &json!({ "runId": run_id }),
                dedupe_key: Some("run:test"),
                run_after: None,
            },
        )
        .await
        .unwrap();
        let cancelled = jobs::cancel_for_run(&mut tx, fixture.org_id, run_id)
            .await
            .unwrap();
        assert_eq!(cancelled, 1);
        let job = jobs::get(&mut tx, fixture.org_id, job_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.status, "cancelled");
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

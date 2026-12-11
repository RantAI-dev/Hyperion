//! A child row may never name a parent in another tenant, even though RLS hides that parent from
//! the foreign key check. Platform suites stay extendable by any tenant.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_core::{CaseInput, CaseSpec, ScoreSource, SuiteDefaults};
use hyperion_db::DbError;
use hyperion_db::repo::{api_keys, cases, prompts, runs, scores, secrets, suites, targets, trials};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

fn case_spec(key: &str) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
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
    }
}

struct OrgB {
    project_id: Uuid,
    suite_id: Uuid,
    case_id: Uuid,
    trial_id: Uuid,
    prompt_id: Uuid,
}

async fn seed_org_b(test: &TestDb) -> OrgB {
    let (org_id, project_id) = seed_org(&test.db, "org-b").await;
    let mut tx = test.db.tenant(org_id).await.unwrap();

    let target = targets::create(
        &mut tx,
        &targets::NewTarget {
            org_id,
            project_id,
            key: "b-bot",
            name: "B bot",
            description: "",
            kind: "http",
            config: &json!({}),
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
            key: "b-suite",
            name: "B suite",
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
    let case = cases::create(&mut tx, Some(org_id), suite.id, &case_spec("b-case"), 0)
        .await
        .unwrap();
    let run = runs::create(
        &mut tx,
        &runs::NewRun {
            org_id,
            project_id,
            suite_id: suite.id,
            target_id: target.id,
            target_version_id: None,
            trigger: "manual",
            resolved_suite: &json!({ "key": "b-suite" }),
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
    let trial = trials::insert(
        &mut tx,
        trials::NewTrial {
            org_id,
            project_id,
            run_id: run.id,
            case_key: "b-case",
            index: 0,
            output: None,
            is_passed: true,
            error: None,
            latency_ms: None,
            cost_micro_usd: Some(0),
            judge_cost_micro_usd: Some(0),
            trace_id: None,
            judge_id: None,
            scores: &[],
        },
    )
    .await
    .unwrap();
    let prompt = prompts::create(
        &mut tx,
        &prompts::NewPrompt {
            org_id,
            project_id,
            key: "b-prompt",
            name: "B prompt",
            description: "",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    OrgB {
        project_id,
        suite_id: suite.id,
        case_id: case.id,
        trial_id: trial.id,
        prompt_id: prompt.id,
    }
}

async fn seed_org_a(test: &TestDb) -> (Uuid, Uuid, Uuid, Uuid) {
    let (org_id, project_id) = seed_org(&test.db, "org-a").await;
    let mut tx = test.db.tenant(org_id).await.unwrap();
    let target = targets::create(
        &mut tx,
        &targets::NewTarget {
            org_id,
            project_id,
            key: "a-bot",
            name: "A bot",
            description: "",
            kind: "http",
            config: &json!({}),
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
            project_id: None,
            target_id: None,
            parent_suite_id: None,
            level: "org",
            key: "a-suite",
            name: "A suite",
            description: "",
            defaults: &defaults,
            triggers: &[],
            gate: &json!({}),
            is_auto_attached: false,
            source: "ui",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (org_id, project_id, target.id, suite.id)
}

#[tokio::test]
async fn a_tenant_cannot_name_another_tenants_parent() {
    let test = TestDb::new().await;
    let db = &test.db;
    let org_b = seed_org_b(&test).await;
    let (org_a, project_a, target_a, suite_a) = seed_org_a(&test).await;

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = targets::create(
            &mut tx,
            &targets::NewTarget {
                org_id: org_a,
                project_id: org_b.project_id,
                key: "smuggled",
                name: "Smuggled",
                description: "",
                kind: "http",
                config: &json!({}),
                is_redteam_allowed: false,
            },
        )
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = runs::create(
            &mut tx,
            &runs::NewRun {
                org_id: org_a,
                project_id: project_a,
                suite_id: org_b.suite_id,
                target_id: target_a,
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
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = cases::create(
            &mut tx,
            Some(org_a),
            org_b.suite_id,
            &case_spec("smuggled"),
            0,
        )
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused =
            cases::opt_out(&mut tx, org_a, suite_a, org_b.case_id, "smuggled", None).await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = scores::insert(
            &mut tx,
            &scores::NewScore {
                org_id: org_a,
                project_id: project_a,
                run_id: None,
                trial_id: Some(org_b.trial_id),
                trace_id: None,
                session_id: None,
                span_id: None,
                metric: "smuggled",
                value: 1.0,
                is_passed: true,
                source: ScoreSource::Rule,
                reason: None,
                judge_id: None,
                user_id: None,
                online_evaluator_id: None,
                cost_micro_usd: Some(0),
                assertion: None,
            },
        )
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    // The same rule covers the other child tables: key, secret, trial and suite parent.
    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = api_keys::create(
            &mut tx,
            &api_keys::NewApiKey {
                org_id: org_a,
                project_id: Some(org_b.project_id),
                name: "smuggled",
                prefix: "hyp_sk_ffff",
                key_hash: "hash-smuggled",
                scopes: &[],
                created_by: None,
            },
        )
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused =
            secrets::upsert(&mut tx, org_a, org_b.project_id, "SMUGGLED", b"ciphertext").await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    {
        let defaults = SuiteDefaults::default();
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_a),
                project_id: None,
                target_id: None,
                parent_suite_id: Some(org_b.suite_id),
                level: "org",
                key: "smuggled",
                name: "Smuggled",
                description: "",
                defaults: &defaults,
                triggers: &[],
                gate: &json!({}),
                is_auto_attached: false,
                source: "ui",
            },
        )
        .await;
        assert!(matches!(refused, Err(DbError::NotFound)));
    }

    test.drop_db().await;
}

#[tokio::test]
async fn a_label_event_cannot_name_another_tenants_prompt() {
    let test = TestDb::new().await;
    let db = &test.db;
    let org_b = seed_org_b(&test).await;
    let (org_a, project_a) = seed_org(db, "org-a").await;

    let mut tx = db.tenant(org_a).await.unwrap();
    let refused = sqlx::query(
        "insert into prompt_label_events
           (id, org_id, prompt_id, label, version, previous_version, actor_kind, actor_id, actor_name)
         values ($1, $2, $3, 'production', 1, null, 'user', $1, 'Smuggler')",
    )
    .bind(Uuid::now_v7())
    .bind(org_a)
    .bind(org_b.prompt_id)
    .execute(&mut *tx)
    .await;
    let error = refused.expect_err("another org's prompt must be refused");
    assert!(
        matches!(error, sqlx::Error::Database(ref database) if database.is_foreign_key_violation()),
        "expected a foreign-key violation, got {error:?}"
    );
    // The failed insert aborted this transaction; the positive control gets a fresh one.
    drop(tx);

    let mut tx = db.tenant(org_a).await.unwrap();
    let own_prompt = prompts::create(
        &mut tx,
        &prompts::NewPrompt {
            org_id: org_a,
            project_id: project_a,
            key: "a-prompt",
            name: "A prompt",
            description: "",
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "insert into prompt_label_events
           (id, org_id, prompt_id, label, version, previous_version, actor_kind, actor_id, actor_name)
         values ($1, $2, $3, 'production', 1, null, 'user', $1, 'Owner')",
    )
    .bind(Uuid::now_v7())
    .bind(org_a)
    .bind(own_prompt.id)
    .execute(&mut *tx)
    .await
    .expect("a label event on the tenant's own prompt is accepted");
    tx.rollback().await.unwrap();

    test.drop_db().await;
}

#[tokio::test]
async fn a_tenant_still_extends_a_platform_suite() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _project_id) = seed_org(db, "org-a").await;
    let defaults = SuiteDefaults::default();

    let platform = suites::create_platform(
        db,
        &suites::NewPlatformSuite {
            parent_suite_id: None,
            key: "platform-smoke",
            name: "Platform smoke",
            description: "",
            defaults: &defaults,
            triggers: &[],
            gate: &json!({}),
            is_auto_attached: true,
            source: "code",
        },
    )
    .await
    .unwrap();
    assert_eq!(platform.org_id, None);
    assert_eq!(platform.project_id, None);
    assert_eq!(platform.target_id, None);
    assert_eq!(platform.level, "platform");

    let mut tx = db.tenant(org_id).await.unwrap();
    let extended = suites::create(
        &mut tx,
        &suites::NewSuite {
            org_id: Some(org_id),
            project_id: None,
            target_id: None,
            parent_suite_id: Some(platform.id),
            level: "org",
            key: "org-smoke",
            name: "Org smoke",
            description: "",
            defaults: &defaults,
            triggers: &[],
            gate: &json!({}),
            is_auto_attached: false,
            source: "ui",
        },
    )
    .await
    .unwrap();
    assert_eq!(extended.parent_suite_id, Some(platform.id));
    tx.commit().await.unwrap();

    // A tenant case may live under a platform suite.
    let mut tx = db.tenant(org_id).await.unwrap();
    let case = cases::create(
        &mut tx,
        Some(org_id),
        platform.id,
        &case_spec("platform-case"),
        0,
    )
    .await
    .unwrap();
    assert_eq!(case.suite_id, platform.id);
    tx.commit().await.unwrap();

    test.drop_db().await;
}

//! Cross-tenant isolation: an owner positive control, the other org sees nothing, and the app role
//! cannot read tenant tables without a tenant.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_core::SuiteDefaults;
use hyperion_db::DbError;
use hyperion_db::models::run::RunFilters;
use hyperion_db::page::PageRequest;
use hyperion_db::repo::suites::SuiteFilter;
use hyperion_db::repo::{api_keys, projects, runs, suites, targets};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

#[tokio::test]
async fn tenant_rows_are_invisible_to_another_org() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_a, project_a) = seed_org(db, "org-a").await;
    let (org_b, _project_b) = seed_org(db, "org-b").await;

    // The harness migrated before it connected; a second run is a no-op and the app pool answers.
    db.migrate().await.unwrap();
    assert!(db.ready().await);

    let target = {
        let mut tx = db.tenant(org_a).await.unwrap();
        let target = targets::create(
            &mut tx,
            &targets::NewTarget {
                org_id: org_a,
                project_id: project_a,
                key: "support-bot",
                name: "Support bot",
                description: "",
                kind: "http",
                config: &json!({ "url": "https://example.test" }),
                is_redteam_allowed: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        target
    };

    let suite = {
        let defaults = SuiteDefaults::default();
        let mut tx = db.tenant(org_a).await.unwrap();
        let suite = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_a),
                project_id: Some(project_a),
                target_id: Some(target.id),
                parent_suite_id: None,
                level: "agent",
                key: "smoke",
                name: "Smoke",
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
        suite
    };

    let run = {
        let mut tx = db.tenant(org_a).await.unwrap();
        let run = runs::create(
            &mut tx,
            &runs::NewRun {
                org_id: org_a,
                project_id: project_a,
                suite_id: suite.id,
                target_id: target.id,
                target_version_id: None,
                trigger: "manual",
                resolved_suite: &json!({ "key": "smoke" }),
                baseline_run_id: None,
                estimated_cost_micro_usd: None,
                budget_micro_usd: None,
                is_redteam: false,
                created_by: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        run
    };

    let key = {
        let mut tx = db.tenant(org_a).await.unwrap();
        let key = api_keys::create(
            &mut tx,
            &api_keys::NewApiKey {
                org_id: org_a,
                project_id: Some(project_a),
                name: "ci",
                prefix: "hyp_sk_ab12",
                key_hash: "hash-a",
                scopes: &["read".to_owned(), "write".to_owned()],
                created_by: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        key
    };

    // Positive control: the owner sees each row.
    {
        let page = PageRequest::clamped(None, None).unwrap();
        let mut tx = db.tenant(org_a).await.unwrap();
        assert!(
            projects::get(&mut tx, org_a, project_a)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            targets::get(&mut tx, org_a, target.id)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            suites::get(&mut tx, org_a, suite.id)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            runs::list(&mut tx, org_a, project_a, &RunFilters::default(), &page)
                .await
                .unwrap()
                .data
                .len(),
            1
        );
        assert_eq!(api_keys::list(&mut tx, org_a, None).await.unwrap().len(), 1);
    }

    // The other org gets nothing, by id or by list.
    {
        let page = PageRequest::clamped(None, None).unwrap();
        let mut tx = db.tenant(org_b).await.unwrap();
        assert!(
            projects::get(&mut tx, org_b, project_a)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            targets::get(&mut tx, org_b, target.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            suites::get(&mut tx, org_b, suite.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(runs::get(&mut tx, org_b, run.id).await.unwrap().is_none());
        assert!(
            api_keys::get(&mut tx, org_b, key.id)
                .await
                .unwrap()
                .is_none()
        );

        // B's own project is there; A's rows never are.
        let projects_of_b = projects::list(&mut tx, org_b, &page).await.unwrap().data;
        assert!(projects_of_b.iter().any(|row| row.id == _project_b));
        assert!(projects_of_b.iter().all(|row| row.id != project_a));
        assert!(
            targets::list(&mut tx, org_b, project_a, true, &page)
                .await
                .unwrap()
                .data
                .iter()
                .all(|row| row.id != target.id)
        );
        assert!(
            suites::list(&mut tx, org_b, &SuiteFilter::default(), &page)
                .await
                .unwrap()
                .data
                .iter()
                .all(|row| row.id != suite.id)
        );
        assert!(
            runs::list(&mut tx, org_b, project_a, &RunFilters::default(), &page)
                .await
                .unwrap()
                .data
                .iter()
                .all(|row| row.id != run.id)
        );
        assert!(
            api_keys::list(&mut tx, org_b, None)
                .await
                .unwrap()
                .iter()
                .all(|row| row.id != key.id)
        );
    }

    // Without a tenant the app role sees no tenant rows at all.
    {
        let mut tx = db.system().await.unwrap();
        for table in ["projects", "targets", "suites", "runs", "api_keys"] {
            let count = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
                "select count(*) from {table}"
            )))
            .fetch_one(&mut *tx)
            .await
            .unwrap();
            assert_eq!(count, 0, "{table} leaked without a tenant");
        }
    }

    // A write that names another org is refused by the with-check policy.
    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused =
            projects::create(&mut tx, org_b, "smuggled", "Smuggled", None, &json!({})).await;
        assert!(refused.is_err());
    }
    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = targets::create(
            &mut tx,
            &targets::NewTarget {
                org_id: org_b,
                project_id: project_a,
                key: "smuggled",
                name: "Smuggled",
                description: "",
                kind: "http",
                config: &json!({}),
                is_redteam_allowed: false,
            },
        )
        .await;
        assert!(refused.is_err());
    }
    {
        let defaults = SuiteDefaults::default();
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_b),
                project_id: Some(project_a),
                target_id: Some(target.id),
                parent_suite_id: None,
                level: "agent",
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
        assert!(refused.is_err());
    }
    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = runs::create(
            &mut tx,
            &runs::NewRun {
                org_id: org_b,
                project_id: project_a,
                suite_id: suite.id,
                target_id: target.id,
                target_version_id: None,
                trigger: "manual",
                resolved_suite: &json!({}),
                baseline_run_id: None,
                estimated_cost_micro_usd: None,
                budget_micro_usd: None,
                is_redteam: false,
                created_by: None,
            },
        )
        .await;
        assert!(refused.is_err());
    }
    {
        let mut tx = db.tenant(org_a).await.unwrap();
        let refused = api_keys::create(
            &mut tx,
            &api_keys::NewApiKey {
                org_id: org_b,
                project_id: Some(project_a),
                name: "smuggled",
                prefix: "hyp_sk_ffff",
                key_hash: "hash-smuggled",
                scopes: &[],
                created_by: None,
            },
        )
        .await;
        assert!(refused.is_err());
    }

    test.drop_db().await;
}

#[tokio::test]
async fn platform_suites_are_readable_but_not_writable_by_a_tenant() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_a, _) = seed_org(db, "org-a").await;
    let (org_b, _) = seed_org(db, "org-b").await;

    let defaults = SuiteDefaults::default();
    let platform = suites::create_platform(
        db.admin_pool(),
        &suites::NewSuite {
            org_id: None,
            project_id: None,
            target_id: None,
            parent_suite_id: None,
            level: "platform",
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

    for org in [org_a, org_b] {
        let mut tx = db.tenant(org).await.unwrap();
        assert!(
            suites::get(&mut tx, org, platform.id)
                .await
                .unwrap()
                .is_some()
        );
    }

    let mut tx = db.tenant(org_a).await.unwrap();
    let refused = suites::update(
        &mut tx,
        org_a,
        platform.id,
        &suites::SuiteUpdate {
            name: Some("Hijacked"),
            description: None,
            defaults: None,
            triggers: None,
            gate: None,
            is_auto_attached: None,
        },
    )
    .await;
    assert!(matches!(refused, Err(DbError::NotFound)));

    test.drop_db().await;
}

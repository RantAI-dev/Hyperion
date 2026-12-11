//! Repository functions added for the HTTP server: session sliding expiry, org rename, suite case
//! counts and parents, and the runs of one target version.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use chrono::{TimeDelta, Utc};
use hyperion_core::suite::{CaseInput, CasePolicy};
use hyperion_core::{CaseSpec, SuiteDefaults};
use hyperion_db::repo::{cases, orgs, runs, sessions, suites, targets, users};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

fn case(key: &str) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: Some(CaseInput::Text("hello".to_owned())),
        simulate: None,
        attack: None,
        vars: Default::default(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }
}

#[tokio::test]
async fn sessions_can_be_extended_and_orgs_renamed() {
    let test = TestDb::new().await;
    let db = &test.db;

    let user = {
        let mut tx = db.system().await.unwrap();
        let user = users::create(&mut tx, "a@example.com", "A", "hash")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        user
    };
    let session = {
        let mut tx = db.system().await.unwrap();
        let session = sessions::create(
            &mut tx,
            user.id,
            "token-hash",
            Utc::now() + TimeDelta::days(30),
            "test",
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        session
    };
    let later = Utc::now() + TimeDelta::days(60);
    {
        let mut tx = db.system().await.unwrap();
        assert!(sessions::extend(&mut tx, session.id, later).await.unwrap());
        let found = sessions::by_token_hash(&mut tx, "token-hash")
            .await
            .unwrap()
            .unwrap();
        // Postgres keeps microseconds; the value written was this one to within that.
        assert!((found.expires_at - later).num_milliseconds().abs() < 1);
        tx.commit().await.unwrap();
    }

    let (org_id, _project_id) = seed_org(db, "org").await;
    {
        let mut tx = db.system().await.unwrap();
        let renamed = orgs::rename(&mut tx, org_id, "Renamed").await.unwrap();
        assert_eq!(renamed.name, "Renamed");
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn suite_case_counts_and_parents_and_version_runs() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;

    let target = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let target = targets::create(
            &mut tx,
            &targets::NewTarget {
                org_id,
                project_id,
                key: "agent",
                name: "Agent",
                description: "",
                kind: "http",
                config: &json!({"url": "https://example.com"}),
                is_redteam_allowed: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        target
    };

    let parent = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let suite = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_id),
                project_id: Some(project_id),
                target_id: Some(target.id),
                parent_suite_id: None,
                level: "agent",
                key: "parent",
                name: "Parent",
                description: "",
                defaults: &SuiteDefaults::default(),
                triggers: &["publish".to_owned()],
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

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        cases::create(&mut tx, Some(org_id), parent.id, &case("first"), 0)
            .await
            .unwrap();
        assert_eq!(
            suites::case_count(&mut tx, org_id, parent.id)
                .await
                .unwrap(),
            1
        );
        let child = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_id),
                project_id: Some(project_id),
                target_id: Some(target.id),
                parent_suite_id: None,
                level: "agent",
                key: "child",
                name: "Child",
                description: "",
                defaults: &SuiteDefaults::default(),
                triggers: &["publish".to_owned()],
                gate: &json!({}),
                is_auto_attached: false,
                source: "ui",
            },
        )
        .await
        .unwrap();
        let linked = suites::set_parent(&mut tx, org_id, child.id, Some(parent.id))
            .await
            .unwrap();
        assert_eq!(linked.parent_suite_id, Some(parent.id));
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let version = hyperion_db::repo::target_versions::create(
            &mut tx,
            &hyperion_db::repo::target_versions::NewTargetVersion {
                org_id,
                project_id,
                target_id: target.id,
                label: "v1",
                model: None,
                prompt_revisions: &json!({}),
                tool_set: &json!([]),
                kb_snapshot_hash: None,
                change_kinds: &["publish".to_owned()],
                config_override: &json!({}),
                metadata: &json!({}),
            },
        )
        .await
        .unwrap();
        let run = runs::create(
            &mut tx,
            &runs::NewRun {
                org_id,
                project_id,
                suite_id: parent.id,
                target_id: target.id,
                target_version_id: Some(version.id),
                trigger: "publish",
                resolved_suite: &json!({"key": "parent"}),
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
        let listed = runs::list_for_version(&mut tx, org_id, project_id, version.id, 10)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, run.id);
        tx.commit().await.unwrap();
    };

    test.drop_db().await;
}

//! Suite import: hash short-circuit, case archival, spec round-trip, inheritance and cycles.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::collections::BTreeMap;

use hyperion_core::{CaseInput, CaseSpec, SuiteDefaults, SuiteSpec};
use hyperion_db::DbError;
use hyperion_db::page::PageRequest;
use hyperion_db::repo::{cases, suites, targets};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

fn spec(key: &str, case_keys: &[&str]) -> SuiteSpec {
    SuiteSpec {
        version: 1,
        key: key.to_owned(),
        name: format!("Suite {key}"),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: BTreeMap::new(),
        cases: case_keys
            .iter()
            .map(|case_key| CaseSpec {
                key: (*case_key).to_owned(),
                description: None,
                input: Some(CaseInput::Text("hello".to_owned())),
                simulate: None,
                attack: None,
                vars: BTreeMap::new(),
                expected: None,
                context: Vec::new(),
                assert: Vec::new(),
                tags: Vec::new(),
                policy: hyperion_core::CasePolicy::Default,
                trials: None,
                source_trace_id: None,
            })
            .collect(),
    }
}

async fn seed_target(test: &TestDb, org_id: uuid::Uuid, project_id: uuid::Uuid) -> uuid::Uuid {
    let mut tx = test.db.tenant(org_id).await.unwrap();
    let target = targets::create(
        &mut tx,
        &targets::NewTarget {
            org_id,
            project_id,
            key: "bot",
            name: "Bot",
            description: "",
            kind: "http",
            config: &json!({}),
            is_redteam_allowed: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    target.id
}

#[tokio::test]
async fn upsert_is_idempotent_and_archives_removed_cases() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;

    let first = spec("support-bot", &["refund-policy", "greeting"]);
    let (suite, is_changed) = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let (suite, changed) = suites::upsert_from_spec(
            &mut tx,
            Some(org_id),
            Some(project_id),
            None,
            "org",
            &first,
            "code",
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        (suite, changed)
    };
    assert!(is_changed);
    assert!(!suite.content_hash.is_empty());
    assert_eq!(suite.revision, 1);

    // The same spec changes nothing.
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let (again, changed) = suites::upsert_from_spec(
            &mut tx,
            Some(org_id),
            Some(project_id),
            None,
            "org",
            &first,
            "code",
        )
        .await
        .unwrap();
        assert!(!changed);
        assert_eq!(again.id, suite.id);
        assert_eq!(again.revision, 1);

        let live = cases::list(&mut tx, org_id, suite.id, false).await.unwrap();
        assert_eq!(
            live.iter()
                .map(|case| case.key.as_str())
                .collect::<Vec<_>>(),
            vec!["refund-policy", "greeting"]
        );
        tx.commit().await.unwrap();
    }

    // Dropping a case archives it; adding one appends it at file order.
    let second = spec("support-bot", &["refund-policy", "cancellation"]);
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let (_, changed) = suites::upsert_from_spec(
            &mut tx,
            Some(org_id),
            Some(project_id),
            None,
            "org",
            &second,
            "code",
        )
        .await
        .unwrap();
        assert!(changed);

        let live = cases::list(&mut tx, org_id, suite.id, false).await.unwrap();
        assert_eq!(
            live.iter()
                .map(|case| case.key.as_str())
                .collect::<Vec<_>>(),
            vec!["refund-policy", "cancellation"]
        );
        assert_eq!(live[1].position, 1);

        let all = cases::list(&mut tx, org_id, suite.id, true).await.unwrap();
        let greeting = all.iter().find(|case| case.key == "greeting").unwrap();
        assert!(greeting.is_archived);
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn to_spec_round_trips_and_ancestors_come_root_first() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let target_id = seed_target(&test, org_id, project_id).await;

    let original = spec("support-bot", &["refund-policy", "greeting"]);
    let suite = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let (suite, _) = suites::upsert_from_spec(
            &mut tx,
            Some(org_id),
            Some(project_id),
            None,
            "org",
            &original,
            "code",
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        suite
    };

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let rebuilt = suites::to_spec(&mut tx, org_id, suite.id).await.unwrap();
        assert_eq!(rebuilt, original);
    }

    let defaults = SuiteDefaults::default();
    let root = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let root = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_id),
                project_id: None,
                target_id: None,
                parent_suite_id: None,
                level: "org",
                key: "root",
                name: "Root",
                description: "",
                defaults: &defaults,
                triggers: &[],
                gate: &json!({}),
                is_auto_attached: true,
                source: "ui",
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        root
    };
    let mid = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let mid = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_id),
                project_id: Some(project_id),
                target_id: Some(target_id),
                parent_suite_id: Some(root.id),
                level: "agent",
                key: "mid",
                name: "Mid",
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
        mid
    };

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let chain = suites::ancestors(&mut tx, org_id, mid.id).await.unwrap();
        assert_eq!(
            chain
                .iter()
                .map(|suite| suite.key.as_str())
                .collect::<Vec<_>>(),
            vec!["root"]
        );
    }

    // A suite that is its own parent is refused rather than looping.
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        sqlx::query("update suites set parent_suite_id = id where id = $1")
            .bind(mid.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let result = suites::ancestors(&mut tx, org_id, mid.id).await;
        assert!(matches!(result, Err(DbError::Conflict(_))));
    }

    test.drop_db().await;
}

#[tokio::test]
async fn list_includes_inherited_platform_suites() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let defaults = SuiteDefaults::default();

    let platform = suites::create_platform(
        db,
        &suites::NewPlatformSuite {
            parent_suite_id: None,
            key: "platform",
            name: "Platform",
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

    let own = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let own = suites::create(
            &mut tx,
            &suites::NewSuite {
                org_id: Some(org_id),
                project_id: None,
                target_id: None,
                parent_suite_id: None,
                level: "org",
                key: "own",
                name: "Own",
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
        own
    };

    let mut tx = db.tenant(org_id).await.unwrap();
    let page = suites::list(
        &mut tx,
        org_id,
        &suites::SuiteFilter {
            project_id: Some(project_id),
            ..suites::SuiteFilter::default()
        },
        &PageRequest::clamped(None, None).unwrap(),
    )
    .await
    .unwrap();
    let ids: Vec<uuid::Uuid> = page.data.iter().map(|suite| suite.id).collect();
    assert!(ids.contains(&own.id));
    assert!(
        ids.contains(&platform.id),
        "the inherited platform suite is missing"
    );

    test.drop_db().await;
}

#[tokio::test]
async fn a_platform_suite_with_tenant_scope_is_refused_before_it_is_written() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let defaults = SuiteDefaults::default();

    let mut tx = db.tenant(org_id).await.unwrap();
    let refused = suites::create(
        &mut tx,
        &suites::NewSuite {
            org_id: Some(org_id),
            project_id: Some(project_id),
            target_id: None,
            parent_suite_id: None,
            level: "platform",
            key: "smuggled",
            name: "Smuggled",
            description: "",
            defaults: &defaults,
            triggers: &[],
            gate: &json!({}),
            is_auto_attached: true,
            source: "code",
        },
    )
    .await;
    assert!(
        matches!(refused, Err(DbError::Invalid(_))),
        "a platform suite carrying a tenant was accepted"
    );
    let stored: i64 = sqlx::query_scalar("select count(*) from suites")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(stored, 0, "the refused suite left a row behind");
    tx.commit().await.unwrap();

    test.drop_db().await;
}

#[tokio::test]
async fn for_target_skips_suites_already_inherited() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let target_id = seed_target(&test, org_id, project_id).await;
    let defaults = SuiteDefaults::default();

    let make = |parent: Option<uuid::Uuid>, key: &'static str, auto: bool, level: &'static str| {
        let defaults = &defaults;
        async move {
            let mut tx = db.tenant(org_id).await.unwrap();
            let suite = suites::create(
                &mut tx,
                &suites::NewSuite {
                    org_id: Some(org_id),
                    project_id: Some(project_id),
                    target_id: (level == "agent").then_some(target_id),
                    parent_suite_id: parent,
                    level,
                    key,
                    name: key,
                    description: "",
                    defaults,
                    triggers: &[],
                    gate: &json!({}),
                    is_auto_attached: auto,
                    source: "ui",
                },
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            suite
        }
    };

    let inherited = make(None, "inherited", true, "org").await;
    let _standalone = make(None, "standalone", true, "org").await;
    let agent = make(Some(inherited.id), "agent", false, "agent").await;

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let selected = suites::for_target(&mut tx, org_id, project_id, target_id)
            .await
            .unwrap();
        let keys: Vec<&str> = selected.iter().map(|suite| suite.key.as_str()).collect();
        assert!(keys.contains(&"agent"));
        assert!(keys.contains(&"standalone"));
        assert!(!keys.contains(&"inherited"), "an ancestor was run twice");
        assert_eq!(selected.len(), 2);
        assert_eq!(
            suites::ancestors(&mut tx, org_id, agent.id)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    test.drop_db().await;
}

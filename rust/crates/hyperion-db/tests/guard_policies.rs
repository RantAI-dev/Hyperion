//! Guard policies: CRUD, the unique key per project, and tenant isolation under RLS.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::error::DbError;
use hyperion_db::page::PageRequest;
use hyperion_db::repo::guard_policies;
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

async fn create_policy(
    conn: &mut sqlx::PgConnection,
    org_id: uuid::Uuid,
    project_id: uuid::Uuid,
    key: &str,
) -> Result<hyperion_db::models::guard::GuardPolicy, DbError> {
    let checks = json!([
        {"type": "prompt_injection"},
        {"type": "length", "max": 2000}
    ]);
    let redact_kinds = ["email".to_owned()];
    guard_policies::create(
        conn,
        &guard_policies::NewGuardPolicy {
            org_id,
            project_id,
            key,
            name: "Support guard",
            stage: "input",
            checks: &checks,
            redact_kinds: &redact_kinds,
            on_fail: "block",
            is_enabled: true,
        },
    )
    .await
}

#[tokio::test]
async fn create_read_list_update_and_delete_one_policy() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;

    let created = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let created = create_policy(&mut tx, org_id, project_id, "support-input")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        created
    };
    assert_eq!(created.key, "support-input");
    assert_eq!(created.stage, "input");
    assert_eq!(created.redact_kinds, vec!["email"]);
    assert!(created.is_enabled);

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let found = guard_policies::get_by_key(&mut tx, org_id, project_id, "support-input")
            .await
            .unwrap()
            .expect("the key finds the policy");
        assert_eq!(found.id, created.id);
        let page = guard_policies::list(
            &mut tx,
            org_id,
            project_id,
            &PageRequest::clamped(None, None).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(page.data.len(), 1);
        assert!(page.next_cursor.is_none());
        let state = guard_policies::state_by_key(&mut tx, org_id, project_id, "support-input")
            .await
            .unwrap()
            .expect("the cached state resolves");
        assert!(state.is_enabled);
        assert_eq!(state.updated_at, found.updated_at);
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let updated = guard_policies::update(
            &mut tx,
            org_id,
            created.id,
            &guard_policies::GuardPolicyUpdate {
                key: None,
                name: Some("Support input guard"),
                stage: Some("output"),
                checks: None,
                redact_kinds: Some(&["phone".to_owned()]),
                on_fail: Some("flag"),
                is_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.name, "Support input guard");
        assert_eq!(updated.stage, "output");
        assert_eq!(updated.redact_kinds, vec!["phone"]);
        assert_eq!(updated.on_fail, "flag");
        assert!(!updated.is_enabled);
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        guard_policies::delete(&mut tx, org_id, created.id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        assert!(
            guard_policies::get(&mut tx, org_id, created.id)
                .await
                .unwrap()
                .is_none()
        );
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn list_pages_newest_first_with_an_opaque_cursor() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        for key in ["first", "second", "third"] {
            create_policy(&mut tx, org_id, project_id, key)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
    }

    let first = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let page = guard_policies::list(
            &mut tx,
            org_id,
            project_id,
            &PageRequest::clamped(Some(2), None).unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        page
    };
    assert_eq!(first.data.len(), 2);
    assert_eq!(first.data[0].key, "third");
    let cursor = first.next_cursor.expect("a third policy follows");

    let second = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let page = guard_policies::list(
            &mut tx,
            org_id,
            project_id,
            &PageRequest::clamped(Some(2), Some(cursor)).unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        page
    };
    assert_eq!(second.data.len(), 1);
    assert_eq!(second.data[0].key, "first");
    assert!(second.next_cursor.is_none());

    test.drop_db().await;
}

#[tokio::test]
async fn a_key_is_unique_per_project_but_not_across_projects() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;
    let other_project = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let project = hyperion_db::repo::projects::create(
            &mut tx,
            org_id,
            "other",
            "Other",
            None,
            &json!({}),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        project.id
    };

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        create_policy(&mut tx, org_id, project_id, "support-input")
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    {
        // A failed statement aborts its transaction, so the duplicate gets one of its own.
        let mut tx = db.tenant(org_id).await.unwrap();
        let duplicate = create_policy(&mut tx, org_id, project_id, "support-input").await;
        assert!(matches!(duplicate, Err(DbError::Conflict(_))));
    }
    {
        // The same key in another project is a different policy.
        let mut tx = db.tenant(org_id).await.unwrap();
        create_policy(&mut tx, org_id, other_project, "support-input")
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn another_org_cannot_read_or_write_the_policy() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "acme").await;
    let (other_org, _) = seed_org(db, "globex").await;

    let created = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let created = create_policy(&mut tx, org_id, project_id, "support-input")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        created
    };

    {
        let mut tx = db.tenant(other_org).await.unwrap();
        assert!(
            guard_policies::get(&mut tx, other_org, created.id)
                .await
                .unwrap()
                .is_none(),
            "another org read the policy"
        );
        assert!(
            guard_policies::get_by_key(&mut tx, other_org, project_id, "support-input")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            guard_policies::list(
                &mut tx,
                other_org,
                project_id,
                &PageRequest::clamped(None, None).unwrap(),
            )
            .await
            .unwrap()
            .data
            .is_empty()
        );
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn a_project_in_another_org_is_refused_by_the_foreign_key() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "acme").await;
    let (other_org, other_project) = seed_org(db, "globex").await;

    // The row names this org with another tenant's project: the composite key must refuse it.
    let mut tx = db.tenant(org_id).await.unwrap();
    let denied = create_policy(&mut tx, org_id, other_project, "support-input").await;
    assert!(matches!(denied, Err(DbError::NotFound)));
    drop(tx);
    let _ = other_org;

    test.drop_db().await;
}

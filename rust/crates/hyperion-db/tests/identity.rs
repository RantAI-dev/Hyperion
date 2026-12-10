//! Identity, credential and operational repositories: normal paths and the edges that matter.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use chrono::{Duration, Utc};
use hyperion_db::DbError;
use hyperion_db::repo::{
    api_keys, audit, embed_keys, idempotency, memberships, orgs, projects, response_cache, secrets,
    sessions, users,
};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn users_sessions_and_org_memberships() {
    let test = TestDb::new().await;
    let db = &test.db;

    let user = {
        let mut tx = db.system().await.unwrap();
        let user = users::create(&mut tx, "Owner@Example.com", "Owner", "argon2-hash")
            .await
            .unwrap();
        assert_eq!(users::count(&mut tx).await.unwrap(), 1);
        assert!(
            users::by_email(&mut tx, "owner@example.com")
                .await
                .unwrap()
                .is_some()
        );
        assert!(users::by_id(&mut tx, user.id).await.unwrap().is_some());
        let promoted = users::set_instance_admin(&mut tx, user.id, true)
            .await
            .unwrap();
        assert!(promoted.is_instance_admin);
        tx.commit().await.unwrap();
        user
    };

    // The email is unique regardless of case, and the failure is a named conflict.
    {
        let mut tx = db.system().await.unwrap();
        let duplicate = users::create(&mut tx, "OWNER@example.COM", "Copy", "hash").await;
        assert!(matches!(
            duplicate,
            Err(DbError::Conflict(ref name)) if name == "uq_users_email"
        ));
    }

    {
        let mut tx = db.system().await.unwrap();
        let live = sessions::create(
            &mut tx,
            user.id,
            "live-token",
            Utc::now() + Duration::hours(1),
            "test-agent",
        )
        .await
        .unwrap();
        assert!(
            sessions::by_token_hash(&mut tx, "live-token")
                .await
                .unwrap()
                .is_some()
        );
        // An expired session never authenticates and is swept away.
        sessions::create(
            &mut tx,
            user.id,
            "expired-token",
            Utc::now() - Duration::hours(1),
            "",
        )
        .await
        .unwrap();
        assert!(
            sessions::by_token_hash(&mut tx, "expired-token")
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(sessions::delete_expired(&mut tx).await.unwrap(), 1);
        assert!(sessions::delete(&mut tx, live.id).await.unwrap());
        assert!(
            sessions::by_token_hash(&mut tx, "live-token")
                .await
                .unwrap()
                .is_none()
        );
        tx.commit().await.unwrap();
    }

    let org = {
        let mut tx = db.system().await.unwrap();
        let org = orgs::create(&mut tx, "acme", "Acme", Some("ext-acme"))
            .await
            .unwrap();
        assert!(orgs::by_slug(&mut tx, "acme").await.unwrap().is_some());
        assert!(orgs::by_id(&mut tx, org.id).await.unwrap().is_some());
        tx.commit().await.unwrap();
        org
    };

    {
        let mut tx = db.system().await.unwrap();
        memberships::add(&mut tx, org.id, user.id, memberships::OWNER)
            .await
            .unwrap();
        assert_eq!(
            memberships::role_of(&mut tx, org.id, user.id)
                .await
                .unwrap()
                .as_deref(),
            Some("owner")
        );
        let members = memberships::list(&mut tx, org.id).await.unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].email, "Owner@Example.com");
        assert_eq!(members[0].name, "Owner");

        let orgs_for_user = orgs::list_for_user(&mut tx, user.id).await.unwrap();
        assert_eq!(orgs_for_user.len(), 1);
        assert_eq!(orgs_for_user[0].id, org.id);
        assert_eq!(orgs_for_user[0].role, "owner");

        memberships::update_role(&mut tx, org.id, user.id, "member")
            .await
            .unwrap();
        assert_eq!(
            memberships::role_of(&mut tx, org.id, user.id)
                .await
                .unwrap()
                .as_deref(),
            Some("member")
        );
        memberships::remove(&mut tx, org.id, user.id).await.unwrap();
        assert!(
            memberships::role_of(&mut tx, org.id, user.id)
                .await
                .unwrap()
                .is_none()
        );

        // Put the last owner back, then refuse to take the org's only owner away.
        memberships::add(&mut tx, org.id, user.id, memberships::OWNER)
            .await
            .unwrap();
        let refused = memberships::remove(&mut tx, org.id, user.id).await;
        assert!(matches!(
            refused,
            Err(DbError::Conflict(ref name)) if name == "last_owner"
        ));
        assert!(matches!(
            memberships::remove(&mut tx, org.id, Uuid::now_v7()).await,
            Err(DbError::NotFound)
        ));
        tx.commit().await.unwrap();
    }

    // Provisioning by external id updates the same org the second time.
    {
        let mut tx = db.system().await.unwrap();
        let (created, is_new) = orgs::upsert_by_external_id(&mut tx, None, "ext-new", "New", "new")
            .await
            .unwrap();
        assert!(is_new);
        let (updated, is_new) =
            orgs::upsert_by_external_id(&mut tx, None, "ext-new", "New name", "new")
                .await
                .unwrap();
        assert!(!is_new);
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.name, "New name");
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

#[tokio::test]
async fn projects_credentials_secrets_audit_and_caches() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let project = projects::by_slug(&mut tx, org_id, "default")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(project.id, project_id);
        let updated = projects::update(
            &mut tx,
            org_id,
            project_id,
            "Renamed",
            &json!({ "retentionDays": 30 }),
        )
        .await
        .unwrap();
        assert_eq!(updated.name, "Renamed");

        let (created, is_new) =
            projects::upsert_by_external_id(&mut tx, org_id, "ext-project", "Imported", "imported")
                .await
                .unwrap();
        assert!(is_new);
        let (again, is_new) = projects::upsert_by_external_id(
            &mut tx,
            org_id,
            "ext-project",
            "Imported again",
            "imported",
        )
        .await
        .unwrap();
        assert!(!is_new);
        assert_eq!(again.id, created.id);
        assert_eq!(again.name, "Imported again");
        tx.commit().await.unwrap();
    }

    // An org-level key is valid without a project and lists scopes.
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let key = api_keys::create(
            &mut tx,
            &api_keys::NewApiKey {
                org_id,
                project_id: None,
                name: "admin",
                prefix: "hyp_sk_org1",
                key_hash: "org-key-hash",
                scopes: &["admin".to_owned()],
                created_by: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        key
    };
    {
        let mut tx = db.system().await.unwrap();
        let found = api_keys::lookup(&mut tx, "org-key-hash")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.project_id, None);
        assert_eq!(found.org_id, org_id);
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let embed = embed_keys::create(&mut tx, org_id, "host", &[1, 2, 3])
            .await
            .unwrap();
        assert_eq!(embed_keys::list(&mut tx, org_id).await.unwrap().len(), 1);
        let looked_up = embed_keys::lookup(&mut tx, embed.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(looked_up.secret_ciphertext, vec![1, 2, 3]);
        embed_keys::revoke(&mut tx, org_id, embed.id).await.unwrap();
        assert!(
            embed_keys::lookup(&mut tx, embed.id)
                .await
                .unwrap()
                .is_none()
        );

        secrets::upsert(&mut tx, org_id, project_id, "OPENAI_KEY", &[9])
            .await
            .unwrap();
        let replaced = secrets::upsert(&mut tx, org_id, project_id, "OPENAI_KEY", &[10])
            .await
            .unwrap();
        assert_eq!(replaced.name, "OPENAI_KEY");
        let listed = secrets::list(&mut tx, org_id, project_id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            secrets::get_ciphertext(&mut tx, org_id, project_id, "OPENAI_KEY")
                .await
                .unwrap(),
            Some(vec![10])
        );
        assert!(
            secrets::delete(&mut tx, org_id, project_id, "OPENAI_KEY")
                .await
                .unwrap()
        );
        assert!(
            secrets::get_ciphertext(&mut tx, org_id, project_id, "OPENAI_KEY")
                .await
                .unwrap()
                .is_none()
        );
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        audit::record(
            &mut tx,
            &audit::NewAuditEvent {
                org_id,
                project_id: Some(project_id),
                actor_type: "user",
                actor_id: Some("u1"),
                action: "suite.updated",
                resource_type: "suite",
                resource_id: Some("s1"),
                data: &json!({ "revision": 2 }),
            },
        )
        .await
        .unwrap();
        let page = audit::list(
            &mut tx,
            org_id,
            &hyperion_db::page::PageRequest::clamped(None, None).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(page.data.len(), 1);
        assert_eq!(page.data[0].action, "suite.updated");

        assert!(matches!(
            idempotency::begin(&mut tx, org_id, None, None, "key-1", "hash-1")
                .await
                .unwrap(),
            idempotency::Begin::Reserved
        ));
        assert!(
            idempotency::complete(
                &mut tx,
                org_id,
                None,
                None,
                "key-1",
                201,
                &json!({ "id": "a" })
            )
            .await
            .unwrap()
        );
        assert!(matches!(
            idempotency::begin(&mut tx, org_id, None, None, "key-1", "hash-1")
                .await
                .unwrap(),
            idempotency::Begin::Replay { status: 201, .. }
        ));
        assert!(matches!(
            idempotency::begin(&mut tx, org_id, None, None, "key-1", "hash-2")
                .await
                .unwrap(),
            idempotency::Begin::Conflict
        ));

        response_cache::put(&mut tx, org_id, "cache-1", &json!({ "text": "hi" }), 60)
            .await
            .unwrap();
        assert!(
            response_cache::get(&mut tx, org_id, "cache-1")
                .await
                .unwrap()
                .is_some()
        );
        response_cache::put(&mut tx, org_id, "cache-2", &json!({ "text": "old" }), 0)
            .await
            .unwrap();
        assert!(
            response_cache::get(&mut tx, org_id, "cache-2")
                .await
                .unwrap()
                .is_none()
        );
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

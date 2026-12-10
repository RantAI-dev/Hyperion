//! API key lookup before the tenant is known, through the security-definer function.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::repo::api_keys;
use hyperion_db::testing::{TestDb, seed_org};

#[tokio::test]
async fn lookup_from_system_returns_scope_and_revoked_keys_disappear() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, project_id) = seed_org(db, "org").await;

    let key = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let key = api_keys::create(
            &mut tx,
            &api_keys::NewApiKey {
                org_id,
                project_id: Some(project_id),
                name: "ci",
                prefix: "hyp_sk_ab12",
                key_hash: "sha256-of-the-secret",
                scopes: &["read".to_owned(), "ingest".to_owned()],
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
        let found = api_keys::lookup(&mut tx, "sha256-of-the-secret")
            .await
            .unwrap()
            .expect("the key resolves before a tenant is known");
        assert_eq!(found.id, key.id);
        assert_eq!(found.org_id, org_id);
        assert_eq!(found.project_id, Some(project_id));
        assert_eq!(found.scopes, vec!["read", "ingest"]);
        api_keys::touch(&mut tx, found.id).await.unwrap();
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let touched = api_keys::get(&mut tx, org_id, key.id)
            .await
            .unwrap()
            .unwrap();
        assert!(touched.last_used_at.is_some());
        api_keys::revoke(&mut tx, org_id, key.id).await.unwrap();
        tx.commit().await.unwrap();
    }

    {
        let mut tx = db.system().await.unwrap();
        assert!(
            api_keys::lookup(&mut tx, "sha256-of-the-secret")
                .await
                .unwrap()
                .is_none(),
            "a revoked key still authenticates"
        );
    }

    test.drop_db().await;
}

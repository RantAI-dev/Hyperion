//! Embed keys with an origin allowlist: the column added by migration 3 and the repository
//! functions the API reads it through.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::repo::embed_keys;
use hyperion_db::testing::TestDb;

#[tokio::test]
async fn origins_are_stored_and_read_back() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _project_id) = hyperion_db::testing::seed_org(db, "org").await;

    let key = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let key = embed_keys::create_with_origins(
            &mut tx,
            org_id,
            "host",
            &[1, 2, 3],
            &["https://app.example.com".to_owned()],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        key
    };
    assert_eq!(key.allowed_origins, vec!["https://app.example.com"]);

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let found = embed_keys::get(&mut tx, org_id, key.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.allowed_origins, vec!["https://app.example.com"]);
        assert_eq!(embed_keys::list(&mut tx, org_id).await.unwrap().len(), 1);
        tx.commit().await.unwrap();
    }

    // A key made through the older call allows any site.
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        let open = embed_keys::create(&mut tx, org_id, "open", &[4])
            .await
            .unwrap();
        assert!(open.allowed_origins.is_empty());
        tx.commit().await.unwrap();
    }

    test.drop_db().await;
}

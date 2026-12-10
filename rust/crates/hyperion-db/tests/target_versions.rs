//! Target versions under concurrency: numbers are unique, gap-free and in lock order.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::repo::{target_versions, targets};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

#[tokio::test]
async fn twenty_concurrent_publishes_get_versions_1_to_20() {
    let test = TestDb::new().await;
    let db = test.db.clone();
    let (org_id, project_id) = seed_org(&test.db, "org").await;
    let target_id = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let target = targets::create(
            &mut tx,
            &targets::NewTarget {
                org_id,
                project_id,
                key: "bot",
                name: "Bot",
                description: "",
                kind: "openai",
                config: &json!({}),
                is_redteam_allowed: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        target.id
    };

    let mut handles = Vec::new();
    for _ in 0..20 {
        let db = db.clone();
        handles.push(tokio::spawn(async move {
            let prompt_revisions = json!({});
            let tool_set = json!([]);
            let config_override = json!({});
            let metadata = json!({});
            let change_kinds: Vec<String> = Vec::new();
            let mut tx = db.tenant(org_id).await.unwrap();
            let version = target_versions::create(
                &mut tx,
                &target_versions::NewTargetVersion {
                    org_id,
                    project_id,
                    target_id,
                    label: "publish",
                    model: Some("gpt-4.1-mini"),
                    prompt_revisions: &prompt_revisions,
                    tool_set: &tool_set,
                    kb_snapshot_hash: None,
                    change_kinds: &change_kinds,
                    config_override: &config_override,
                    metadata: &metadata,
                },
            )
            .await
            .unwrap()
            .version;
            tx.commit().await.unwrap();
            version
        }));
    }

    let mut versions = Vec::new();
    for handle in handles {
        versions.push(handle.await.unwrap());
    }
    versions.sort_unstable();
    assert_eq!(versions, (1..=20).collect::<Vec<_>>());

    let mut tx = db.tenant(org_id).await.unwrap();
    let latest = target_versions::latest(&mut tx, org_id, target_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(latest.version, 20);
    let previous = target_versions::previous(&mut tx, org_id, target_id, 20)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(previous.version, 19);
    tx.commit().await.unwrap();

    test.drop_db().await;
}

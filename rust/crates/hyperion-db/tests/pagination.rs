//! Keyset pagination over a real table: page sizes, the final cursor, and a bad cursor.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::DbError;
use hyperion_db::page::{PageRequest, build};
use hyperion_db::repo::projects;
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;

#[tokio::test]
async fn pages_of_50_50_20_and_no_final_cursor() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "org").await;

    {
        let mut tx = db.tenant(org_id).await.unwrap();
        // The org seed already made one project, so 119 more make 120 rows in total.
        for index in 0..119 {
            projects::create(
                &mut tx,
                org_id,
                &format!("project-{index:03}"),
                &format!("Project {index}"),
                None,
                &json!({}),
            )
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
    }

    let mut request = PageRequest::clamped(Some(50), None).unwrap();
    let mut sizes = Vec::new();
    let mut seen = std::collections::HashSet::new();
    loop {
        let mut tx = db.tenant(org_id).await.unwrap();
        let page = projects::list(&mut tx, org_id, &request).await.unwrap();
        tx.commit().await.unwrap();
        for project in &page.data {
            assert!(seen.insert(project.id), "a row appeared twice");
        }
        sizes.push(page.data.len());
        match page.next_cursor {
            Some(cursor) => request = PageRequest::clamped(Some(50), Some(cursor)).unwrap(),
            None => break,
        }
    }
    assert_eq!(sizes, vec![50, 50, 20]);
    assert_eq!(seen.len(), 120);

    test.drop_db().await;
}

#[test]
fn a_malformed_cursor_is_invalid() {
    assert!(matches!(
        PageRequest::clamped(Some(10), Some("not-a-cursor".to_owned())),
        Err(DbError::InvalidCursor)
    ));
    assert!(matches!(
        PageRequest::clamped(Some(-5), None),
        Err(DbError::InvalidLimit)
    ));
    assert!(matches!(
        PageRequest::clamped(Some(0), None),
        Err(DbError::InvalidLimit)
    ));
}

#[test]
fn a_limit_over_the_max_is_lowered() {
    let request = PageRequest::clamped(Some(10_000), None).unwrap();
    assert_eq!(request.limit, 200);
    let rows: Vec<u32> = (0..3).collect();
    let page = build(rows, &PageRequest::clamped(Some(2), None).unwrap(), |_| {
        hyperion_db::page::Cursor {
            created_at: chrono::Utc::now(),
            id: uuid::Uuid::now_v7(),
        }
    });
    assert_eq!(page.data.len(), 2);
}

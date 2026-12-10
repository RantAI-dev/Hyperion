//! Idempotency reservations: one winner under a race, replay, hash conflict and abandon.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use hyperion_db::repo::idempotency::{self, Begin};
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

async fn reserve(test: &TestDb, org_id: Uuid, key: &str, hash: &str) -> Begin {
    let mut tx = test.db.tenant(org_id).await.unwrap();
    let begin = idempotency::begin(&mut tx, org_id, None, None, key, hash)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    begin
}

#[tokio::test]
async fn two_concurrent_begins_reserve_exactly_once() {
    let test = TestDb::new().await;
    let (org_id, _) = seed_org(&test.db, "org").await;

    let (first, second) = tokio::join!(
        reserve(&test, org_id, "key-1", "hash-1"),
        reserve(&test, org_id, "key-1", "hash-1")
    );
    let reserved = [
        matches!(&first, Begin::Reserved),
        matches!(&second, Begin::Reserved),
    ]
    .into_iter()
    .filter(|won| *won)
    .count();
    let in_progress = [
        matches!(&first, Begin::InProgress),
        matches!(&second, Begin::InProgress),
    ]
    .into_iter()
    .filter(|waiting| *waiting)
    .count();
    assert_eq!(
        reserved, 1,
        "two callers both believed they reserved the key"
    );
    assert_eq!(
        in_progress, 1,
        "the loser must see the reservation in flight"
    );

    // The winner completes; the next caller replays that response.
    let mut tx = test.db.tenant(org_id).await.unwrap();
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
    tx.commit().await.unwrap();

    match reserve(&test, org_id, "key-1", "hash-1").await {
        Begin::Replay { status, body } => {
            assert_eq!(status, 201);
            assert_eq!(body, json!({ "id": "a" }));
        }
        other => panic!("expected a replay, got {other:?}"),
    }

    test.drop_db().await;
}

#[tokio::test]
async fn another_body_conflicts_and_an_abandoned_key_can_be_retried() {
    let test = TestDb::new().await;
    let (org_id, _) = seed_org(&test.db, "org").await;

    assert!(matches!(
        reserve(&test, org_id, "key-1", "hash-1").await,
        Begin::Reserved
    ));
    assert!(matches!(
        reserve(&test, org_id, "key-1", "hash-2").await,
        Begin::Conflict
    ));

    {
        let mut tx = test.db.tenant(org_id).await.unwrap();
        assert!(
            idempotency::abandon(&mut tx, org_id, None, None, "key-1")
                .await
                .unwrap()
        );
        tx.commit().await.unwrap();
    }

    assert!(matches!(
        reserve(&test, org_id, "key-1", "hash-1").await,
        Begin::Reserved
    ));

    {
        let mut tx = test.db.tenant(org_id).await.unwrap();
        assert!(
            idempotency::complete(
                &mut tx,
                org_id,
                None,
                None,
                "key-1",
                200,
                &json!({ "id": "b" })
            )
            .await
            .unwrap()
        );
        tx.commit().await.unwrap();
    }

    // A completed key is never abandoned or overwritten.
    {
        let mut tx = test.db.tenant(org_id).await.unwrap();
        assert!(
            !idempotency::abandon(&mut tx, org_id, None, None, "key-1")
                .await
                .unwrap()
        );
        assert!(
            !idempotency::complete(
                &mut tx,
                org_id,
                None,
                None,
                "key-1",
                500,
                &json!({ "id": "c" })
            )
            .await
            .unwrap()
        );
        tx.commit().await.unwrap();
    }

    match reserve(&test, org_id, "key-1", "hash-1").await {
        Begin::Replay { status, body } => {
            assert_eq!(status, 200);
            assert_eq!(body, json!({ "id": "b" }));
        }
        other => panic!("expected the first stored response, got {other:?}"),
    }
    assert!(matches!(
        reserve(&test, org_id, "key-1", "hash-2").await,
        Begin::Conflict
    ));

    test.drop_db().await;
}

#[tokio::test]
async fn a_crashed_reservation_is_taken_over_after_ten_minutes() {
    let test = TestDb::new().await;
    let (org_id, _) = seed_org(&test.db, "org").await;

    // Two reservations from handlers that never finished: one is already abandoned, one is not.
    for (key, age) in [("key-stale", "11 minutes"), ("key-fresh", "9 minutes")] {
        let mut tx = test.db.tenant(org_id).await.unwrap();
        sqlx::query(
            "insert into idempotency_keys (id, org_id, key, request_hash, created_at)
             values ($1, $2, $3, $4, now() - $5::interval)",
        )
        .bind(Uuid::now_v7())
        .bind(org_id)
        .bind(key)
        .bind("hash-1")
        .bind(age)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    // The abandoned row admits exactly one new owner even when two requests arrive together.
    let (first, second) = tokio::join!(
        reserve(&test, org_id, "key-stale", "hash-1"),
        reserve(&test, org_id, "key-stale", "hash-1")
    );
    let owned = [&first, &second]
        .into_iter()
        .filter(|begin| matches!(begin, Begin::Reserved))
        .count();
    assert_eq!(owned, 1, "two callers both took over the stale reservation");
    assert!(
        [&first, &second]
            .into_iter()
            .any(|begin| matches!(begin, Begin::InProgress)),
        "the loser must wait on the new owner"
    );

    // The fresh reservation, and a different body on the stale key, still belong to their owner.
    assert!(matches!(
        reserve(&test, org_id, "key-fresh", "hash-1").await,
        Begin::InProgress
    ));
    assert!(matches!(
        reserve(&test, org_id, "key-stale", "hash-2").await,
        Begin::Conflict
    ));

    // The new owner can finish and store its response.
    {
        let mut tx = test.db.tenant(org_id).await.unwrap();
        assert!(
            idempotency::complete(
                &mut tx,
                org_id,
                None,
                None,
                "key-stale",
                200,
                &json!({ "id": "taken" })
            )
            .await
            .unwrap()
        );
        tx.commit().await.unwrap();
    }
    match reserve(&test, org_id, "key-stale", "hash-1").await {
        Begin::Replay { status, body } => {
            assert_eq!(status, 200);
            assert_eq!(body, json!({ "id": "taken" }));
        }
        other => panic!("expected the takeover's response, got {other:?}"),
    }

    test.drop_db().await;
}

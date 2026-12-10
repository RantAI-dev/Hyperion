//! Job queue: claiming, dedupe, back-off and stale requeue.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_db::repo::jobs;
use hyperion_db::testing::{TestDb, seed_org};
use serde_json::json;
use uuid::Uuid;

async fn enqueue(test: &TestDb, org_id: Uuid, dedupe_key: Option<&str>) -> Uuid {
    let mut tx = test.db.tenant(org_id).await.unwrap();
    let id = jobs::enqueue(
        &mut tx,
        &jobs::NewJob {
            org_id,
            project_id: None,
            kind: "eval_run",
            payload: &json!({ "runId": Uuid::now_v7() }),
            dedupe_key,
            run_after: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

#[tokio::test]
async fn concurrent_claims_never_hand_out_the_same_job() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "org").await;
    enqueue(&test, org_id, None).await;
    enqueue(&test, org_id, None).await;

    let kinds = vec!["eval_run".to_owned()];
    let (first, second) = tokio::join!(
        jobs::claim(db, "worker-1", &kinds),
        jobs::claim(db, "worker-2", &kinds)
    );
    let first = first.unwrap().expect("one job for the first worker");
    let second = second.unwrap().expect("one job for the second worker");
    assert_ne!(first.id, second.id);

    // Nothing is left for a third worker.
    assert!(jobs::claim(db, "worker-3", &kinds).await.unwrap().is_none());

    test.drop_db().await;
}

#[tokio::test]
async fn dedupe_returns_the_active_job_and_retry_backs_off() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "org").await;

    let first = enqueue(&test, org_id, Some("run:123")).await;
    let second = enqueue(&test, org_id, Some("run:123")).await;
    assert_eq!(first, second);

    let kinds = vec!["eval_run".to_owned()];
    let claimed = jobs::claim(db, "worker", &kinds).await.unwrap().unwrap();
    assert_eq!(claimed.attempts, 1);

    assert!(
        jobs::fail(db, org_id, claimed.id, "worker", "boom", true)
            .await
            .unwrap()
    );
    let mut tx = db.tenant(org_id).await.unwrap();
    let failed = jobs::get(&mut tx, org_id, claimed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, "queued");
    assert!(failed.run_after > chrono::Utc::now());
    assert!(failed.last_error.as_deref() == Some("boom"));

    test.drop_db().await;
}

#[tokio::test]
async fn a_job_fails_after_max_attempts_and_stale_jobs_return_to_the_queue() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "org").await;
    let kinds = vec!["eval_run".to_owned()];

    // Use max_attempts = 1 so the third attempt is not needed to reach the end.
    let id = enqueue(&test, org_id, None).await;
    let mut tx = db.tenant(org_id).await.unwrap();
    sqlx::query("update jobs set max_attempts = 1 where id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let claimed = jobs::claim(db, "worker", &kinds).await.unwrap().unwrap();
    assert_eq!(claimed.id, id);
    assert!(
        jobs::fail(db, org_id, id, "worker", "boom", true)
            .await
            .unwrap()
    );
    let mut tx = db.tenant(org_id).await.unwrap();
    let failed = jobs::get(&mut tx, org_id, id).await.unwrap().unwrap();
    assert_eq!(failed.status, "failed");

    // A job whose worker died goes back to the queue.
    let stale = enqueue(&test, org_id, None).await;
    let _ = jobs::claim(db, "worker", &kinds).await.unwrap().unwrap();
    let mut tx = db.tenant(org_id).await.unwrap();
    sqlx::query("update jobs set locked_at = now() - interval '1 hour' where id = $1")
        .bind(stale)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let given_up = jobs::requeue_stale(db, 60).await.unwrap();
    assert!(given_up.is_empty(), "a requeued job is not given up");
    let mut tx = db.tenant(org_id).await.unwrap();
    let job = jobs::get(&mut tx, org_id, stale).await.unwrap().unwrap();
    assert_eq!(job.status, "queued");
    assert!(job.locked_at.is_none());

    test.drop_db().await;
}

#[tokio::test]
async fn heartbeat_keeps_a_job_and_requeue_fences_the_old_worker() {
    let test = TestDb::new().await;
    let db = &test.db;
    let (org_id, _) = seed_org(db, "org").await;
    let kinds = vec!["eval_run".to_owned()];

    let id = enqueue(&test, org_id, None).await;
    let claimed = jobs::claim(db, "worker", &kinds).await.unwrap().unwrap();
    assert_eq!(claimed.id, id);

    assert!(jobs::heartbeat(db, org_id, id, "worker").await.unwrap());
    assert!(!jobs::heartbeat(db, org_id, id, "other").await.unwrap());
    assert!(
        jobs::requeue_stale(db, 60).await.unwrap().is_empty(),
        "a heartbeating job was taken away"
    );
    assert!(jobs::heartbeat(db, org_id, id, "worker").await.unwrap());

    // Once the lease really is stale, the job goes back to the queue and the old worker is fenced.
    {
        let mut tx = db.tenant(org_id).await.unwrap();
        sqlx::query("update jobs set locked_at = now() - interval '1 hour' where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    assert!(jobs::requeue_stale(db, 60).await.unwrap().is_empty());
    assert!(!jobs::succeed(db, org_id, id, "worker").await.unwrap());
    let mut tx = db.tenant(org_id).await.unwrap();
    let job = jobs::get(&mut tx, org_id, id).await.unwrap().unwrap();
    assert_eq!(job.status, "queued");

    // A cancelled job stays cancelled even if its old worker reports success.
    let run_id = Uuid::now_v7();
    let cancelled = {
        let mut tx = db.tenant(org_id).await.unwrap();
        let id = jobs::enqueue(
            &mut tx,
            &jobs::NewJob {
                org_id,
                project_id: None,
                kind: "eval_run",
                payload: &json!({ "runId": run_id }),
                dedupe_key: None,
                run_after: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            jobs::cancel_for_run(&mut tx, org_id, run_id).await.unwrap(),
            1
        );
        tx.commit().await.unwrap();
        id
    };
    assert!(
        !jobs::succeed(db, org_id, cancelled, "worker")
            .await
            .unwrap()
    );
    let mut tx = db.tenant(org_id).await.unwrap();
    let job = jobs::get(&mut tx, org_id, cancelled)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, "cancelled");

    test.drop_db().await;
}

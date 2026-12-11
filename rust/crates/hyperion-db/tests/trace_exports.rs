//! Export destinations: the watermark compare-and-set, window reads by `created_at`, and tenant
//! isolation.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

use chrono::{DateTime, TimeDelta, Utc};
use hyperion_db::PageRequest;
use hyperion_db::models::export::TraceExportDestination;
use hyperion_db::repo::trace_exports;
use hyperion_db::testing::{TestDb, seed_org};
use uuid::Uuid;

fn ciphertext(tag: u8) -> Vec<u8> {
    vec![tag; 12 + 16]
}

async fn destination(
    db: &TestDb,
    org: Uuid,
    project: Uuid,
    schedule: &str,
) -> TraceExportDestination {
    let mut tx = db.db.tenant(org).await.unwrap();
    let row = trace_exports::create(
        &mut tx,
        &trace_exports::NewDestination {
            org_id: org,
            project_id: project,
            endpoint: "https://s3.example.com",
            region: "us-east-1",
            bucket: "hyperion-traces",
            prefix: "team-a",
            access_key_id_ciphertext: &ciphertext(1),
            secret_access_key_ciphertext: &ciphertext(2),
            credential_hint: "…WXYZ",
            path_style: true,
            schedule,
            is_enabled: true,
            watermark: "2026-12-11T08:00:00Z".parse().unwrap(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    row
}

#[tokio::test]
async fn a_destination_round_trips_and_updates_without_touching_its_watermark() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let created = destination(&test, org, project, "hourly").await;
    assert_eq!(
        created.watermark,
        "2026-12-11T08:00:00Z".parse::<DateTime<Utc>>().unwrap()
    );
    assert_eq!(created.credential_hint, "…WXYZ");
    assert!(created.last_exported_at.is_none());

    let mut tx = test.db.tenant(org).await.unwrap();
    let updated = trace_exports::update(
        &mut tx,
        org,
        created.id,
        &trace_exports::DestinationUpdate {
            endpoint: "https://r2.example.com",
            region: "auto",
            bucket: "other-bucket",
            prefix: "",
            access_key_id_ciphertext: &ciphertext(3),
            secret_access_key_ciphertext: &ciphertext(4),
            credential_hint: "…ABCD",
            path_style: false,
            schedule: "daily",
            is_enabled: false,
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(updated.bucket, "other-bucket");
    assert_eq!(updated.credential_hint, "…ABCD");
    assert_eq!(updated.schedule, "daily");
    assert!(!updated.is_enabled);
    assert_eq!(updated.watermark, created.watermark);

    let page = trace_exports::list(
        &mut tx,
        org,
        project,
        &PageRequest::clamped(None, None).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(page.data.len(), 1);
    assert!(page.next_cursor.is_none());

    let found = trace_exports::get(&mut tx, org, created.id).await.unwrap();
    assert!(found.is_some());
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn the_watermark_moves_only_for_the_expected_window_and_a_success_clears_the_error() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let created = destination(&test, org, project, "hourly").await;
    let start = created.watermark;
    let end = start + TimeDelta::try_hours(1).unwrap();

    let mut tx = test.db.tenant(org).await.unwrap();
    assert!(
        !trace_exports::mark_exported(
            &mut tx,
            org,
            created.id,
            start + TimeDelta::try_minutes(1).unwrap(),
            end,
            Utc::now()
        )
        .await
        .unwrap(),
        "a different window must not move the watermark"
    );
    tx.commit().await.unwrap();

    let mut tx = test.db.tenant(org).await.unwrap();
    assert!(
        trace_exports::record_error(&mut tx, org, created.id, "The export timed out.")
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let mut tx = test.db.tenant(org).await.unwrap();
    let row = trace_exports::get(&mut tx, org, created.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.last_error.as_deref(), Some("The export timed out."));
    assert_eq!(row.watermark, start);
    tx.commit().await.unwrap();

    let mut tx = test.db.tenant(org).await.unwrap();
    assert!(
        trace_exports::mark_exported(&mut tx, org, created.id, start, end, Utc::now())
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let mut tx = test.db.tenant(org).await.unwrap();
    let row = trace_exports::get(&mut tx, org, created.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.watermark, end);
    assert!(row.last_exported_at.is_some());
    assert!(row.last_error.is_none());
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_window_reads_traces_and_spans_by_created_at_and_nothing_else() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let now = Utc::now();
    let window_start = now - TimeDelta::try_hours(1).unwrap();
    let inside = now - TimeDelta::try_minutes(30).unwrap();
    let outside = now - TimeDelta::try_hours(2).unwrap();
    let mut tx = test.db.tenant(org).await.unwrap();
    for (trace_id, created_at) in [
        ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", inside),
        ("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", outside),
    ] {
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, name, status, started_at, created_at)
             values ($1, $2, $3, $4, 'trace', 'ok', $5, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(project)
        .bind(trace_id)
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "insert into spans
           (id, org_id, project_id, trace_id, span_id, name, status, started_at, created_at)
         values ($1, $2, $3, 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', '1111111111111111',
                 'span', 'ok', $4, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(project)
    .bind(inside)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut tx = test.db.tenant(org).await.unwrap();
    let traces = trace_exports::traces_page(&mut tx, org, project, window_start, now, None, 10)
        .await
        .unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0].trace_id, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let spans = trace_exports::spans_page(&mut tx, org, project, window_start, now, None, 10)
        .await
        .unwrap();
    assert_eq!(spans.len(), 1);
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn another_tenant_cannot_see_a_destination_and_the_scheduler_sees_enabled_projects() {
    let test = TestDb::new().await;
    let (org_a, project_a) = seed_org(&test.db, "org-a").await;
    let (org_b, _project_b) = seed_org(&test.db, "org-b").await;
    let created = destination(&test, org_a, project_a, "hourly").await;

    let mut tx = test.db.tenant(org_b).await.unwrap();
    assert!(
        trace_exports::get(&mut tx, org_b, created.id)
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();

    let mut tx = test.db.system().await.unwrap();
    let projects = trace_exports::projects_with_destinations(&mut tx)
        .await
        .unwrap();
    assert!(projects.contains(&(org_a, project_a)));
    tx.commit().await.unwrap();

    let mut tx = test.db.tenant(org_a).await.unwrap();
    trace_exports::update(
        &mut tx,
        org_a,
        created.id,
        &trace_exports::DestinationUpdate {
            endpoint: "https://s3.example.com",
            region: "us-east-1",
            bucket: "hyperion-traces",
            prefix: "",
            access_key_id_ciphertext: &ciphertext(1),
            secret_access_key_ciphertext: &ciphertext(2),
            credential_hint: "…WXYZ",
            path_style: true,
            schedule: "hourly",
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut tx = test.db.system().await.unwrap();
    let projects = trace_exports::projects_with_destinations(&mut tx)
        .await
        .unwrap();
    assert!(!projects.contains(&(org_a, project_a)));
    tx.commit().await.unwrap();
    test.drop_db().await;
}

#[tokio::test]
async fn a_page_advances_by_created_at_and_id() {
    let test = TestDb::new().await;
    let (org, project) = seed_org(&test.db, "org").await;
    let now = Utc::now();
    let start = now - TimeDelta::try_hours(1).unwrap();
    let mut tx = test.db.tenant(org).await.unwrap();
    for (index, trace_id) in [
        "11111111111111111111111111111111",
        "22222222222222222222222222222222",
        "33333333333333333333333333333333",
    ]
    .iter()
    .enumerate()
    {
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, name, status, started_at, created_at)
             values ($1, $2, $3, $4, 'trace', 'ok', $5, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(project)
        .bind(trace_id)
        .bind(start + TimeDelta::try_minutes(i64::try_from(index).unwrap()).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let mut tx = test.db.tenant(org).await.unwrap();
    let first = trace_exports::traces_page(&mut tx, org, project, start, now, None, 2)
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    let after = first.last().map(|row| (row.created_at, row.id));
    let second = trace_exports::traces_page(&mut tx, org, project, start, now, after, 2)
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert!(
        first.iter().all(|row| row.trace_id != second[0].trace_id),
        "the second page must not repeat a row"
    );
    tx.commit().await.unwrap();
    test.drop_db().await;
}

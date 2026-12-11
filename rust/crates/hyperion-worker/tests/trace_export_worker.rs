//! Scheduled trace export: two windows in order, the watermark, a failed upload, and the bytes a
//! reader gets back.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use std::io::Write;
use std::process::{Command, Stdio};

use chrono::{DateTime, TimeDelta, Timelike, Utc};
use hyperion_worker::{WorkerConfig, schedule};
use serde_json::Value;
use support::Fixture;
use wiremock::matchers::{method, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn config() -> WorkerConfig {
    WorkerConfig::for_test("postgres://unused")
}

/// The existing tests predate the settle lag and deliberately export immediately.
fn config_without_lag() -> WorkerConfig {
    let mut config = config();
    config.trace_export_lag_seconds = 0;
    config
}

fn truncated_hour(now: DateTime<Utc>) -> DateTime<Utc> {
    now.with_minute(0)
        .and_then(|at| at.with_second(0))
        .and_then(|at| at.with_nanosecond(0))
        .unwrap()
}

/// A gzip member read by the system reader, not by the writer's own logic. The member goes through
/// a temporary file: writing a multi-megabyte member to a pipe while the child writes its output
/// to another pipe deadlocks once either buffer fills.
fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut file = tempfile::NamedTempFile::new().expect("a temporary file");
    file.write_all(bytes).expect("write the gzip member");
    let output = Command::new("gzip")
        .arg("-dc")
        .arg(file.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("gzip is installed");
    assert!(
        output.status.success(),
        "gzip refused the member: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn lines(body: &[u8]) -> Vec<Value> {
    let text = String::from_utf8(gunzip(body)).expect("JSON Lines are UTF-8");
    text.lines()
        .map(|line| serde_json::from_str(line).expect("each line is JSON"))
        .collect()
}

/// The object of one window and kind, identified by its path.
fn object(requests: &[wiremock::Request], window: &str, kind: &str) -> Vec<Value> {
    let request = requests
        .iter()
        .find(|request| {
            let path = request.url.path();
            path.contains(&format!("/{kind}/")) && path.ends_with(&format!("/{window}.jsonl.gz"))
        })
        .unwrap_or_else(|| panic!("no {kind} object for window {window}"));
    lines(&request.body)
}

#[tokio::test]
async fn two_windows_export_in_order_and_the_watermark_advances_after_each() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/bucket/project-x/(traces|spans)/dt%3D\d{4}-\d{2}-\d{2}/hour%3D\d{2}/\d{8}T\d{2}\.jsonl\.gz$",
        ))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let now = Utc::now();
    let base = truncated_hour(now - TimeDelta::try_hours(2).unwrap());
    let second = base + TimeDelta::try_hours(1).unwrap();
    let first_trace = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let second_trace = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    fixture
        .trace_at(first_trace, base + TimeDelta::try_minutes(10).unwrap())
        .await;
    fixture
        .trace_at(second_trace, second + TimeDelta::try_minutes(10).unwrap())
        .await;
    fixture
        .span_at(
            first_trace,
            "1111111111111111",
            base + TimeDelta::try_minutes(20).unwrap(),
        )
        .await;
    fixture
        .span_at(
            second_trace,
            "2222222222222222",
            second + TimeDelta::try_minutes(20).unwrap(),
        )
        .await;
    let destination = fixture
        .export_destination(&server.uri(), "bucket", "project-x", "hourly", base)
        .await;

    assert_eq!(
        schedule::enqueue_due_trace_exports(fixture.db(), &config_without_lag())
            .await
            .unwrap(),
        1
    );
    let job = fixture.claim_kind("trace_export").await;
    let worker = fixture.worker();
    worker.handle(&job).await.unwrap();
    hyperion_worker::job_loop::finish_attempt(&worker, &job, Ok(())).await;
    let row = fixture.export_row(destination).await;
    assert_eq!(row.watermark, second);
    assert!(row.last_exported_at.is_some());
    assert!(row.last_error.is_none());

    assert_eq!(
        schedule::enqueue_due_trace_exports(fixture.db(), &config_without_lag())
            .await
            .unwrap(),
        1
    );
    let job = fixture.claim_kind("trace_export").await;
    worker.handle(&job).await.unwrap();
    hyperion_worker::job_loop::finish_attempt(&worker, &job, Ok(())).await;
    let row = fixture.export_row(destination).await;
    assert_eq!(row.watermark, second + TimeDelta::try_hours(1).unwrap());

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 4, "two kinds in each of two windows");
    let first_window = base.format("%Y%m%dT%H").to_string();
    let second_window = second.format("%Y%m%dT%H").to_string();

    let traces = object(&requests, &first_window, "traces");
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0]["traceId"], first_trace);
    assert_eq!(traces[0]["tokensInput"], 0);
    assert!(traces[0]["startedAt"].as_str().unwrap().ends_with(".000Z"));
    let spans = object(&requests, &first_window, "spans");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0]["spanId"], "1111111111111111");

    let traces = object(&requests, &second_window, "traces");
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0]["traceId"], second_trace);
    let spans = object(&requests, &second_window, "spans");
    assert_eq!(spans[0]["spanId"], "2222222222222222");

    // The wire names are the trace API's: camelCase, no snake_case, and no tenant column.
    for line in traces.iter().chain(spans.iter()) {
        let object = line.as_object().unwrap();
        assert!(object.keys().all(|key| !key.contains('_')), "{object:?}");
        assert!(object.get("orgId").is_none());
        assert!(object.get("projectId").is_none());
    }

    fixture.drop().await;
}

#[tokio::test]
async fn a_failed_upload_keeps_the_watermark_and_giving_up_records_a_fixed_error() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/bucket/(traces|spans)/dt%3D\d{4}-\d{2}-\d{2}/hour%3D\d{2}/\d{8}T\d{2}\.jsonl\.gz$",
        ))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let now = Utc::now();
    let base = truncated_hour(now - TimeDelta::try_hours(1).unwrap());
    fixture
        .trace_at(
            "cccccccccccccccccccccccccccccccc",
            base + TimeDelta::try_minutes(5).unwrap(),
        )
        .await;
    let destination = fixture
        .export_destination(&server.uri(), "bucket", "", "hourly", base)
        .await;

    assert_eq!(
        schedule::enqueue_due_trace_exports(fixture.db(), &config_without_lag())
            .await
            .unwrap(),
        1
    );
    fixture
        .sql("update jobs set max_attempts = 1 where kind = 'trace_export'")
        .await;
    let job = fixture.claim_kind("trace_export").await;
    let worker = fixture.worker();
    let error = worker.handle(&job).await.unwrap_err();
    assert_eq!(error.code, "upstream_failed");
    assert!(error.retryable, "a 5xx is worth another attempt");

    hyperion_worker::job_loop::finish_attempt(&worker, &job, Err(error)).await;

    let row = fixture.export_row(destination).await;
    assert_eq!(row.watermark, base, "the failed window is not skipped");
    assert!(row.last_exported_at.is_none());
    assert_eq!(
        row.last_error.as_deref(),
        Some("The storage provider returned an error. Check its status and credentials.")
    );

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let status: String = sqlx::query_scalar("select status from jobs where id = $1")
        .bind(job.id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(status, "failed");
    tx.commit().await.unwrap();

    // The first failed PUT stopped the window before the spans object; no partial window is
    // reported as exported.
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "only the first object was attempted");

    fixture.drop().await;
}

#[tokio::test]
async fn a_window_larger_than_two_parts_uploads_at_least_three_and_reassembles() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    let traces =
        r"^/bucket/project-x/traces/dt%3D\d{4}-\d{2}-\d{2}/hour%3D\d{2}/\d{8}T\d{2}\.jsonl\.gz$";
    let spans =
        r"^/bucket/project-x/spans/dt%3D\d{4}-\d{2}-\d{2}/hour%3D\d{2}/\d{8}T\d{2}\.jsonl\.gz$";
    Mock::given(method("POST"))
        .and(path_regex(traces))
        .and(query_param("uploads", ""))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "<InitiateMultipartUploadResult><UploadId>upload-1</UploadId></InitiateMultipartUploadResult>",
        ))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(traces))
        .and(query_param("uploadId", "upload-1"))
        .respond_with(ResponseTemplate::new(200).insert_header("etag", "\"etag-trace\""))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(traces))
        .and(query_param("uploadId", "upload-1"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(spans))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let now = Utc::now();
    let base = truncated_hour(now - TimeDelta::try_hours(2).unwrap());
    let ids = [
        "dddddddddddddddddddddddddddddddd",
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        "ffffffffffffffffffffffffffffffff",
    ];
    for id in ids {
        fixture
            .trace_at_with_input(
                id,
                base + TimeDelta::try_minutes(10).unwrap(),
                6 * 1024 * 1024,
            )
            .await;
    }
    let destination = fixture
        .export_destination(&server.uri(), "bucket", "project-x", "hourly", base)
        .await;
    assert_eq!(
        schedule::enqueue_due_trace_exports(fixture.db(), &config_without_lag())
            .await
            .unwrap(),
        1
    );
    let job = fixture.claim_kind("trace_export").await;
    let worker = fixture.worker();
    worker.handle(&job).await.unwrap();
    hyperion_worker::job_loop::finish_attempt(&worker, &job, Ok(())).await;

    let requests = server.received_requests().await.unwrap();
    let mut parts: Vec<(usize, Vec<u8>)> = requests
        .iter()
        .filter(|request| {
            request.url.path().contains("/traces/")
                && request
                    .url
                    .query()
                    .is_some_and(|query| query.contains("partNumber="))
        })
        .map(|request| {
            let number = request
                .url
                .query_pairs()
                .find_map(|(name, value)| (name == "partNumber").then(|| value.parse().unwrap()))
                .unwrap();
            (number, request.body.clone())
        })
        .collect();
    assert!(
        parts.len() >= 3,
        "a {} MiB object must use at least three parts, got {}",
        (3 * 6 * 1024 * 1024) / (1024 * 1024),
        parts.len()
    );
    parts.sort_by_key(|(number, _)| *number);
    let concatenated: Vec<u8> = parts
        .iter()
        .flat_map(|(_, body)| body.iter().copied())
        .collect();
    let lines = lines(&concatenated);
    assert_eq!(lines.len(), 3);
    for (line, id) in lines.iter().zip(ids) {
        assert_eq!(line["traceId"], id);
    }

    let row = fixture.export_row(destination).await;
    assert_eq!(row.watermark, base + TimeDelta::try_hours(1).unwrap());
    fixture.drop().await;
}

#[tokio::test]
async fn a_window_is_not_due_until_the_settle_lag_has_passed() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    let now = Utc::now();
    let hour = truncated_hour(now);
    let recent = fixture
        .export_destination(
            &server.uri(),
            "bucket",
            "recent",
            "hourly",
            hour - TimeDelta::try_hours(1).unwrap(),
        )
        .await;
    let settled = fixture
        .export_destination(
            &server.uri(),
            "bucket",
            "settled",
            "hourly",
            hour - TimeDelta::try_hours(2).unwrap(),
        )
        .await;

    let mut config = config();
    config.trace_export_lag_seconds = 3_600;
    assert_eq!(
        schedule::enqueue_due_trace_exports(fixture.db(), &config)
            .await
            .unwrap(),
        1,
        "only the window that ended more than the lag ago is due"
    );
    let jobs = fixture.jobs_of_kind("trace_export").await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].payload["destinationId"], settled.to_string());
    assert_ne!(jobs[0].payload["destinationId"], recent.to_string());
    fixture.drop().await;
}

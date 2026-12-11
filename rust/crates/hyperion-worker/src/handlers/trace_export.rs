//! `trace_export`: one window of stored traces and spans, as two gzip JSON Lines objects in an
//! S3-compatible bucket. The watermark moves only after both objects are written, so a retry never
//! skips the window; the keys are fixed by the window, so a retry never adds a second object.
//!
//! Redaction happens at ingest, before a row is stored. This handler reads stored rows only, so the
//! bytes it exports can never be less redacted than the trace API serves.
use chrono::{DateTime, Utc};
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::trace::{Span, Trace};
use hyperion_db::repo::trace_exports;
use hyperion_providers::s3::{S3Client, S3Config, S3Error};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::error::JobError;
use crate::gzip::gzip;
use crate::payloads;
use crate::worker::Worker;

/// Handles one export window.
///
/// # Errors
/// A missing or disabled destination is a no-op. A storage failure is retryable unless the provider
/// refused the credentials or the request, which another attempt cannot fix.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::trace_export(&job.payload)?;
    let destination = current_destination(worker, job, payload.destination_id).await?;
    let Some(destination) = destination else {
        return Ok(());
    };
    if !destination.is_enabled {
        tracing::info!(
            destination_id = %destination.id,
            "trace export destination is disabled; the window was not written"
        );
        return Ok(());
    }
    if job.project_id != Some(destination.project_id) {
        // The scheduler writes both fields from one row; a mismatch means the job row was altered.
        tracing::warn!(
            destination_id = %destination.id,
            "trace export destination belongs to another project; the window was not written"
        );
        return Ok(());
    }

    let rows = {
        let mut tx = worker.db.tenant(job.org_id).await.map_err(JobError::from)?;
        let traces = trace_exports::traces_in_window(
            &mut tx,
            job.org_id,
            destination.project_id,
            payload.window_start,
            payload.window_end,
        )
        .await
        .map_err(JobError::from)?;
        let spans = trace_exports::spans_in_window(
            &mut tx,
            job.org_id,
            destination.project_id,
            payload.window_start,
            payload.window_end,
        )
        .await
        .map_err(JobError::from)?;
        tx.commit().await.map_err(JobError::from)?;
        (traces, spans)
    };

    let config = config_for(worker, &destination)?;
    worker
        .config
        .egress
        .check_url(&config.endpoint)
        .map_err(|_| {
            JobError::permanent("permission_denied")
                .with_detail("the export endpoint resolves to a blocked address")
        })?;
    let client = S3Client::new(worker.client.clone(), config);

    let (day, hour, window) = window_parts(payload.window_start);
    let trace_key = format!("traces/dt={day}/hour={hour}/{window}.jsonl.gz");
    let span_key = format!("spans/dt={day}/hour={hour}/{window}.jsonl.gz");

    let trace_rows = rows
        .0
        .into_iter()
        .map(TraceRecord::from)
        .collect::<Vec<_>>();
    let span_rows = rows.1.into_iter().map(SpanRecord::from).collect::<Vec<_>>();
    let trace_object = gzip(&json_lines(&trace_rows)?);
    let span_object = gzip(&json_lines(&span_rows)?);

    client
        .put_object_auto(&trace_key, &trace_object, "application/gzip")
        .await
        .map_err(upload_error)?;
    client
        .put_object_auto(&span_key, &span_object, "application/gzip")
        .await
        .map_err(upload_error)?;

    let mut tx = worker.db.tenant(job.org_id).await.map_err(JobError::from)?;
    let moved = trace_exports::mark_exported(
        &mut tx,
        job.org_id,
        destination.id,
        payload.window_start,
        payload.window_end,
        Utc::now(),
    )
    .await
    .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    if !moved {
        // Another worker already advanced past this window. The objects are the same keys, so the
        // write was idempotent; do not move the watermark backwards.
        tracing::warn!(
            destination_id = %destination.id,
            "the export watermark moved before this window finished"
        );
    }
    Ok(())
}

/// Reads the destination in its tenant transaction, so a deleted or foreign row is a no-op.
async fn current_destination(
    worker: &Worker,
    job: &ClaimedJob,
    id: Uuid,
) -> Result<Option<hyperion_db::models::export::TraceExportDestination>, JobError> {
    let mut tx = worker.db.tenant(job.org_id).await.map_err(JobError::from)?;
    let destination = trace_exports::get(&mut tx, job.org_id, id)
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    Ok(destination)
}

fn config_for(
    worker: &Worker,
    destination: &hyperion_db::models::export::TraceExportDestination,
) -> Result<S3Config, JobError> {
    let cipher = worker.cipher()?;
    let access_key_id = cipher
        .decrypt(&destination.access_key_id_ciphertext)
        .map_err(|_| JobError::broken("the export access key could not be decrypted"))?;
    let secret_access_key = cipher
        .decrypt(&destination.secret_access_key_ciphertext)
        .map_err(|_| JobError::broken("the export secret key could not be decrypted"))?;
    let access_key_id = String::from_utf8(access_key_id)
        .map_err(|_| JobError::broken("the export access key is not text"))?;
    let secret_access_key = String::from_utf8(secret_access_key)
        .map_err(|_| JobError::broken("the export secret key is not text"))?;
    Ok(S3Config {
        endpoint: destination.endpoint.clone(),
        region: destination.region.clone(),
        bucket: destination.bucket.clone(),
        prefix: destination.prefix.clone(),
        path_style: destination.path_style,
        credentials: hyperion_providers::s3::Credentials::new(access_key_id, secret_access_key),
    })
}

/// `(dt=YYYY-MM-DD, hour=HH, 20261211T08)` for a window start. The `window` segment is safe in a
/// key and sorts in time order.
fn window_parts(start: DateTime<Utc>) -> (String, String, String) {
    (
        start.format("%Y-%m-%d").to_string(),
        start.format("%H").to_string(),
        start.format("%Y%m%dT%H").to_string(),
    )
}

fn json_lines<T: Serialize>(rows: &[T]) -> Result<Vec<u8>, JobError> {
    let mut out = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut out, row).map_err(|error| {
            JobError::broken(format!("an export row could not be serialized: {error}"))
        })?;
        out.push(b'\n');
    }
    Ok(out)
}

fn upload_error(error: S3Error) -> JobError {
    let detail = error.to_string();
    match error {
        S3Error::Config(message) => JobError::broken(message),
        S3Error::Timeout => JobError::timeout(),
        S3Error::Network(_) => JobError::transient("upstream_failed").with_detail(detail),
        S3Error::Status { status, .. } => {
            if status == 429 || (500..600).contains(&status) {
                JobError::transient("upstream_failed").with_detail(detail)
            } else {
                JobError::permanent("upstream_failed").with_detail(detail)
            }
        }
    }
}

/// A trace line with the exact field names and time format of `GET /v1/projects/{id}/traces`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TraceRecord {
    id: Uuid,
    trace_id: String,
    session_id: Option<String>,
    external_user_id: Option<String>,
    name: String,
    target_key: Option<String>,
    target_version: Option<i32>,
    environment: Option<String>,
    status: String,
    input: Option<String>,
    output: Option<String>,
    model: Option<String>,
    tokens_input: i64,
    tokens_output: i64,
    cost_micro_usd: Option<i64>,
    is_cost_partial: bool,
    span_count: i32,
    tags: Vec<String>,
    metadata: Value,
    run_id: Option<Uuid>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    started_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    ended_at: Option<DateTime<Utc>>,
    duration_ms: Option<i64>,
}

impl From<Trace> for TraceRecord {
    fn from(trace: Trace) -> Self {
        Self {
            id: trace.id,
            trace_id: trace.trace_id,
            session_id: trace.session_id,
            external_user_id: trace.external_user_id,
            name: trace.name,
            target_key: trace.target_key,
            target_version: trace.target_version,
            environment: trace.environment,
            status: trace.status,
            input: trace.input,
            output: trace.output,
            model: trace.model,
            tokens_input: trace.tokens_input,
            tokens_output: trace.tokens_output,
            cost_micro_usd: trace.cost_micro_usd,
            is_cost_partial: trace.is_cost_partial,
            span_count: trace.span_count,
            tags: trace.tags,
            metadata: trace.metadata,
            run_id: trace.run_id,
            started_at: trace.started_at,
            ended_at: trace.ended_at,
            duration_ms: trace.duration_ms,
        }
    }
}

/// A span line with the exact field names of the trace detail API.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpanRecord {
    span_id: String,
    parent_span_id: Option<String>,
    name: String,
    kind: String,
    operation: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    prompt_key: Option<String>,
    prompt_version: Option<i32>,
    status: String,
    status_message: Option<String>,
    input: Option<String>,
    output: Option<String>,
    tokens_input: i64,
    tokens_output: i64,
    cost_micro_usd: Option<i64>,
    attributes: Value,
    events: Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    started_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    ended_at: Option<DateTime<Utc>>,
    duration_ms: Option<i64>,
}

impl From<Span> for SpanRecord {
    fn from(span: Span) -> Self {
        Self {
            span_id: span.span_id,
            parent_span_id: span.parent_span_id,
            name: span.name,
            kind: span.kind,
            operation: span.operation,
            model: span.model,
            provider: span.provider,
            prompt_key: span.prompt_key,
            prompt_version: span.prompt_version,
            status: span.status,
            status_message: span.status_message,
            input: span.input,
            output: span.output,
            tokens_input: span.tokens_input,
            tokens_output: span.tokens_output,
            cost_micro_usd: span.cost_micro_usd,
            attributes: span.attributes,
            events: span.events,
            started_at: span.started_at,
            ended_at: span.ended_at,
            duration_ms: span.duration_ms,
        }
    }
}

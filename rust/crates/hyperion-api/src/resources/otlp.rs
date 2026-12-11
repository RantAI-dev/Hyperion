//! `POST /otlp/v1/traces`: the OTLP/HTTP trace export, decoded, normalised and stored.
//!
//! The API key names the project and needs the `ingest` scope. Spans are upserted by
//! `(project, traceId, spanId)` so a retried export does not duplicate them, and each touched
//! trace's totals are recomputed from all of its stored spans rather than added from the delta.

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hyperion_db::models::trace::Span as SpanRowRecord;
use hyperion_db::repo::{jobs, model_prices, online_evaluators, projects, traces};
use hyperion_ingest::{
    Batch, CostFn, Encoding, IngestError, Limits, RejectReason, SpanRow, TraceDelta,
    decode_with_limits, normalise, trace_model, trace_totals,
};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTracePartialSuccess, ExportTraceServiceResponse,
};
use prost::Message as _;

use crate::auth::Caller;
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::RawBody;
use crate::resources::redaction;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/otlp/v1/traces", post(ingest))
}

/// The model prices a span's cost is computed from.
struct DbPrices<'a> {
    rows: &'a [model_prices::PriceRow],
}

impl CostFn for DbPrices<'_> {
    fn cost_micro_usd(
        &self,
        _provider: Option<&str>,
        model: &str,
        tokens_in: i64,
        tokens_out: i64,
    ) -> Option<i64> {
        let row = self
            .rows
            .iter()
            .filter(|row| model.starts_with(&row.model_prefix))
            .max_by_key(|row| row.model_prefix.len())?;
        let input = u128::try_from(tokens_in.max(0)).unwrap_or_default()
            * u128::try_from(row.input_micro_usd_per_mtok).unwrap_or_default();
        let output = u128::try_from(tokens_out.max(0)).unwrap_or_default()
            * u128::try_from(row.output_micro_usd_per_mtok).unwrap_or_default();
        let micro = (input + output).div_ceil(1_000_000);
        Some(i64::try_from(micro).unwrap_or(i64::MAX))
    }
}

async fn ingest(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
    RawBody(body): RawBody,
) -> ApiResult<Response> {
    let key = caller.api_key().ok_or_else(|| {
        AppError::forbidden().message("OTLP ingest needs a project API key with the ingest scope.")
    })?;
    if !key.scopes.iter().any(|scope| scope == "ingest") {
        return Err(AppError::forbidden().message("This API key does not have the ingest scope."));
    }
    let project_id = key.project_id.ok_or_else(|| {
        AppError::forbidden()
            .message("An org-level API key cannot ingest traces; use a project key.")
    })?;
    let encoding = encoding_of(&headers)?;
    let limits = Limits {
        max_body_bytes: state.config().max_body_bytes,
        ..Limits::default()
    };
    let request = decode_with_limits(&body, encoding, &limits).map_err(|error| match error {
        IngestError::BodyTooLarge => AppError::new(ErrorCode::PayloadTooLarge),
        IngestError::Empty => AppError::new(ErrorCode::InvalidRequest)
            .message("The export contains no resource spans."),
        IngestError::Protobuf(_) | IngestError::Json(_) => AppError::new(ErrorCode::InvalidRequest)
            .message("The body is not a valid OTLP trace export."),
    })?;

    let mut tx = state.db().tenant(key.org_id).await?;
    // Settings are read once, in the same tenant transaction, so the whole export is redacted
    // with one consistent configuration.
    let project = projects::get(&mut tx, key.org_id, project_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let redaction_kinds = redaction::kinds_from(&project);
    let prices = model_prices::list(&mut tx).await?;
    let mut batch = normalise(&request, &limits, &DbPrices { rows: &prices });
    redaction::apply(&mut batch, &redaction_kinds);

    // The trace rows are upserted and locked before any span is written. Two exports of the same
    // trace then serialize: the second cannot recompute totals from a read that misses the first's
    // spans, and exports of different traces do not wait for each other.
    let mut touched = Vec::with_capacity(batch.traces.len());
    for delta in &batch.traces {
        let (_, created) =
            traces::upsert_trace(&mut tx, key.org_id, project_id, &new_delta(delta)).await?;
        traces::lock(&mut tx, key.org_id, project_id, &delta.trace_id).await?;
        touched.push((delta.trace_id.clone(), created));
    }
    for span in &batch.spans {
        traces::upsert_span(&mut tx, key.org_id, project_id, &new_span(span)).await?;
    }

    let has_evaluators = !online_evaluators::list_enabled(&mut tx, key.org_id, project_id)
        .await?
        .is_empty();
    let mut online_jobs = Vec::new();
    for (trace_id, created) in touched {
        let stored = traces::spans(&mut tx, key.org_id, project_id, &trace_id).await?;
        let rows: Vec<SpanRow> = stored.iter().map(ingest_row).collect();
        let totals = trace_totals(&rows);
        let trace = traces::set_totals(
            &mut tx,
            key.org_id,
            project_id,
            &trace_id,
            &traces::TraceTotals {
                tokens_input: totals.tokens_input,
                tokens_output: totals.tokens_output,
                cost_micro_usd: totals.cost_micro_usd,
                is_cost_partial: totals.is_cost_partial,
                span_count: i32::try_from(rows.len()).unwrap_or(i32::MAX),
                model: trace_model(&rows),
            },
        )
        .await?;
        if created && trace.ended_at.is_some() && has_evaluators {
            online_jobs.push(trace.id);
        }
    }
    for row_id in online_jobs {
        let dedupe = format!("online_eval:{row_id}");
        jobs::enqueue(
            &mut tx,
            &jobs::NewJob {
                org_id: key.org_id,
                project_id: Some(project_id),
                kind: "online_eval",
                payload: &serde_json::json!({"traceRowId": row_id}),
                dedupe_key: Some(&dedupe),
                run_after: None,
            },
        )
        .await?;
    }
    tx.commit().await?;

    respond(encoding, &batch)
}

fn encoding_of(headers: &HeaderMap) -> ApiResult<Encoding> {
    let raw = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| {
            AppError::new(ErrorCode::UnsupportedMediaType)
                .message("Send application/x-protobuf or application/json.")
        })?;
    let media = raw.split(';').next().unwrap_or(raw).trim();
    match media {
        "application/x-protobuf" | "application/protobuf" => Ok(Encoding::Protobuf),
        "application/json" => Ok(Encoding::Json),
        _ => Err(AppError::new(ErrorCode::UnsupportedMediaType)
            .message("Send application/x-protobuf or application/json.")),
    }
}

fn new_span(row: &SpanRow) -> traces::NewSpan<'_> {
    traces::NewSpan {
        trace_id: &row.trace_id,
        span_id: &row.span_id,
        parent_span_id: row.parent_span_id.as_deref(),
        name: &row.name,
        kind: row.kind.as_str(),
        operation: row.operation.as_deref(),
        model: row.model.as_deref(),
        provider: row.provider.as_deref(),
        prompt_key: row.prompt_key.as_deref(),
        prompt_version: row.prompt_version,
        status: row.status.as_str(),
        status_message: row.status_message.as_deref(),
        input: row.input.as_deref(),
        output: row.output.as_deref(),
        tokens_input: row.tokens_input,
        tokens_output: row.tokens_output,
        cost_micro_usd: row.cost_micro_usd,
        attributes: &row.attributes,
        events: &row.events,
        started_at: row.started_at,
        ended_at: row.ended_at,
        duration_ms: row.duration_ms,
    }
}

fn new_delta(delta: &TraceDelta) -> traces::NewTraceDelta<'_> {
    traces::NewTraceDelta {
        trace_id: &delta.trace_id,
        has_root_span: delta.has_root_span,
        has_error: delta.has_error,
        name: delta.name.as_deref(),
        input: delta.input.as_deref(),
        input_derived_at: delta.input_derived_at,
        output: delta.output.as_deref(),
        output_derived_at: delta.output_derived_at,
        model: delta.model.as_deref(),
        session_id: delta.session_id.as_deref(),
        external_user_id: delta.external_user_id.as_deref(),
        target_key: delta.target_key.as_deref(),
        target_version: delta.target_version,
        environment: delta.environment.as_deref(),
        tags: &delta.tags,
        run_id: delta.run_id,
        started_at: delta.started_at,
        ended_at: delta.ended_at,
    }
}

fn ingest_row(span: &SpanRowRecord) -> SpanRow {
    SpanRow {
        trace_id: span.trace_id.clone(),
        span_id: span.span_id.clone(),
        parent_span_id: span.parent_span_id.clone(),
        name: span.name.clone(),
        kind: match span.kind.as_str() {
            "server" => hyperion_ingest::SpanKind::Server,
            "client" => hyperion_ingest::SpanKind::Client,
            "producer" => hyperion_ingest::SpanKind::Producer,
            "consumer" => hyperion_ingest::SpanKind::Consumer,
            _ => hyperion_ingest::SpanKind::Internal,
        },
        operation: span.operation.clone(),
        model: span.model.clone(),
        provider: span.provider.clone(),
        prompt_key: span.prompt_key.clone(),
        prompt_version: span.prompt_version,
        status: match span.status.as_str() {
            "ok" => hyperion_ingest::SpanStatus::Ok,
            "error" => hyperion_ingest::SpanStatus::Error,
            _ => hyperion_ingest::SpanStatus::Unset,
        },
        status_message: span.status_message.clone(),
        input: span.input.clone(),
        output: span.output.clone(),
        tokens_input: span.tokens_input,
        tokens_output: span.tokens_output,
        cost_micro_usd: span.cost_micro_usd,
        attributes: span.attributes.clone(),
        events: span.events.clone(),
        started_at: span.started_at,
        ended_at: span.ended_at,
        duration_ms: span.duration_ms,
    }
}

/// The response in the request's encoding, with partial success when spans were dropped.
fn respond(encoding: Encoding, batch: &Batch) -> ApiResult<Response> {
    let partial_success = (!batch.rejected.is_empty()).then(|| ExportTracePartialSuccess {
        rejected_spans: i64::try_from(batch.rejected.len()).unwrap_or(i64::MAX),
        error_message: rejection_message(&batch.rejected),
    });
    let response = ExportTraceServiceResponse { partial_success };
    match encoding {
        Encoding::Protobuf => Ok((
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-protobuf"),
            )],
            response.encode_to_vec(),
        )
            .into_response()),
        Encoding::Json => {
            let body = serde_json::to_vec(&response).map_err(|error| {
                tracing::error!(error = %error, "serialising an OTLP response failed");
                AppError::internal()
            })?;
            Ok((
                StatusCode::OK,
                [(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )],
                body,
            )
                .into_response())
        }
    }
}

/// A short, stable reason list: no span text, no parser message.
fn rejection_message(rejected: &[hyperion_ingest::Rejection]) -> String {
    let mut reasons: Vec<&str> = Vec::new();
    for rejection in rejected {
        let name = reject_name(rejection.reason);
        if !reasons.contains(&name) {
            reasons.push(name);
        }
    }
    format!("some spans were rejected: {}.", reasons.join(", "))
}

const fn reject_name(reason: RejectReason) -> &'static str {
    match reason {
        RejectReason::InvalidTraceId => "invalid_trace_id",
        RejectReason::InvalidSpanId => "invalid_span_id",
        RejectReason::InvalidParentSpanId => "invalid_parent_span_id",
        RejectReason::EndBeforeStart => "end_before_start",
        RejectReason::MissingTimestamp => "missing_timestamp",
        RejectReason::InvalidTime => "invalid_time",
        RejectReason::TooManySpans => "too_many_spans",
        RejectReason::Duplicate => "duplicate",
    }
}

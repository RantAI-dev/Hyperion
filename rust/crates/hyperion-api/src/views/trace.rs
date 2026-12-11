//! Trace, span, feedback and session wire views.

use chrono::{DateTime, Utc};
use hyperion_db::models::trace::{Feedback, Span, Trace, TraceSession};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::views::run::ScoreView;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceView {
    pub id: Uuid,
    pub trace_id: String,
    pub session_id: Option<String>,
    pub external_user_id: Option<String>,
    pub name: String,
    pub target_key: Option<String>,
    pub target_version: Option<i32>,
    pub environment: Option<String>,
    pub status: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub model: Option<String>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// `null` when no span could be priced; `isCostPartial` says the total is a lower bound.
    pub cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
    pub span_count: i32,
    pub tags: Vec<String>,
    pub metadata: Value,
    pub run_id: Option<Uuid>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub started_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
}

impl From<Trace> for TraceView {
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanView {
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub operation: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    /// The prompt this span used, when the app set `hyperion.prompt.key` on it.
    pub prompt_key: Option<String>,
    /// The prompt version this span used, when the app set `hyperion.prompt.version` on it.
    pub prompt_version: Option<i32>,
    pub status: String,
    pub status_message: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// `null` when the span's model has no price row.
    pub cost_micro_usd: Option<i64>,
    pub attributes: Value,
    pub events: Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub started_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
}

impl From<Span> for SpanView {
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackView {
    pub id: Uuid,
    pub trace_id: String,
    pub value: i16,
    pub comment: Option<String>,
    pub external_user_id: Option<String>,
    pub case_id: Option<Uuid>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<Feedback> for FeedbackView {
    fn from(feedback: Feedback) -> Self {
        Self {
            id: feedback.id,
            trace_id: feedback.trace_id,
            value: feedback.value,
            comment: feedback.comment,
            external_user_id: feedback.external_user_id,
            case_id: feedback.case_id,
            created_at: feedback.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceDetailView {
    #[serde(flatten)]
    pub trace: TraceView,
    pub spans: Vec<SpanView>,
    pub scores: Vec<ScoreView>,
    pub feedback: Vec<FeedbackView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub session_id: String,
    pub trace_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub first_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub last_at: DateTime<Utc>,
    pub external_user_id: Option<String>,
    /// Session-level online scores; `null` when the session has none.
    pub score_summary: Option<ScoreSummaryView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreSummaryView {
    pub count: i64,
    pub passed: i64,
}

/// A session's traces in order, plus the scores the conversation earned.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetailView {
    pub data: Vec<TraceView>,
    pub next_cursor: Option<String>,
    pub scores: Vec<ScoreView>,
}

impl From<TraceSession> for SessionView {
    fn from(session: TraceSession) -> Self {
        Self {
            session_id: session.session_id,
            trace_count: session.trace_count,
            first_at: session.first_at,
            last_at: session.last_at,
            external_user_id: session.external_user_id,
            score_summary: session.score_count.map(|count| ScoreSummaryView {
                count,
                passed: session.score_passed.unwrap_or(0),
            }),
        }
    }
}

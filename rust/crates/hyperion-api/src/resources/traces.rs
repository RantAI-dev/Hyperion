//! Production traces: the explorer, one trace with its spans and feedback, sessions, and turning a
//! trace into a suite case.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use hyperion_core::{Assertion, CaseInput, CaseSpec};
use hyperion_db::models::trace::Trace;
use hyperion_db::repo::{cases, scores, suites, traces};
use serde::Deserialize;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{EmbedRoute, Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation, slugify};
use crate::resources::suites::own_suite;
use crate::state::AppState;
use crate::views::run::ScoreView;
use crate::views::suite::CaseView;
use crate::views::trace::{
    FeedbackView, SessionDetailView, SessionView, SpanView, TraceDetailView, TraceView,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/projects/{projectId}/traces", get(list_traces))
        .route(
            "/v1/projects/{projectId}/traces/{traceId}",
            get(get_trace).layer(Extension(EmbedRoute("trace"))),
        )
        .route(
            "/v1/projects/{projectId}/traces/{traceId}/cases",
            post(case_from_trace).layer(Extension(EmbedRoute("trace"))),
        )
        .route("/v1/projects/{projectId}/sessions", get(list_sessions))
        .route(
            "/v1/projects/{projectId}/sessions/{sessionId}",
            get(get_session),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TracePath {
    trace_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionPath {
    session_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TraceFilter {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    target_key: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    from: Option<DateTime<Utc>>,
    #[serde(default)]
    to: Option<DateTime<Utc>>,
    #[serde(default)]
    has_feedback: Option<bool>,
    /// Keeps traces with at least one span that used this prompt.
    #[serde(default)]
    prompt_key: Option<String>,
    /// Narrows that to one version; it needs `promptKey`.
    #[serde(default)]
    prompt_version: Option<i32>,
    /// The traces of one end user, by the id the app sent.
    #[serde(default)]
    external_user_id: Option<String>,
}

/// `assert` is one assertion or an array, so the case editor can send either shape.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Assertions {
    One(Assertion),
    Many(Vec<Assertion>),
}

impl Assertions {
    fn into_vec(self) -> Vec<Assertion> {
        match self {
            Self::One(assertion) => vec![assertion],
            Self::Many(assertions) => assertions,
        }
    }

    fn as_slice(&self) -> &[Assertion] {
        match self {
            Self::One(assertion) => std::slice::from_ref(assertion),
            Self::Many(assertions) => assertions,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewTraceCaseRequest {
    suite_id: Uuid,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    assert: Option<Assertions>,
}

async fn list_traces(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(filter): QueryParams<TraceFilter>,
) -> ApiResult<Json<List<TraceView>>> {
    access.require(Need::Read)?;
    if let Some(status) = filter.status.as_deref()
        && !matches!(status, "ok" | "error")
    {
        return Err(AppError::field("status", "Use ok or error."));
    }
    if filter.prompt_version.is_some_and(|version| version <= 0) {
        return Err(AppError::field(
            "promptVersion",
            "Use a positive integer version.",
        ));
    }
    if filter.prompt_version.is_some() && filter.prompt_key.is_none() {
        return Err(AppError::field(
            "promptVersion",
            "A prompt version needs the prompt key.",
        ));
    }
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let pinned_key = access.pinned_target_key(&mut tx).await?;
    if let (Some(pinned), Some(requested)) = (pinned_key.as_deref(), filter.target_key.as_deref())
        && pinned != requested
    {
        return Err(AppError::not_found());
    }
    let target_key = pinned_key.or(filter.target_key);
    let search = filter.q.as_deref().map(traces::search_pattern);
    let page = traces::list(
        &mut tx,
        access.org_id,
        access.project_id,
        &traces::TraceFilters {
            session_id: filter.session_id.as_deref(),
            target_key: target_key.as_deref(),
            status: filter.status.as_deref(),
            search: search.as_deref(),
            from: filter.from,
            to: filter.to,
            has_feedback: filter.has_feedback.unwrap_or(false),
            prompt_key: filter.prompt_key.as_deref(),
            prompt_version: filter.prompt_version,
            external_user_id: filter.external_user_id.as_deref(),
        },
        &request,
    )
    .await?;
    let data = page.data.into_iter().map(TraceView::from).collect();
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn get_trace(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TracePath>,
) -> ApiResult<Json<TraceDetailView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let trace = resolve_trace(&mut tx, &access, &path.trace_id).await?;
    require_trace_target(&mut tx, &access, &trace).await?;
    let spans = traces::spans(&mut tx, access.org_id, access.project_id, &trace.trace_id).await?;
    let scores = scores::list_for_trace(&mut tx, access.org_id, &trace.trace_id).await?;
    let feedback =
        hyperion_db::repo::feedback::list_for_trace(&mut tx, access.org_id, &trace.trace_id)
            .await?;
    tx.commit().await?;
    Ok(Json(TraceDetailView {
        trace: TraceView::from(trace),
        spans: spans.into_iter().map(SpanView::from).collect(),
        scores: scores.into_iter().map(ScoreView::from).collect(),
        feedback: feedback.into_iter().map(FeedbackView::from).collect(),
    }))
}

async fn list_sessions(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<SessionView>>> {
    access.require(Need::Read)?;
    let limit = i64::from(hyperion_db::PageRequest::clamped(page.limit, None)?.limit);
    let mut tx = state.db().tenant(access.org_id).await?;
    let (rows, next_cursor) = traces::sessions(
        &mut tx,
        access.org_id,
        access.project_id,
        limit,
        page.cursor.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(SessionView::from).collect(),
        next_cursor,
    }))
}

async fn get_session(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SessionPath>,
) -> ApiResult<Json<SessionDetailView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let mut rows =
        traces::list_for_session(&mut tx, access.org_id, access.project_id, &path.session_id)
            .await?;
    if let Some(pinned) = access.pinned_target_key(&mut tx).await? {
        rows.retain(|trace| trace.target_key.as_deref() == Some(pinned.as_str()));
    }
    if rows.is_empty() {
        return Err(AppError::not_found());
    }
    let scores =
        scores::list_for_session(&mut tx, access.org_id, access.project_id, &path.session_id)
            .await?;
    tx.commit().await?;
    Ok(Json(SessionDetailView {
        data: rows.into_iter().map(TraceView::from).collect(),
        next_cursor: None,
        scores: scores.into_iter().map(ScoreView::from).collect(),
    }))
}

async fn case_from_trace(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TracePath>,
    JsonBody(request): JsonBody<NewTraceCaseRequest>,
) -> ApiResult<(StatusCode, Json<CaseView>)> {
    access.require_or_embed(Need::Write, "write_cases")?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let trace = resolve_trace(&mut tx, &access, &path.trace_id).await?;
    require_trace_target(&mut tx, &access, &trace).await?;
    let suite = own_suite(&mut tx, &access, request.suite_id).await?;
    if let Some(target_id) = suite.target_id {
        access.require_target(target_id)?;
    }

    let requested = request.key.unwrap_or_else(|| {
        // A stable, readable key from the trace's name; `unique_key` adds `-2`, `-3` on a clash.
        slugify(if trace.name.trim().is_empty() {
            "from-trace"
        } else {
            &trace.name
        })
    });
    let existing: Vec<String> = cases::list(&mut tx, access.org_id, suite.id, true)
        .await?
        .into_iter()
        .map(|case| case.key)
        .collect();
    let key = unique_key(&requested, &existing);
    let defaults = suites::to_spec(&mut tx, access.org_id, suite.id)
        .await?
        .defaults;
    let mut check = Validation::new();
    if !hyperion_core::suite::is_kebab_key(&key) {
        check.push("/key", "Use lower-case letters, digits and single dashes.");
    }
    if let Some(assertions) = &request.assert {
        common::check_assertions_for_server(
            &mut check,
            "/assert",
            assertions.as_slice(),
            state.config().allow_private_networks,
        );
    }
    let spec = CaseSpec {
        key: key.clone(),
        description: None,
        input: Some(CaseInput::Text(trace.input.clone().unwrap_or_default())),
        simulate: None,
        attack: None,
        vars: Default::default(),
        expected: trace.output.clone(),
        context: Vec::new(),
        assert: request.assert.map(Assertions::into_vec).unwrap_or_default(),
        tags: Vec::new(),
        policy: hyperion_core::CasePolicy::Default,
        trials: None,
        source_trace_id: Some(trace.trace_id.clone()),
    };
    common::check_case(&mut check, "/spec", &spec, &defaults);
    check.finish()?;
    let case =
        cases::create_from_trace(&mut tx, access.org_id, suite.id, &spec, &trace.trace_id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "case.created_from_trace",
        "case",
        Some(&case.id.to_string()),
        &serde_json::json!({"suiteId": suite.id, "traceId": trace.trace_id}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(CaseView::from(case))))
}

/// A key that is free in the suite: the requested one, then `-2`, `-3` … up to 100 tries.
fn unique_key(base: &str, existing: &[String]) -> String {
    if !existing.iter().any(|key| key == base) {
        return base.to_owned();
    }
    for attempt in 2..=100_u32 {
        let candidate = format!("{base}-{attempt}");
        if !existing.iter().any(|key| key == &candidate) {
            return candidate;
        }
    }
    let prefix: String = base.chars().take(40).collect();
    format!("{prefix}-{}", Uuid::now_v7().simple())
}

/// The trace a URL names: its row id or its W3C trace id.
///
/// # Errors
/// `404 not_found` when the trace is not this project's.
pub(crate) async fn resolve_trace(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    reference: &str,
) -> ApiResult<Trace> {
    if let Ok(id) = Uuid::parse_str(reference)
        && let Some(trace) = traces::get(conn, access.org_id, id)
            .await?
            .filter(|trace| trace.project_id == access.project_id)
    {
        return Ok(trace);
    }
    // A W3C id of 32 hex characters also parses as a simple UUID; the row-id lookup above misses
    // and this second read finds the trace.
    traces::by_trace_id(conn, access.org_id, access.project_id, reference)
        .await?
        .ok_or_else(AppError::not_found)
}

/// An embed token pinned to one target sees only traces of that target.
///
/// # Errors
/// `404 not_found` for another target.
pub(crate) async fn require_trace_target(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    trace: &Trace,
) -> ApiResult<()> {
    let Some(pinned) = access.pinned_target_key(conn).await? else {
        return Ok(());
    };
    if trace.target_key.as_deref() == Some(pinned.as_str()) {
        Ok(())
    } else {
        Err(AppError::not_found())
    }
}

//! Feedback on production traces: a thumb, an optional comment, and the work a negative one makes.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Extension, Json, Router};
use hyperion_db::repo::{annotation, feedback, projects, webhooks};
use serde::Deserialize;
use uuid::Uuid;

use crate::access::{EmbedRoute, Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::JsonBody;
use crate::resources::common::{self, Validation};
use crate::resources::redaction;
use crate::resources::traces::{require_trace_target, resolve_trace};
use crate::state::AppState;
use crate::views::trace::FeedbackView;

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/v1/projects/{projectId}/feedback",
        post(create_feedback).layer(Extension(EmbedRoute("feedback"))),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewFeedbackRequest {
    trace_id: String,
    /// `1` for a thumb up, `-1` for a thumb down.
    value: i16,
    #[serde(default)]
    comment: Option<String>,
    #[serde(default)]
    external_user_id: Option<String>,
}

async fn create_feedback(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewFeedbackRequest>,
) -> ApiResult<(StatusCode, Json<FeedbackView>)> {
    access.require_or_embed(Need::Write, "feedback")?;
    let mut check = Validation::new();
    if !matches!(request.value, -1 | 1) {
        check.push("/value", "Use 1 or -1.");
    }
    let mut comment = request.comment.unwrap_or_default().trim().to_owned();
    if comment.chars().count() > 2_000 {
        check.push("/comment", "Use at most 2000 characters.");
    }
    check.finish()?;

    // An embed token speaks for the host's signed-in user; a body value must not impersonate one.
    let external_user_id = match access.caller.embed() {
        Some(embed) => embed.sub.clone(),
        None => request
            .external_user_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty()),
    };

    let mut tx = state.db().tenant(access.org_id).await?;
    let project = projects::get(&mut tx, access.org_id, access.project_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    comment = redaction::redact_text(comment, &redaction::kinds_from(&project));
    let trace = resolve_trace(&mut tx, &access, &request.trace_id).await?;
    require_trace_target(&mut tx, &access, &trace).await?;

    let stored = feedback::create(
        &mut tx,
        &feedback::NewFeedback {
            org_id: access.org_id,
            project_id: access.project_id,
            trace_id: &trace.trace_id,
            value: request.value,
            comment: (!comment.is_empty()).then_some(comment.as_str()),
            external_user_id: external_user_id.as_deref(),
        },
    )
    .await?;

    if stored.value == -1 {
        let queue_id = annotation::default_queue(&mut tx, access.org_id, access.project_id).await?;
        if !annotation::has_open_for_trace(&mut tx, access.org_id, queue_id, &trace.trace_id)
            .await?
        {
            let origin = serde_json::json!({
                "reason": "feedback",
                "feedbackId": stored.id,
            });
            annotation::create_item(
                &mut tx,
                access.org_id,
                queue_id,
                Some(&trace.trace_id),
                None,
                &origin,
            )
            .await?;
        }
    }

    queue_webhooks(
        &mut tx,
        access.org_id,
        access.project_id,
        &stored,
        trace.target_key.as_deref(),
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "feedback.received",
        "feedback",
        Some(&stored.id.to_string()),
        &serde_json::json!({"traceId": trace.trace_id, "value": stored.value}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(FeedbackView::from(stored))))
}

async fn queue_webhooks(
    conn: &mut sqlx::PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    stored: &hyperion_db::models::trace::Feedback,
    target_key: Option<&str>,
) -> ApiResult<()> {
    let data = serde_json::json!({
        "feedbackId": stored.id,
        "traceId": stored.trace_id,
        "value": stored.value,
        "comment": stored.comment,
        "externalUserId": stored.external_user_id,
        "targetKey": target_key,
    });
    webhooks::emit_event(conn, org_id, Some(project_id), "feedback.received", &data).await?;
    Ok(())
}

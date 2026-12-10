//! Annotation queues: claiming the next item, labelling it, or skipping it. Only the reviewer who
//! holds the lease may close an item.
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use hyperion_db::models::library::AnnotationItem;
use hyperion_db::repo::annotation;
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::Validation;
use crate::state::AppState;
use crate::views::library::{AnnotationItemView, AnnotationLabelView, AnnotationQueueView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/annotation-queues",
            get(list_queues).post(create_queue),
        )
        .route(
            "/v1/projects/{projectId}/annotation-queues/{queueId}/next",
            get(next_item),
        )
        .route(
            "/v1/projects/{projectId}/annotation-items/{itemId}/labels",
            post(label_item),
        )
        .route(
            "/v1/projects/{projectId}/annotation-items/{itemId}/skip",
            post(skip_item),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewQueueRequest {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    rubric: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueuePath {
    queue_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemPath {
    item_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LabelRequest {
    values: Value,
    #[serde(default)]
    comment: Option<String>,
}

async fn list_queues(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<AnnotationQueueView>>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = annotation::list_queues(&mut tx, access.org_id, access.project_id, &request).await?;
    let mut data = Vec::with_capacity(page.data.len());
    for queue in page.data {
        let count = annotation::pending_count(&mut tx, access.org_id, queue.id).await?;
        data.push(AnnotationQueueView::new(&queue, count));
    }
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn create_queue(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewQueueRequest>,
) -> ApiResult<(StatusCode, Json<AnnotationQueueView>)> {
    access.require(Need::Write)?;
    let name = request.name.trim().to_owned();
    let description = request.description.unwrap_or_default().trim().to_owned();
    let rubric = rubric_value(request.rubric)?;
    let mut check = Validation::new();
    check.name("name", &name, 200);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let queue = annotation::create_queue(
        &mut tx,
        &annotation::NewQueue {
            org_id: access.org_id,
            project_id: access.project_id,
            name: &name,
            description: &description,
            rubric: &rubric,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(AnnotationQueueView::new(&queue, 0)),
    ))
}

async fn next_item(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<QueuePath>,
) -> ApiResult<Response> {
    access.require(Need::Write)?;
    let user = access.caller.require_user()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let queue = annotation::get_queue(&mut tx, access.org_id, path.queue_id)
        .await?
        .filter(|queue| queue.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    let claimed = annotation::claim_next(&mut tx, access.org_id, queue.id, user.user_id).await?;
    tx.commit().await?;
    Ok(match claimed {
        Some(item) => Json(AnnotationItemView::from(item)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

async fn label_item(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ItemPath>,
    JsonBody(request): JsonBody<LabelRequest>,
) -> ApiResult<Json<AnnotationLabelView>> {
    access.require(Need::Write)?;
    let user = access.caller.require_user()?;
    if !request.values.is_object() {
        return Err(AppError::field("values", "Values is a JSON object."));
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let item = resolve_item(&mut tx, &access, path.item_id).await?;
    ensure_claimer(&item, user.user_id)?;
    let label = annotation::label_claimed(
        &mut tx,
        access.org_id,
        item.queue_id,
        item.id,
        user.user_id,
        &request.values,
        request.comment.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(AnnotationLabelView::from(label)))
}

async fn skip_item(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ItemPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let user = access.caller.require_user()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let item = resolve_item(&mut tx, &access, path.item_id).await?;
    ensure_claimer(&item, user.user_id)?;
    let skipped = annotation::skip_claimed(&mut tx, access.org_id, item.id, user.user_id).await?;
    tx.commit().await?;
    if !skipped {
        return Err(claimed_by_someone_else());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The item, when its queue belongs to the project in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve_item(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<AnnotationItem> {
    let item = annotation::get_item(conn, access.org_id, id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let queue = annotation::get_queue(conn, access.org_id, item.queue_id)
        .await?
        .filter(|queue| queue.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    let _ = queue;
    Ok(item)
}

fn ensure_claimer(item: &AnnotationItem, user: Uuid) -> ApiResult<()> {
    let holds = item.status == "in_progress"
        && item.assigned_to == Some(user)
        && item
            .claim_expires_at
            .is_some_and(|expiry| expiry > Utc::now());
    if holds {
        Ok(())
    } else {
        Err(claimed_by_someone_else())
    }
}

fn claimed_by_someone_else() -> AppError {
    AppError::new(ErrorCode::AnnotationClaimed)
        .message("Claim an item with the queue's next endpoint before closing it.")
}

fn rubric_value(rubric: Option<Value>) -> ApiResult<Value> {
    match rubric.unwrap_or_else(|| Value::Array(Vec::new())) {
        Value::Array(values) => Ok(Value::Array(values)),
        _ => Err(AppError::field("rubric", "Rubric is a list of fields.")),
    }
}

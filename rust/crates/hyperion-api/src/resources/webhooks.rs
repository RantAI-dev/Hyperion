//! Webhooks: an https URL, the events it subscribes to, and a signing secret shown once. A test
//! delivery is a `webhook` job with a `ping` event, not an inline network call.
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hyperion_db::models::monitor::Webhook;
use hyperion_db::repo::{jobs, webhooks};
use hyperion_providers::EgressPolicy;
use serde::Deserialize;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::crypto::random_bytes;
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::Validation;
use crate::state::AppState;
use crate::views::monitor::{WebhookCreatedView, WebhookDeliveryView, WebhookView};

/// The events a webhook or alert channel may subscribe to; docs/api.md, "Webhook events".
pub(crate) const EVENT_TYPES: [&str; 6] = [
    "run.completed",
    "run.regressed",
    "slo.breached",
    "slo.recovered",
    "redteam.finding_found",
    "feedback.received",
];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/webhooks",
            get(list_webhooks).post(create_webhook),
        )
        .route(
            "/v1/projects/{projectId}/webhooks/{webhookId}",
            axum::routing::delete(delete_webhook),
        )
        .route(
            "/v1/projects/{projectId}/webhooks/{webhookId}/test",
            post(test_webhook),
        )
        .route(
            "/v1/projects/{projectId}/webhooks/{webhookId}/deliveries",
            get(list_deliveries),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewWebhookRequest {
    url: String,
    event_types: Vec<String>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebhookPath {
    webhook_id: Uuid,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TestResponse {
    job_id: Uuid,
    event_id: Uuid,
}

async fn list_webhooks(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<WebhookView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = webhooks::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page.data.into_iter().map(WebhookView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn create_webhook(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewWebhookRequest>,
) -> ApiResult<(StatusCode, Json<WebhookCreatedView>)> {
    access.require(Need::Write)?;
    let url = request.url.trim().to_owned();
    let mut check = Validation::new();
    check_url(
        &mut check,
        &url,
        state.config().allow_insecure_webhooks,
        state.config().allow_private_networks,
    );
    if request.event_types.is_empty() {
        check.push("/eventTypes", "Subscribe to at least one event.");
    }
    for (index, event_type) in request.event_types.iter().enumerate() {
        check.one_of(&format!("/eventTypes/{index}"), event_type, &EVENT_TYPES);
    }
    check.finish()?;

    let secret = hex::encode(random_bytes::<32>());
    let ciphertext = state.cipher().encrypt(secret.as_bytes()).map_err(|error| {
        tracing::error!(error = %error, "encrypting a webhook secret failed");
        AppError::internal()
    })?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let webhook = webhooks::create(
        &mut tx,
        &webhooks::NewWebhook {
            org_id: access.org_id,
            project_id: access.project_id,
            url: &url,
            secret_ciphertext: &ciphertext,
            event_types: &request.event_types,
            is_enabled: request.is_enabled.unwrap_or(true),
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(WebhookCreatedView {
            webhook: WebhookView::from(webhook),
            secret,
        }),
    ))
}

async fn delete_webhook(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<WebhookPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let webhook = resolve(&mut tx, &access, path.webhook_id).await?;
    webhooks::delete(&mut tx, access.org_id, webhook.id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_webhook(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<WebhookPath>,
) -> ApiResult<(StatusCode, Json<TestResponse>)> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let webhook = resolve(&mut tx, &access, path.webhook_id).await?;
    let event_id = Uuid::now_v7();
    let dedupe = format!("webhook:{}:{event_id}", webhook.id);
    let job_id = jobs::enqueue(
        &mut tx,
        &jobs::NewJob {
            org_id: access.org_id,
            project_id: Some(access.project_id),
            kind: "webhook",
            payload: &serde_json::json!({
                "webhookId": webhook.id,
                "eventId": event_id,
                "eventType": "ping",
                "data": {},
            }),
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(TestResponse { job_id, event_id }),
    ))
}

async fn list_deliveries(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<WebhookPath>,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<WebhookDeliveryView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let webhook = resolve(&mut tx, &access, path.webhook_id).await?;
    let page = webhooks::deliveries(&mut tx, access.org_id, webhook.id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page
            .data
            .into_iter()
            .map(WebhookDeliveryView::from)
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

/// The webhook a session may change: its project must be the one in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve(conn: &mut PgConnection, access: &ProjectAccess, id: Uuid) -> ApiResult<Webhook> {
    webhooks::get(conn, access.org_id, id)
        .await?
        .filter(|webhook| webhook.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

/// The URL shape a webhook may take. The egress rules are the targets' rules, so an address that
/// is refused as a target is refused here too; the worker resolves it again at delivery, which is
/// what stops a name from rebinding to a blocked address after this check.
fn check_url(check: &mut Validation, url: &str, allow_insecure: bool, allow_private: bool) {
    let lower = url.to_ascii_lowercase();
    let rest = if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else if allow_insecure {
        match lower.strip_prefix("http://") {
            Some(rest) => rest,
            None => {
                check.push("/url", "Use an http:// or https:// URL.");
                return;
            }
        }
    } else {
        check.push("/url", "Use an https:// URL.");
        return;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || url.contains(char::is_whitespace) || host.contains('@') {
        check.push("/url", "Use a URL with a host and no spaces.");
        return;
    }
    let policy = EgressPolicy {
        allow_private_networks: allow_private,
        ..EgressPolicy::default()
    };
    if policy.check_url(url).is_err() {
        check.push(
            "/url",
            "This address is private or is a cloud metadata address. Use a public address.",
        );
    }
}

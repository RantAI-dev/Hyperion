//! Alert channels: a project's Slack incoming webhook or PagerDuty routing key. The destination is
//! a secret, so a create or update takes it, a read shows only a hint, and a test sends one message
//! synchronously and reports the provider's status without its body.
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hyperion_db::models::monitor::AlertChannel;
use hyperion_db::repo::alert_channels;
use hyperion_providers::alerts::{PAGERDUTY_EVENTS, SLACK_TEXT_MAX, escape_slack, truncate_slack};
use hyperion_providers::{AlertClient, AlertEndpoints, EgressPolicy, ProviderError};
use serde::Deserialize;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::resources::webhooks::EVENT_TYPES;
use crate::state::AppState;
use crate::views::monitor::{AlertChannelView, AlertTestView};

const KINDS: [&str; 2] = ["slack", "pagerduty"];

/// A PagerDuty Events API v2 routing key is 32 characters.
const ROUTING_KEY_LENGTH: usize = 32;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/alert-channels",
            get(list_channels).post(create_channel),
        )
        .route(
            "/v1/projects/{projectId}/alert-channels/{channelId}",
            get(get_channel).patch(patch_channel).delete(delete_channel),
        )
        .route(
            "/v1/projects/{projectId}/alert-channels/{channelId}/test",
            post(test_channel),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewAlertChannelRequest {
    kind: String,
    name: String,
    /// The Slack incoming-webhook URL; the secret of a `slack` channel.
    #[serde(default)]
    url: Option<String>,
    /// The PagerDuty routing key; the secret of a `pagerduty` channel.
    #[serde(default)]
    routing_key: Option<String>,
    #[serde(default)]
    region: Option<String>,
    event_types: Vec<String>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AlertChannelPatch {
    #[serde(default)]
    name: Option<String>,
    /// Set to rotate the destination; absent keeps it.
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    routing_key: Option<String>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    event_types: Option<Vec<String>>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlertChannelPath {
    channel_id: Uuid,
}

async fn list_channels(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<AlertChannelView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = alert_channels::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page.data.into_iter().map(AlertChannelView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn get_channel(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<AlertChannelPath>,
) -> ApiResult<Json<AlertChannelView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let channel = resolve(&mut tx, &access, path.channel_id).await?;
    tx.commit().await?;
    Ok(Json(AlertChannelView::from(channel)))
}

async fn create_channel(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewAlertChannelRequest>,
) -> ApiResult<(StatusCode, Json<AlertChannelView>)> {
    access.require(Need::Admin)?;
    let kind = request.kind.trim().to_owned();
    let name = request.name.trim().to_owned();
    let url = request.url.as_deref().map(str::trim);
    let routing_key = request.routing_key.as_deref().map(str::trim);
    let region = request.region.as_deref().map(str::trim);
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    check.one_of("/kind", &kind, &KINDS);
    check_events(&mut check, &kind, &request.event_types);
    check_secret(&mut check, &state, &kind, url, routing_key, region, true);
    check.finish()?;
    // `finish` returned above unless the kind was known and its secret was valid.
    let secret =
        build_secret(&state, &kind, url, routing_key, region)?.ok_or_else(AppError::internal)?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let channel = alert_channels::create(
        &mut tx,
        &alert_channels::NewAlertChannel {
            org_id: access.org_id,
            project_id: access.project_id,
            kind: &kind,
            name: &name,
            target_ciphertext: &secret.ciphertext,
            hint: &secret.hint,
            region: secret.region.as_deref(),
            event_types: &request.event_types,
            is_enabled: request.is_enabled.unwrap_or(true),
        },
    )
    .await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "alert_channel.created",
        "alert_channel",
        Some(&channel.id.to_string()),
        &serde_json::json!({"name": channel.name, "kind": channel.kind}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(AlertChannelView::from(channel))))
}

async fn patch_channel(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<AlertChannelPath>,
    JsonBody(request): JsonBody<AlertChannelPatch>,
) -> ApiResult<Json<AlertChannelView>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let channel = resolve(&mut tx, &access, path.channel_id).await?;
    let kind = channel.kind.clone();
    let name = request
        .name
        .clone()
        .unwrap_or_else(|| channel.name.clone())
        .trim()
        .to_owned();
    let event_types = request
        .event_types
        .clone()
        .unwrap_or_else(|| channel.event_types.clone());
    let url = request.url.as_deref().map(str::trim);
    let routing_key = request.routing_key.as_deref().map(str::trim);
    // A region may only be set on a PagerDuty channel; for one it defaults to the stored value.
    let region = if kind == "pagerduty" {
        request
            .region
            .as_deref()
            .map(str::trim)
            .or(channel.region.as_deref())
    } else {
        request.region.as_deref()
    };
    // Stored on every update: a PagerDuty channel always has one, a Slack channel never does.
    let stored_region = if kind == "pagerduty" {
        Some(region.unwrap_or("us").to_owned())
    } else {
        None
    };
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    check_events(&mut check, &kind, &event_types);
    check_secret(&mut check, &state, &kind, url, routing_key, region, false);
    check.finish()?;
    let rotated = build_secret(&state, &kind, url, routing_key, region)?;
    let updated = alert_channels::update(
        &mut tx,
        access.org_id,
        channel.id,
        &alert_channels::AlertChannelUpdate {
            name: &name,
            target_ciphertext: rotated.as_ref().map(|secret| secret.ciphertext.as_slice()),
            hint: rotated.as_ref().map(|secret| secret.hint.as_str()),
            region: stored_region.as_deref(),
            event_types: &event_types,
            is_enabled: request.is_enabled.unwrap_or(channel.is_enabled),
        },
    )
    .await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "alert_channel.updated",
        "alert_channel",
        Some(&updated.id.to_string()),
        &serde_json::json!({"name": updated.name, "isEnabled": updated.is_enabled}),
    )
    .await?;
    Ok(Json(AlertChannelView::from(updated)))
}

async fn delete_channel(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<AlertChannelPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let channel = resolve(&mut tx, &access, path.channel_id).await?;
    alert_channels::delete(&mut tx, access.org_id, channel.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "alert_channel.deleted",
        "alert_channel",
        Some(&channel.id.to_string()),
        &serde_json::json!({"name": channel.name}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends one message now and reports what the provider answered. A provider that refuses is a
/// `200` with `isAccepted: false`; only a transport failure is an error: a timeout is `504 timeout`
/// and an address the egress rule refuses is `403 permission_denied`. A PagerDuty trigger that is
/// accepted is followed by a resolve with the same key, so a test leaves no open incident.
async fn test_channel(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<AlertChannelPath>,
) -> ApiResult<Json<AlertTestView>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let channel = resolve(&mut tx, &access, path.channel_id).await?;
    tx.commit().await?;
    let destination = state
        .cipher()
        .decrypt(&channel.target_ciphertext)
        .map_err(|error| {
            tracing::error!(channel_id = %channel.id, error = %error, "decrypting an alert destination failed");
            AppError::internal()
        })?;
    let destination = String::from_utf8(destination).map_err(|error| {
        tracing::error!(channel_id = %channel.id, error = %error, "an alert destination is not text");
        AppError::internal()
    })?;
    let delivery = test_message(&state, &channel, &destination);
    let policy = EgressPolicy {
        allow_private_networks: state.config().allow_private_networks,
        max_body_bytes: state.config().max_body_bytes,
    };
    // Built per call: a test runs rarely, and the client must carry the request-time egress rules.
    let client = AlertClient::new(&policy).map_err(|error| {
        tracing::error!(error = %error, "the alert HTTP client could not be built");
        AppError::internal()
    })?;
    let (url, trigger) = delivery.trigger();
    let answer = client
        .post(url, trigger)
        .await
        .map_err(|error| test_failure(&channel, error))?;
    if answer.is_accepted()
        && let Some(resolve) = delivery.resolve()
        && let Err(error) = client.post(url, resolve).await
    {
        // The trigger was accepted: the test's own result is decided, and an incident left open
        // would be worse than a log line saying the cleanup did not send.
        tracing::warn!(channel_id = %channel.id, error = %error, "the test trigger was accepted but its resolve was not sent");
    }
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "alert_channel.tested",
        "alert_channel",
        Some(&channel.id.to_string()),
        &serde_json::json!({"statusCode": answer.status}),
    )
    .await?;
    Ok(Json(AlertTestView {
        is_accepted: answer.is_accepted(),
        status_code: answer.status,
    }))
}

/// The failure a test reports: the status table's answer for each way the call can end. The
/// provider's answer is never an error; this is only a call that did not complete.
fn test_failure(channel: &AlertChannel, error: ProviderError) -> AppError {
    match error {
        ProviderError::Timeout => {
            tracing::warn!(channel_id = %channel.id, "the alert test timed out");
            AppError::new(ErrorCode::Timeout)
        }
        ProviderError::Config(detail) => {
            tracing::warn!(
                channel_id = %channel.id,
                error = %detail,
                "the alert test destination is refused by the egress rule"
            );
            AppError::forbidden().message(
                "This address is not allowed from this server. Set HYPERION_ALLOW_PRIVATE_NETWORKS=true to allow a private one, or use a Slack URL on one of HYPERION_SLACK_WEBHOOK_BASE_URLS.",
            )
        }
        other => {
            tracing::warn!(channel_id = %channel.id, error = %other, "the alert test could not be delivered");
            AppError::new(ErrorCode::UpstreamFailed)
        }
    }
}

/// The messages a test sends. A Slack channel gets one line; a PagerDuty channel gets a trigger and
/// the resolve that closes it, reported on the trigger's answer.
struct TestDelivery {
    url: String,
    trigger: serde_json::Value,
    resolve: Option<serde_json::Value>,
}

impl TestDelivery {
    fn trigger(&self) -> (&str, &serde_json::Value) {
        (&self.url, &self.trigger)
    }

    fn resolve(&self) -> Option<&serde_json::Value> {
        self.resolve.as_ref()
    }
}

/// The one message a test sends: a plain Slack line, or a PagerDuty incident that this same call
/// resolves with the same `dedup_key`, so a test leaves no open incident behind.
fn test_message(state: &AppState, channel: &AlertChannel, destination: &str) -> TestDelivery {
    if channel.kind == "slack" {
        let text = format!("Hyperion test message for {}.", channel.name);
        let text = truncate_slack(&escape_slack(&text), SLACK_TEXT_MAX);
        TestDelivery {
            url: destination.to_owned(),
            trigger: serde_json::json!({"text": text}),
            resolve: None,
        }
    } else {
        let region = channel.region.as_deref().unwrap_or("us");
        let dedup_key = format!("hyperion-test-{}", channel.id);
        TestDelivery {
            url: state.config().alerts.pagerduty_url(region).to_owned(),
            trigger: serde_json::json!({
                "routing_key": destination,
                "event_action": "trigger",
                "dedup_key": dedup_key.clone(),
                "payload": {
                    "summary": format!("Hyperion test alert for {}.", channel.name),
                    "source": "hyperion",
                    "severity": "info",
                    "component": "alert_channel",
                    "group": channel.project_id,
                    "custom_details": {"kind": channel.kind},
                },
            }),
            resolve: Some(serde_json::json!({
                "routing_key": destination,
                "event_action": "resolve",
                "dedup_key": dedup_key,
            })),
        }
    }
}

/// What a role may do is checked by the route; the channel still has to belong to the project in
/// the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or is another project's.
async fn resolve(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<AlertChannel> {
    alert_channels::get(conn, access.org_id, id)
        .await?
        .filter(|channel| channel.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

/// A destination the caller may still be building: the ciphertext to store and the hint to show.
struct Secret {
    ciphertext: Vec<u8>,
    hint: String,
    region: Option<String>,
}

/// A Slack channel takes a URL on an allowed host; a PagerDuty channel takes a 32-character routing
/// key and a region. The other kind's field is refused rather than ignored, so a mistyped body does
/// not silently store nothing.
fn check_secret(
    check: &mut Validation,
    state: &AppState,
    kind: &str,
    url: Option<&str>,
    routing_key: Option<&str>,
    region: Option<&str>,
    required: bool,
) {
    match kind {
        "slack" => {
            if routing_key.is_some() {
                check.push(
                    "/routingKey",
                    "A Slack channel takes a url, not a routing key.",
                );
            }
            if region.is_some() {
                check.push("/region", "Only a PagerDuty channel has a region.");
            }
            match url {
                Some(url) => check_slack_url(check, &state.config().alerts, url),
                None if required => {
                    check.push("/url", "A Slack channel needs its incoming-webhook URL.");
                }
                None => {}
            }
        }
        "pagerduty" => {
            if url.is_some() {
                check.push(
                    "/url",
                    "A PagerDuty channel takes a routing key, not a url.",
                );
            }
            check.one_of("/region", region.unwrap_or("us"), &["us", "eu"]);
            match routing_key {
                Some(key) if key.chars().count() != ROUTING_KEY_LENGTH => check.push(
                    "/routingKey",
                    "Use the 32-character routing key PagerDuty shows for the service.",
                ),
                Some(_) => {}
                None if required => {
                    check.push("/routingKey", "A PagerDuty channel needs its routing key.");
                }
                None => {}
            }
        }
        _ => {}
    }
}

fn check_slack_url(check: &mut Validation, endpoints: &AlertEndpoints, url: &str) {
    if endpoints.slack_base_for(url).is_none() {
        check.push(
            "/url",
            "Use a Slack incoming-webhook URL from one of this instance's allowed hosts.",
        );
    }
}

/// The ciphertext, hint and region for the requested destination, or `None` when the field errors
/// `check_secret` pushed have not been cleared yet.
///
/// # Errors
/// `500 internal` when the destination cannot be encrypted; the cause is logged and never returned.
fn build_secret(
    state: &AppState,
    kind: &str,
    url: Option<&str>,
    routing_key: Option<&str>,
    region: Option<&str>,
) -> ApiResult<Option<Secret>> {
    let (plain, hint, region) = if kind == "slack" {
        let Some(url) = url else {
            return Ok(None);
        };
        let hint = format!("{}/…{}", host_of(url), tail(url, 4));
        (url, hint, None)
    } else {
        let Some(key) = routing_key else {
            return Ok(None);
        };
        (
            key,
            format!("…{}", tail(key, 4)),
            Some(region.unwrap_or("us").to_owned()),
        )
    };
    let ciphertext = state.cipher().encrypt(plain.as_bytes()).map_err(|error| {
        tracing::error!(error = %error, "encrypting an alert channel destination failed");
        AppError::internal()
    })?;
    Ok(Some(Secret {
        ciphertext,
        hint,
        region,
    }))
}

/// The events a channel may subscribe to: every webhook event for Slack, the incident-worthy ones
/// for PagerDuty.
fn check_events(check: &mut Validation, kind: &str, event_types: &[String]) {
    if event_types.is_empty() {
        check.push("/eventTypes", "Subscribe to at least one event.");
        return;
    }
    let allowed: &[&str] = if kind == "pagerduty" {
        &PAGERDUTY_EVENTS
    } else {
        &EVENT_TYPES
    };
    for (index, event_type) in event_types.iter().enumerate() {
        check.one_of(&format!("/eventTypes/{index}"), event_type, allowed);
    }
}

/// `hooks.slack.com` from `https://hooks.slack.com/services/T000/B000/xxxx`.
fn host_of(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The last `count` characters, which never split a multi-byte character.
fn tail(value: &str, count: usize) -> String {
    let mut chars: Vec<char> = value.chars().collect();
    let start = chars.len().saturating_sub(count);
    chars.drain(..start);
    chars.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{host_of, tail};

    #[test]
    fn a_hint_keeps_the_host_and_the_last_four() {
        assert_eq!(
            host_of("https://hooks.slack.com/services/T000/B000/abcd"),
            "hooks.slack.com"
        );
        assert_eq!(
            tail("https://hooks.slack.com/services/T000/B000/abcd", 4),
            "abcd"
        );
        assert_eq!(tail("abc", 4), "abc");
    }
}

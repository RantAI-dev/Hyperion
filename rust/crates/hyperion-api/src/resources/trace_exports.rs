//! Scheduled trace export: one S3-compatible destination per project, admin-only to change, with a
//! test write that reports the provider's status. Credentials are encrypted at rest and never
//! returned; the view carries only what an operator needs to see.
use std::net::IpAddr;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Timelike, Utc};
use hyperion_db::models::export::TraceExportDestination;
use hyperion_db::repo::trace_exports;
use hyperion_providers::s3::{S3Client, S3Config, S3Error, normalize_endpoint};
use hyperion_providers::{EgressPolicy, build_client};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::export::{TraceExportDestinationView, TraceExportTestView};

const SCHEDULES: [&str; 2] = ["hourly", "daily"];
const MAX_BUCKET: usize = 63;
const MAX_REGION: usize = 64;
const MAX_PREFIX: usize = 512;
const MAX_ACCESS_KEY: usize = 128;
const MAX_SECRET_KEY: usize = 256;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/trace-exports",
            get(list_destinations).post(create_destination),
        )
        .route(
            "/v1/projects/{projectId}/trace-exports/{exportId}",
            get(get_destination)
                .patch(update_destination)
                .delete(delete_destination),
        )
        .route(
            "/v1/projects/{projectId}/trace-exports/{exportId}/test",
            post(test_destination),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewDestinationRequest {
    endpoint: String,
    region: String,
    bucket: String,
    #[serde(default)]
    prefix: Option<String>,
    access_key_id: String,
    secret_access_key: String,
    #[serde(default)]
    path_style: Option<bool>,
    schedule: String,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateDestinationRequest {
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    bucket: Option<String>,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    access_key_id: Option<String>,
    #[serde(default)]
    secret_access_key: Option<String>,
    #[serde(default)]
    path_style: Option<bool>,
    #[serde(default)]
    schedule: Option<String>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportPath {
    export_id: Uuid,
}

async fn list_destinations(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<TraceExportDestinationView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = trace_exports::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page
            .data
            .into_iter()
            .map(TraceExportDestinationView::from)
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn get_destination(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ExportPath>,
) -> ApiResult<Json<TraceExportDestinationView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let destination = resolve(&mut tx, &access, path.export_id).await?;
    tx.commit().await?;
    Ok(Json(TraceExportDestinationView::from(destination)))
}

async fn create_destination(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewDestinationRequest>,
) -> ApiResult<(StatusCode, Json<TraceExportDestinationView>)> {
    access.require(Need::Admin)?;
    let endpoint = request.endpoint.trim().to_owned();
    let region = request.region.trim().to_owned();
    let bucket = request.bucket.trim().to_owned();
    let prefix = request
        .prefix
        .as_deref()
        .unwrap_or_default()
        .trim()
        .trim_matches('/')
        .to_owned();
    let mut check = Validation::new();
    let endpoint = check_endpoint(&mut check, &endpoint, state.config().allow_private_networks);
    check_region(&mut check, &region);
    check_bucket(&mut check, &bucket);
    check_prefix(&mut check, &prefix);
    check.one_of("/schedule", &request.schedule, &SCHEDULES);
    check_credential(
        &mut check,
        "/accessKeyId",
        &request.access_key_id,
        MAX_ACCESS_KEY,
    );
    check_credential(
        &mut check,
        "/secretAccessKey",
        &request.secret_access_key,
        MAX_SECRET_KEY,
    );
    check.finish()?;
    let endpoint = endpoint.unwrap_or(endpoint_of(&request.endpoint));

    let access_ciphertext = encrypt(&state, request.access_key_id.as_bytes())?;
    let secret_ciphertext = encrypt(&state, request.secret_access_key.as_bytes())?;
    let credential_hint = credential_hint(&request.access_key_id);
    let watermark = first_window(request.schedule.as_str(), Utc::now());
    let mut tx = state.db().tenant(access.org_id).await?;
    let destination = trace_exports::create(
        &mut tx,
        &trace_exports::NewDestination {
            org_id: access.org_id,
            project_id: access.project_id,
            endpoint: &endpoint,
            region: &region,
            bucket: &bucket,
            prefix: &prefix,
            access_key_id_ciphertext: &access_ciphertext,
            secret_access_key_ciphertext: &secret_ciphertext,
            credential_hint: &credential_hint,
            path_style: request.path_style.unwrap_or(false),
            schedule: &request.schedule,
            is_enabled: request.is_enabled.unwrap_or(true),
            watermark,
        },
    )
    .await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "trace_export.created",
        "trace_export",
        Some(&destination.id.to_string()),
        &json!({
            "endpoint": destination.endpoint,
            "bucket": destination.bucket,
            "schedule": destination.schedule,
        }),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(TraceExportDestinationView::from(destination)),
    ))
}

async fn update_destination(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ExportPath>,
    JsonBody(request): JsonBody<UpdateDestinationRequest>,
) -> ApiResult<Json<TraceExportDestinationView>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let existing = resolve(&mut tx, &access, path.export_id).await?;
    let endpoint = request
        .endpoint
        .as_deref()
        .unwrap_or(&existing.endpoint)
        .trim()
        .to_owned();
    let region = request
        .region
        .as_deref()
        .unwrap_or(&existing.region)
        .trim()
        .to_owned();
    let bucket = request
        .bucket
        .as_deref()
        .unwrap_or(&existing.bucket)
        .trim()
        .to_owned();
    let prefix = request
        .prefix
        .as_deref()
        .unwrap_or(&existing.prefix)
        .trim()
        .trim_matches('/')
        .to_owned();
    let schedule = request
        .schedule
        .as_deref()
        .unwrap_or(&existing.schedule)
        .to_owned();
    let mut check = Validation::new();
    let endpoint = check_endpoint(&mut check, &endpoint, state.config().allow_private_networks);
    check_region(&mut check, &region);
    check_bucket(&mut check, &bucket);
    check_prefix(&mut check, &prefix);
    check.one_of("/schedule", &schedule, &SCHEDULES);

    let (access_ciphertext, secret_ciphertext, credential_hint) = match (
        request.access_key_id.as_deref(),
        request.secret_access_key.as_deref(),
    ) {
        (Some(access_key_id), Some(secret_access_key)) => {
            check_credential(&mut check, "/accessKeyId", access_key_id, MAX_ACCESS_KEY);
            check_credential(
                &mut check,
                "/secretAccessKey",
                secret_access_key,
                MAX_SECRET_KEY,
            );
            (
                encrypt(&state, access_key_id.as_bytes())?,
                encrypt(&state, secret_access_key.as_bytes())?,
                credential_hint(access_key_id),
            )
        }
        (None, None) => (
            existing.access_key_id_ciphertext.clone(),
            existing.secret_access_key_ciphertext.clone(),
            existing.credential_hint.clone(),
        ),
        (Some(_), None) => {
            check.push(
                "/secretAccessKey",
                "Provide both accessKeyId and secretAccessKey, or neither.",
            );
            (Vec::new(), Vec::new(), String::new())
        }
        (None, Some(_)) => {
            check.push(
                "/accessKeyId",
                "Provide both accessKeyId and secretAccessKey, or neither.",
            );
            (Vec::new(), Vec::new(), String::new())
        }
    };
    check.finish()?;
    let endpoint = endpoint.unwrap_or(endpoint_of(&existing.endpoint));

    let destination = trace_exports::update(
        &mut tx,
        access.org_id,
        existing.id,
        &trace_exports::DestinationUpdate {
            endpoint: &endpoint,
            region: &region,
            bucket: &bucket,
            prefix: &prefix,
            access_key_id_ciphertext: &access_ciphertext,
            secret_access_key_ciphertext: &secret_ciphertext,
            credential_hint: &credential_hint,
            path_style: request.path_style.unwrap_or(existing.path_style),
            schedule: &schedule,
            is_enabled: request.is_enabled.unwrap_or(existing.is_enabled),
        },
    )
    .await?
    .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "trace_export.updated",
        "trace_export",
        Some(&destination.id.to_string()),
        &json!({
            "endpoint": destination.endpoint,
            "bucket": destination.bucket,
            "schedule": destination.schedule,
            "isEnabled": destination.is_enabled,
        }),
    )
    .await?;
    Ok(Json(TraceExportDestinationView::from(destination)))
}

async fn delete_destination(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ExportPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let destination = resolve(&mut tx, &access, path.export_id).await?;
    trace_exports::delete(&mut tx, access.org_id, destination.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "trace_export.deleted",
        "trace_export",
        Some(&destination.id.to_string()),
        &json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_destination(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ExportPath>,
) -> ApiResult<Json<TraceExportTestView>> {
    access.require(Need::Admin)?;
    let destination = {
        let mut tx = state.db().tenant(access.org_id).await?;
        let destination = resolve(&mut tx, &access, path.export_id).await?;
        tx.commit().await?;
        destination
    };
    let config = config_for(&state, &destination)?;
    let policy = EgressPolicy {
        allow_private_networks: state.config().allow_private_networks,
        ..EgressPolicy::default()
    };
    policy.check_url(&config.endpoint).map_err(|_| {
        AppError::forbidden().message("This storage address is blocked by the egress rules.")
    })?;
    let client = build_client(&policy).map_err(|_| AppError::internal())?;
    let s3 = S3Client::new(client, config);

    let key = format!("_hyperion-test/{}.json", Uuid::now_v7());
    let body = br#"{"source":"hyperion","test":true}"#;
    let status = s3
        .put_object(&key, body, "application/json")
        .await
        .map_err(s3_error)?;
    s3.delete_object(&key).await.map_err(s3_error)?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "trace_export.tested",
        "trace_export",
        Some(&destination.id.to_string()),
        &json!({"isOk": true, "providerStatus": status}),
    )
    .await?;
    Ok(Json(TraceExportTestView {
        is_ok: true,
        status,
    }))
}

/// The destination a session may change: it must belong to the project in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<TraceExportDestination> {
    trace_exports::get(conn, access.org_id, id)
        .await?
        .filter(|destination| destination.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

fn config_for(state: &AppState, destination: &TraceExportDestination) -> ApiResult<S3Config> {
    let cipher = state.cipher();
    let access_key_id = cipher
        .decrypt(&destination.access_key_id_ciphertext)
        .map_err(|error| {
            tracing::error!(error = %error, "decrypting an export access key failed");
            AppError::internal()
        })?;
    let secret_access_key = cipher
        .decrypt(&destination.secret_access_key_ciphertext)
        .map_err(|error| {
            tracing::error!(error = %error, "decrypting an export secret key failed");
            AppError::internal()
        })?;
    let access_key_id = String::from_utf8(access_key_id).map_err(|_| AppError::internal())?;
    let secret_access_key =
        String::from_utf8(secret_access_key).map_err(|_| AppError::internal())?;
    Ok(S3Config {
        endpoint: destination.endpoint.clone(),
        region: destination.region.clone(),
        bucket: destination.bucket.clone(),
        prefix: destination.prefix.clone(),
        path_style: destination.path_style,
        credentials: hyperion_providers::s3::Credentials::new(access_key_id, secret_access_key),
    })
}

fn encrypt(state: &AppState, plaintext: &[u8]) -> ApiResult<Vec<u8>> {
    state.cipher().encrypt(plaintext).map_err(|error| {
        tracing::error!(error = %error, "encrypting an export credential failed");
        AppError::internal()
    })
}

fn s3_error(error: S3Error) -> AppError {
    tracing::warn!(error = %error, "trace export test write failed");
    match error {
        S3Error::Config(_) => AppError::internal(),
        S3Error::Timeout => AppError::new(ErrorCode::Timeout),
        S3Error::Network(_) => AppError::new(ErrorCode::UpstreamFailed),
        S3Error::Status { status, .. } => {
            AppError::new(ErrorCode::UpstreamFailed).details(json!({"providerStatus": status}))
        }
    }
}

/// The bucket and endpoint rules an S3-compatible service accepts. `endpoint` is returned
/// normalised (no trailing slash) when valid.
fn check_endpoint(check: &mut Validation, endpoint: &str, allow_private: bool) -> Option<String> {
    match normalize_endpoint(endpoint, allow_private) {
        Ok(endpoint) => Some(endpoint),
        Err(message) => {
            check.push("/endpoint", message);
            None
        }
    }
}

fn check_region(check: &mut Validation, region: &str) {
    let valid = !region.is_empty()
        && region.len() <= MAX_REGION
        && region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !valid {
        check.push(
            "/region",
            "Use a lower-case region such as us-east-1, or auto for R2.",
        );
    }
}

fn check_bucket(check: &mut Validation, bucket: &str) {
    let valid = (3..=MAX_BUCKET).contains(&bucket.len())
        && bucket.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
        })
        && bucket
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bucket
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && !bucket.contains("..")
        && !bucket.starts_with("xn--")
        && !bucket.ends_with("-s3alias")
        && bucket.parse::<IpAddr>().is_err();
    if !valid {
        check.push(
            "/bucket",
            "Use an S3 bucket name: 3 to 63 lower-case letters, digits, dots or hyphens.",
        );
    }
}

fn check_prefix(check: &mut Validation, prefix: &str) {
    if prefix.len() > MAX_PREFIX {
        check.push("/prefix", "Use at most 512 characters.");
        return;
    }
    let valid = prefix.is_empty()
        || prefix.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        });
    if !valid {
        check.push(
            "/prefix",
            "Use letters, digits, dots, hyphens, underscores and single slashes, without . or .. segments.",
        );
    }
}

fn check_credential(check: &mut Validation, field: &str, value: &str, max: usize) {
    let valid = !value.is_empty()
        && value.len() <= max
        && value.bytes().all(|byte| byte.is_ascii_graphic());
    if !valid {
        check.push(
            field,
            &format!("Use 1 to {max} visible characters, with no spaces."),
        );
    }
}

/// The access key id's last four characters as `"…WXYZ"`, written at save time so a read path
/// never decrypts the ciphertext to show which pair is stored.
fn credential_hint(access_key_id: &str) -> String {
    let count = access_key_id.chars().count();
    let tail: String = access_key_id
        .chars()
        .skip(count.saturating_sub(4))
        .collect();
    format!("…{tail}")
}

/// The start of the first window: the current hour or day, so a destination never asks for the
/// partial interval it was created in.
fn first_window(schedule: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    if schedule == "daily" {
        let date = now.date_naive();
        date.and_hms_opt(0, 0, 0)
            .map(|naive| DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc))
            .unwrap_or(now)
    } else {
        now.with_minute(0)
            .and_then(|at| at.with_second(0))
            .and_then(|at| at.with_nanosecond(0))
            .unwrap_or(now)
    }
}

/// The normalised endpoint of a row that was valid when it was written.
fn endpoint_of(endpoint: &str) -> String {
    endpoint.trim_end_matches('/').to_owned()
}

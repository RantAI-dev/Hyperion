//! Project secrets: values are write-only, encrypted at rest, and never returned or logged.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use hyperion_db::repo::secrets;
use serde::Deserialize;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::identity::SecretView;

const MAX_VALUE_BYTES: usize = 65_536;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/projects/{projectId}/secrets", get(list_secrets))
        .route(
            "/v1/projects/{projectId}/secrets/{name}",
            put(put_secret).delete(delete_secret),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetSecretRequest {
    value: String,
}

#[derive(Debug, Deserialize)]
struct SecretPath {
    name: String,
}

async fn list_secrets(
    State(state): State<AppState>,
    access: ProjectAccess,
) -> ApiResult<Json<List<SecretView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let rows = secrets::list(&mut tx, access.org_id, access.project_id).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(SecretView::from).collect(),
        next_cursor: None,
    }))
}

async fn put_secret(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SecretPath>,
    JsonBody(request): JsonBody<SetSecretRequest>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut check = Validation::new();
    check_secret_name(&mut check, &path.name);
    if request.value.is_empty() {
        check.push("/value", "A secret needs a value.");
    } else if request.value.len() > MAX_VALUE_BYTES {
        check.push("/value", &format!("Use at most {MAX_VALUE_BYTES} bytes."));
    }
    check.finish()?;

    let ciphertext = state
        .cipher()
        .encrypt(request.value.as_bytes())
        .map_err(|error| {
            tracing::error!(error = %error, "encrypting a secret failed");
            AppError::internal()
        })?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let secret = secrets::upsert(
        &mut tx,
        access.org_id,
        access.project_id,
        &path.name,
        &ciphertext,
    )
    .await?;
    tx.commit().await?;

    // The value never reaches an audit event, a log line or a response.
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "secret.set",
        "secret",
        Some(&secret.name),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_secret(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SecretPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let deleted = secrets::delete(&mut tx, access.org_id, access.project_id, &path.name).await?;
    tx.commit().await?;
    if !deleted {
        return Err(AppError::not_found());
    }
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "secret.deleted",
        "secret",
        Some(&path.name),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn check_secret_name(check: &mut Validation, name: &str) {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    if !valid {
        check.push(
            "name",
            "Use upper-case letters, digits and underscores, starting with a letter.",
        );
    }
}

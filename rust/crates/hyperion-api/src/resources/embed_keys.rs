//! Embed keys: the secret a host product signs `<hyperion-*>` tokens with, and the sites allowed
//! to use it.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::repo::embed_keys;
use serde::Deserialize;
use uuid::Uuid;

use crate::access::{Need, OrgAccess};
use crate::crypto::random_base62;
use crate::error::ApiResult;
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation, is_origin};
use crate::state::AppState;
use crate::views::identity::{EmbedKeyCreatedView, EmbedKeyView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/orgs/{orgId}/embed-keys",
            get(list_keys).post(create_key),
        )
        .route(
            "/v1/orgs/{orgId}/embed-keys/{id}",
            axum::routing::delete(revoke_key),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewEmbedKeyRequest {
    name: String,
    #[serde(default)]
    allowed_origins: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct EmbedKeyPath {
    id: Uuid,
}

async fn list_keys(
    State(state): State<AppState>,
    access: OrgAccess,
) -> ApiResult<Json<List<EmbedKeyView>>> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let keys = embed_keys::list(&mut tx, access.org_id).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: keys.into_iter().map(EmbedKeyView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_key(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<NewEmbedKeyRequest>,
) -> ApiResult<(StatusCode, Json<EmbedKeyCreatedView>)> {
    access.require(Need::Admin)?;
    let name = request.name.trim().to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 100);
    for (index, origin) in request.allowed_origins.iter().enumerate() {
        if !is_origin(origin) {
            check.push(
                &format!("/allowedOrigins/{index}"),
                "Use scheme://host[:port] with no path.",
            );
        }
    }
    check.finish()?;

    // 32 bytes of randomness, written as base62: the HMAC key of every token this key signs.
    let secret = random_base62(43);
    let ciphertext = state.cipher().encrypt(secret.as_bytes()).map_err(|error| {
        tracing::error!(error = %error, "encrypting an embed secret failed");
        crate::error::AppError::internal()
    })?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let key = embed_keys::create_with_origins(
        &mut tx,
        access.org_id,
        &name,
        &ciphertext,
        &request.allowed_origins,
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "embed_key.created",
        "embed_key",
        Some(&key.id.to_string()),
        &serde_json::json!({"name": key.name, "allowedOrigins": key.allowed_origins}),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(EmbedKeyCreatedView {
            embed_key: EmbedKeyView::from(key),
            secret,
        }),
    ))
}

async fn revoke_key(
    State(state): State<AppState>,
    access: OrgAccess,
    PathParams(path): PathParams<EmbedKeyPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Admin)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let key = embed_keys::revoke(&mut tx, access.org_id, path.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "embed_key.revoked",
        "embed_key",
        Some(&key.id.to_string()),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

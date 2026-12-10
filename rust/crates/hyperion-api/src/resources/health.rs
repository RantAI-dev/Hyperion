//! Liveness and readiness. None of these needs credentials and none is versioned.
//!
//! `/healthz` and `/readyz` are what a container or a load balancer probes: liveness answers
//! without touching the database, readiness answers `503` with the standard error body while
//! Postgres is unreachable.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

use crate::error::AppError;
use crate::error_codes::ErrorCode;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/healthz", get(health))
        .route("/readyz", get(readyz))
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok"}))
}

async fn ready(State(state): State<AppState>) -> Response {
    if state.db().ready().await {
        (
            StatusCode::OK,
            Json(json!({"status": "ok", "checks": {"postgres": "ok"}})),
        )
            .into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"status": "degraded", "checks": {"postgres": "failed"}})),
        )
            .into_response()
    }
}

/// Readiness: the one error body a probe and a client both know how to read.
async fn readyz(State(state): State<AppState>) -> Response {
    if state.db().ready().await {
        (StatusCode::OK, Json(json!({"status": "ok"}))).into_response()
    } else {
        tracing::warn!("readiness probe failed: postgres did not answer");
        AppError::new(ErrorCode::Unavailable)
            .retry_after(5)
            .into_response()
    }
}

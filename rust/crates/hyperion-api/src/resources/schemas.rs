//! The suite JSON Schema, embedded at build time so a checkout without the web build still serves
//! it. Public: the schema describes the format, not a tenant.

use axum::Router;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/schemas/suite", get(suite_schema))
}

const SUITE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../schemas/suite.schema.json"
));

async fn suite_schema() -> Response {
    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/schema+json"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            ),
        ],
        SUITE_SCHEMA,
    )
        .into_response()
}

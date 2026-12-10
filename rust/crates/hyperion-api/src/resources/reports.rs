//! The two report formats a CI job downloads for one run: standalone HTML and JUnit XML.

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hyperion_eval::report::{html, junit};
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::ApiResult;
use crate::extract::PathParams;
use crate::resources::run_data;
use crate::resources::runs::find_run;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/runs/{runId}/report.html",
            get(report_html),
        )
        .route(
            "/v1/projects/{projectId}/runs/{runId}/junit.xml",
            get(report_junit),
        )
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunPath {
    run_id: Uuid,
}

/// A report is a document, not an application: no script, no external fetch, no form.
const REPORT_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'";

async fn report_html(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
) -> ApiResult<Response> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let run = find_run(&mut tx, &access, path.run_id).await?;
    let report = run_data::report(&mut tx, access.org_id, &run).await?;
    tx.commit().await?;
    let body = html::render(&[report]);
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(REPORT_CSP),
            ),
        ],
        body,
    )
        .into_response())
}

async fn report_junit(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<RunPath>,
) -> ApiResult<Response> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let run = find_run(&mut tx, &access, path.run_id).await?;
    let report = run_data::report(&mut tx, access.org_id, &run).await?;
    tx.commit().await?;
    let body = junit::render(&[report]);
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/xml"),
        )],
        body,
    )
        .into_response())
}

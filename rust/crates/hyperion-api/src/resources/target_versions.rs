//! Target versions: the immutable record of what a target was, and the publish that queues runs.

use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hyperion_core::inherit;
use hyperion_core::suite::SuiteSpec;
use hyperion_db::repo::idempotency::{self, Begin};
use hyperion_db::repo::{jobs, runs, suites, target_versions};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::crypto::sha256_hex;
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::resources::targets::{self, TARGET_PARAM, TargetPath};
use crate::state::AppState;
use crate::views::run::{RunNames, RunView};
use crate::views::target::TargetVersionView;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            &format!("/v1/projects/{{projectId}}/targets/{TARGET_PARAM}/versions"),
            get(list_versions).post(publish_version),
        )
        .route(
            &format!("/v1/projects/{{projectId}}/targets/{TARGET_PARAM}/versions/{{versionId}}"),
            get(get_version),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionPath {
    target_ref: String,
    version_id: Uuid,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublishRequest {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    prompt_revisions: Option<Value>,
    #[serde(default)]
    tool_set: Option<Value>,
    #[serde(default)]
    kb_snapshot_hash: Option<String>,
    #[serde(default)]
    change_kinds: Option<Vec<String>>,
    #[serde(default)]
    config_override: Option<Value>,
    #[serde(default)]
    metadata: Option<Value>,
}

#[derive(Debug, Serialize)]
struct PublishResponse {
    version: TargetVersionView,
    runs: Vec<RunView>,
}

const CHANGE_KINDS: [&str; 6] = [
    "publish",
    "model_change",
    "knowledge_update",
    "prompt_change",
    "schedule",
    "manual",
];

async fn list_versions(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<TargetPath>,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<TargetVersionView>>> {
    access.require(Need::Read)?;
    access.require_embed_view("agent_quality")?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let target =
        targets::resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    access.require_target(target.id)?;
    let rows = target_versions::list(&mut tx, access.org_id, target.id, &request).await?;
    tx.commit().await?;
    Ok(Json(crate::extract::map_page(
        rows,
        TargetVersionView::from,
    )))
}

async fn get_version(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<VersionPath>,
) -> ApiResult<Json<TargetVersionView>> {
    access.require(Need::Read)?;
    access.require_embed_view("agent_quality")?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let target =
        targets::resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    access.require_target(target.id)?;
    let version = target_versions::get(&mut tx, access.org_id, path.version_id)
        .await?
        .filter(|version| version.target_id == target.id)
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(TargetVersionView::from(version)))
}

async fn publish_version(
    State(state): State<AppState>,
    access: ProjectAccess,
    headers: HeaderMap,
    PathParams(path): PathParams<TargetPath>,
    JsonBody(request): JsonBody<PublishRequest>,
) -> ApiResult<Response> {
    access.require(Need::Write)?;
    let label = request.label.clone().unwrap_or_default().trim().to_owned();
    let change_kinds = request
        .change_kinds
        .clone()
        .unwrap_or_else(|| vec!["publish".to_owned()]);
    let mut check = Validation::new();
    check.name("label", &label, 200);
    for kind in &change_kinds {
        check.one_of("changeKinds", kind, &CHANGE_KINDS);
    }
    check.finish()?;

    let key = idempotency_key(&headers)?;
    let request_hash = sha256_hex(&serde_json::to_vec(&request).unwrap_or_default());
    let created_by = access.caller.user().map(|user| user.user_id);

    let mut tx = state.db().tenant(access.org_id).await?;
    if let Some(key) = key {
        match idempotency::begin(&mut tx, access.org_id, key, &request_hash).await? {
            Begin::Replay { status, body } => {
                tx.commit().await?;
                let status = StatusCode::from_u16(u16::try_from(status).unwrap_or(200))
                    .unwrap_or(StatusCode::OK);
                return Ok((status, Json(body)).into_response());
            }
            Begin::Conflict | Begin::InProgress => {
                return Err(AppError::conflict(
                    "This Idempotency-Key was used for another request or is still running.",
                ));
            }
            Begin::Reserved => {}
        }
    }

    let target =
        targets::resolve(&mut tx, access.org_id, access.project_id, &path.target_ref).await?;
    let version = target_versions::create(
        &mut tx,
        &target_versions::NewTargetVersion {
            org_id: access.org_id,
            project_id: access.project_id,
            target_id: target.id,
            label: &label,
            model: request.model.as_deref(),
            prompt_revisions: &request
                .prompt_revisions
                .clone()
                .unwrap_or_else(|| Value::Object(Default::default())),
            tool_set: &request
                .tool_set
                .clone()
                .unwrap_or_else(|| Value::Array(Vec::new())),
            kb_snapshot_hash: request.kb_snapshot_hash.as_deref(),
            change_kinds: &change_kinds,
            config_override: &request
                .config_override
                .clone()
                .unwrap_or_else(|| Value::Object(Default::default())),
            metadata: &request
                .metadata
                .clone()
                .unwrap_or_else(|| Value::Object(Default::default())),
        },
    )
    .await?;

    let queued = queue_runs(
        &mut tx,
        access.org_id,
        access.project_id,
        &target,
        &version,
        &change_kinds,
        created_by,
    )
    .await?;
    let response = PublishResponse {
        version: TargetVersionView::from(version),
        runs: queued,
    };

    if let Some(key) = key {
        let body = serde_json::to_value(&response).map_err(|error| {
            tracing::error!(error = %error, "serialising a publish response failed");
            AppError::internal()
        })?;
        idempotency::complete(&mut tx, access.org_id, key, 201, &body).await?;
    }
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "target_version.published",
        "target_version",
        Some(&response.version.id.to_string()),
        &serde_json::json!({"targetId": target.id, "version": response.version.version}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(response)).into_response())
}

#[allow(
    clippy::too_many_arguments,
    reason = "one argument per fact the queued run records"
)]
async fn queue_runs(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    target: &hyperion_db::models::target::Target,
    version: &hyperion_db::models::target::TargetVersion,
    change_kinds: &[String],
    created_by: Option<Uuid>,
) -> ApiResult<Vec<RunView>> {
    let applicable = suites::for_target(conn, org_id, project_id, target.id).await?;
    let mut queued = Vec::new();
    for suite in applicable {
        let matches = suite
            .triggers
            .iter()
            .any(|trigger| trigger == "publish" || change_kinds.iter().any(|kind| kind == trigger));
        if !matches {
            continue;
        }
        let resolved = match resolve_suite(conn, org_id, suite.id).await {
            Ok(spec) => spec,
            Err(error) => {
                tracing::warn!(
                    ?error,
                    suite = %suite.key,
                    "a suite attached to this target could not be resolved"
                );
                continue;
            }
        };
        let run = runs::create(
            conn,
            &runs::NewRun {
                org_id,
                project_id,
                suite_id: suite.id,
                target_id: target.id,
                target_version_id: Some(version.id),
                trigger: "publish",
                resolved_suite: &resolved,
                baseline_run_id: None,
                estimated_cost_micro_usd: None,
                budget_micro_usd: None,
                is_redteam: false,
                created_by,
            },
        )
        .await?;
        let dedupe = format!("run:{}", run.id);
        jobs::enqueue(
            conn,
            &jobs::NewJob {
                org_id,
                project_id: Some(project_id),
                kind: "eval_run",
                payload: &serde_json::json!({"runId": run.id}),
                dedupe_key: Some(&dedupe),
                run_after: None,
            },
        )
        .await?;
        queued.push(RunView::new(
            run,
            RunNames {
                suite_key: suite.key.clone(),
                suite_name: suite.name.clone(),
                target_key: target.key.clone(),
                target_name: target.name.clone(),
                target_version: Some((version.version, version.label.clone())),
            },
        ));
    }
    Ok(queued)
}

/// The suite with inheritance applied, as the run stores it.
async fn resolve_suite(conn: &mut PgConnection, org_id: Uuid, suite_id: Uuid) -> ApiResult<Value> {
    let mut chain = suites::ancestors(conn, org_id, suite_id).await?;
    let leaf = suites::get(conn, org_id, suite_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    chain.push(leaf);
    let mut specs: Vec<SuiteSpec> = Vec::with_capacity(chain.len());
    for suite in &chain {
        specs.push(suites::to_spec(conn, org_id, suite.id).await?);
    }
    let resolved = inherit::resolve(&specs).map_err(|error| {
        tracing::warn!(error = %error, "suite inheritance failed");
        AppError::conflict("A suite in this chain cannot be resolved. Fix its opt-outs first.")
    })?;
    serde_json::to_value(&resolved.spec).map_err(|error| {
        tracing::error!(error = %error, "serialising a resolved suite failed");
        AppError::internal()
    })
}

fn idempotency_key(headers: &HeaderMap) -> ApiResult<Option<&str>> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let text = value.to_str().map_err(|_| {
        AppError::field("Idempotency-Key", "Use 1 to 200 visible ASCII characters.")
    })?;
    let safe = (1..=200).contains(&text.len())
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':' | b'/')
        });
    if safe {
        Ok(Some(text))
    } else {
        Err(AppError::field(
            "Idempotency-Key",
            "Use 1 to 200 letters, digits, dots, dashes, underscores, colons or slashes.",
        ))
    }
}

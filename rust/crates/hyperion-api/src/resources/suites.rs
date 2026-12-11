//! Suites: their settings, inheritance and the YAML source the CLI pushes.

use std::collections::HashMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hyperion_core::suite::SuiteSpec;
use hyperion_core::{SuiteDefaults, TriggerKind, inherit};
use hyperion_db::models::suite::Suite;
use hyperion_db::repo::{cases, suites, targets};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams, RawBody};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::suite::{
    CaseOriginView, CaseView, ParentSuiteView, ResolvedSuiteView, SuiteDetailView, SuiteView,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/suites",
            get(list_suites).post(create_suite),
        )
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}",
            get(get_suite).patch(patch_suite),
        )
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}/archive",
            axum::routing::post(archive_suite),
        )
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}/resolved",
            get(resolved_suite),
        )
        .route(
            "/v1/projects/{projectId}/suites/{suiteId}/source",
            get(suite_source),
        )
        .route(
            "/v1/projects/{projectId}/suites/by-key/{key}/source",
            axum::routing::put(push_source),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuitePath {
    suite_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuiteKeyPath {
    key: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuiteFilterQuery {
    #[serde(default)]
    target_id: Option<Uuid>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceQuery {
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    target_key: Option<String>,
    #[serde(default)]
    parent_key: Option<String>,
    /// Which side owns the suite afterwards: `code` (default, the CLI) or `ui` (an import made in
    /// the web app, which people then edit there).
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewSuiteRequest {
    key: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    level: String,
    #[serde(default)]
    target_id: Option<Uuid>,
    #[serde(default)]
    parent_suite_id: Option<Uuid>,
    #[serde(default)]
    defaults: Option<SuiteDefaults>,
    #[serde(default)]
    triggers: Option<Vec<TriggerKind>>,
    #[serde(default)]
    gate: Option<Value>,
    #[serde(default)]
    is_auto_attached: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SuitePatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    defaults: Option<SuiteDefaults>,
    #[serde(default)]
    triggers: Option<Vec<TriggerKind>>,
    #[serde(default)]
    gate: Option<Value>,
    #[serde(default)]
    is_auto_attached: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SourcePushResponse {
    suite: SuiteView,
    is_changed: bool,
}

/// One case as it appears in the resolved origins, before the owning suite is attached.
struct OriginEntry {
    case_id: Uuid,
    case_key: String,
    suite_key: String,
    suite_index: usize,
    is_opted_out: bool,
    opt_out_reason: Option<String>,
    policy: String,
}

async fn list_suites(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(filter): QueryParams<SuiteFilterQuery>,
) -> ApiResult<Json<List<SuiteView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    if let Some(level) = filter.level.as_deref()
        && !matches!(level, "org" | "agent" | "platform")
    {
        return Err(AppError::field("level", "Use org, agent or platform."));
    }
    let target_id = match (filter.target_id, access.pinned_target()) {
        (Some(wanted), Some(pinned)) if wanted != pinned => return Err(AppError::not_found()),
        (wanted, pinned) => wanted.or(pinned),
    };
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = suites::list(
        &mut tx,
        access.org_id,
        &suites::SuiteFilter {
            project_id: Some(access.project_id),
            target_id,
            level: filter.level.as_deref(),
            key: filter.key.as_deref(),
        },
        &request,
    )
    .await?;
    let mut data = Vec::with_capacity(page.data.len());
    for suite in page.data {
        let count = suites::case_count(&mut tx, access.org_id, suite.id).await?;
        data.push(SuiteView::new(suite, count));
    }
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn create_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewSuiteRequest>,
) -> ApiResult<(StatusCode, Json<SuiteView>)> {
    access.require(Need::Write)?;
    let key = request.key.trim().to_owned();
    let name = request.name.trim().to_owned();
    let description = request.description.unwrap_or_default().trim().to_owned();
    let mut check = Validation::new();
    if !hyperion_core::suite::is_kebab_key(&key) {
        check.push("/key", "Use lower-case letters, digits and single dashes.");
    }
    check.name("/name", &name, 200);
    check.one_of("/level", &request.level, &["org", "agent"]);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let target_id = match request.level.as_str() {
        "agent" => {
            let target_id = request
                .target_id
                .ok_or_else(|| AppError::field("/targetId", "An agent suite names a target."))?;
            let target = targets::get(&mut tx, access.org_id, target_id)
                .await?
                .filter(|target| target.project_id == access.project_id)
                .ok_or_else(AppError::not_found)?;
            Some(target.id)
        }
        _ => None,
    };
    if let Some(parent_id) = request.parent_suite_id {
        let parent = suites::get(&mut tx, access.org_id, parent_id)
            .await?
            .ok_or_else(AppError::not_found)?;
        if parent
            .project_id
            .is_some_and(|project| project != access.project_id)
        {
            return Err(AppError::not_found());
        }
    }
    let defaults = request.defaults.unwrap_or_default();
    let mut check = Validation::new();
    common::check_assertions_for_server(
        &mut check,
        "/defaults/assert",
        &defaults.assert,
        state.config().allow_private_networks,
    );
    check.finish()?;
    let triggers = trigger_names(
        request
            .triggers
            .unwrap_or_else(|| vec![TriggerKind::Publish, TriggerKind::Manual]),
    );
    let gate = request.gate.unwrap_or_else(|| serde_json::json!({}));
    let suite = suites::create(
        &mut tx,
        &suites::NewSuite {
            org_id: Some(access.org_id),
            project_id: (request.level == "agent").then_some(access.project_id),
            target_id,
            parent_suite_id: request.parent_suite_id,
            level: &request.level,
            key: &key,
            name: &name,
            description: &description,
            defaults: &defaults,
            triggers: &triggers,
            gate: &gate,
            is_auto_attached: request.is_auto_attached.unwrap_or(false),
            source: "ui",
        },
    )
    .await?;
    let count = suites::case_count(&mut tx, access.org_id, suite.id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "suite.created",
        "suite",
        Some(&suite.id.to_string()),
        &serde_json::json!({"key": suite.key, "level": suite.level}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(SuiteView::new(suite, count))))
}

async fn get_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
) -> ApiResult<Json<SuiteDetailView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = visible_suite(&mut tx, &access, path.suite_id).await?;
    if let Some(target_id) = suite.target_id {
        access.require_target(target_id)?;
    }
    let rows = cases::list(&mut tx, access.org_id, suite.id, false).await?;
    let parents = suites::ancestors(&mut tx, access.org_id, suite.id)
        .await?
        .into_iter()
        .map(ParentSuiteView::from)
        .collect();
    let count = suites::case_count(&mut tx, access.org_id, suite.id).await?;
    tx.commit().await?;
    Ok(Json(SuiteDetailView {
        suite: SuiteView::new(suite, count),
        cases: rows.into_iter().map(CaseView::from).collect(),
        parent_chain: parents,
    }))
}

async fn patch_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
    JsonBody(request): JsonBody<SuitePatch>,
) -> ApiResult<Json<SuiteView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = own_suite(&mut tx, &access, path.suite_id).await?;

    let name = request.name.map(|name| name.trim().to_owned());
    let description = request.description.map(|text| text.trim().to_owned());
    let mut check = Validation::new();
    if let Some(name) = name.as_deref() {
        check.name("/name", name, 200);
    }
    if let Some(defaults) = &request.defaults {
        common::check_assertions_for_server(
            &mut check,
            "/defaults/assert",
            &defaults.assert,
            state.config().allow_private_networks,
        );
    }
    check.finish()?;

    let triggers = request.triggers.map(trigger_names);
    let defaults = request.defaults;
    let updated = suites::update(
        &mut tx,
        access.org_id,
        suite.id,
        &suites::SuiteUpdate {
            name: name.as_deref(),
            description: description.as_deref(),
            defaults: defaults.as_ref(),
            triggers: triggers.as_deref(),
            gate: request.gate.as_ref(),
            is_auto_attached: request.is_auto_attached,
        },
    )
    .await?;
    let count = suites::case_count(&mut tx, access.org_id, updated.id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "suite.updated",
        "suite",
        Some(&updated.id.to_string()),
        &serde_json::json!({"key": updated.key}),
    )
    .await?;
    Ok(Json(SuiteView::new(updated, count)))
}

async fn archive_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
) -> ApiResult<Json<SuiteView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = own_suite(&mut tx, &access, path.suite_id).await?;
    let archived = suites::archive(&mut tx, access.org_id, suite.id).await?;
    let count = suites::case_count(&mut tx, access.org_id, archived.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "suite.archived",
        "suite",
        Some(&archived.id.to_string()),
        &serde_json::json!({"key": archived.key}),
    )
    .await?;
    Ok(Json(SuiteView::new(archived, count)))
}

async fn resolved_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
) -> ApiResult<Json<ResolvedSuiteView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = visible_suite(&mut tx, &access, path.suite_id).await?;

    let mut chain = suites::ancestors(&mut tx, access.org_id, suite.id).await?;
    chain.push(suite.clone());
    let mut specs = Vec::with_capacity(chain.len());
    for entry in &chain {
        specs.push(suites::to_spec(&mut tx, access.org_id, entry.id).await?);
    }
    let resolved = inherit::resolve(&specs).map_err(|error| {
        tracing::warn!(error = %error, "suite inheritance failed");
        AppError::conflict("This suite cannot be resolved. Fix its opt-outs or required cases.")
    })?;

    let opt_outs = cases::opt_outs(&mut tx, access.org_id, suite.id).await?;
    let mut reasons: HashMap<Uuid, String> = HashMap::new();
    for opt_out in opt_outs {
        reasons.insert(opt_out.case_id, opt_out.reason);
    }

    let mut entries: Vec<OriginEntry> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    for (index, entry) in chain.iter().enumerate() {
        let rows = cases::list(&mut tx, access.org_id, entry.id, true).await?;
        for case in rows.into_iter().filter(|case| !case.is_archived) {
            let reason = reasons.get(&case.id).cloned();
            let row = OriginEntry {
                case_id: case.id,
                case_key: case.key.clone(),
                suite_key: entry.key.clone(),
                suite_index: index,
                is_opted_out: reason.is_some(),
                opt_out_reason: reason,
                policy: case.policy.clone(),
            };
            match by_key.get(&case.key) {
                Some(position) => {
                    if let Some(slot) = entries.get_mut(*position) {
                        *slot = row;
                    }
                }
                None => {
                    by_key.insert(case.key.clone(), entries.len());
                    entries.push(row);
                }
            }
        }
    }
    let mut origins = Vec::with_capacity(entries.len());
    for entry in entries {
        let owner = chain
            .get(entry.suite_index)
            .ok_or_else(AppError::internal)?;
        origins.push(CaseOriginView {
            case_id: entry.case_id,
            case_key: entry.case_key,
            suite_id: owner.id,
            suite_key: entry.suite_key,
            suite_name: owner.name.clone(),
            level: owner.level.clone(),
            policy: entry.policy,
            is_opted_out: entry.is_opted_out,
            opt_out_reason: entry.opt_out_reason,
        });
    }
    tx.commit().await?;

    let spec = serde_json::to_value(&resolved.spec).map_err(|error| {
        tracing::error!(error = %error, "serialising a resolved suite failed");
        AppError::internal()
    })?;
    Ok(Json(ResolvedSuiteView { spec, origins }))
}

async fn suite_source(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuitePath>,
) -> ApiResult<Response> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let suite = visible_suite(&mut tx, &access, path.suite_id).await?;
    let spec = suites::to_spec(&mut tx, access.org_id, suite.id).await?;
    tx.commit().await?;
    let yaml = serde_norway::to_string(&spec).map_err(|error| {
        tracing::error!(error = %error, "serialising a suite to YAML failed");
        AppError::internal()
    })?;
    Ok((
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("text/yaml; charset=utf-8"),
        )],
        yaml,
    )
        .into_response())
}

async fn push_source(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<SuiteKeyPath>,
    QueryParams(query): QueryParams<SourceQuery>,
    RawBody(body): RawBody,
) -> ApiResult<Json<SourcePushResponse>> {
    access.require(Need::Write)?;
    let text = std::str::from_utf8(&body)
        .map_err(|_| AppError::field("body", "The suite source must be UTF-8 text."))?;
    let spec = SuiteSpec::from_yaml(text).map_err(|error| {
        tracing::debug!(error = %error, "suite source did not parse");
        AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
            .message("The suite source is not a valid SuiteSpec.")
    })?;
    if spec.key != path.key {
        return Err(AppError::field(
            "/key",
            "The suite's key does not match the key in the path.",
        ));
    }
    let mut check = Validation::new();
    common::check_assertions_for_server(
        &mut check,
        "/defaults/assert",
        &spec.defaults.assert,
        state.config().allow_private_networks,
    );
    for (index, case) in spec.cases.iter().enumerate() {
        common::check_case(&mut check, &format!("/cases/{index}"), case, &spec.defaults);
        common::check_assertions_for_server(
            &mut check,
            &format!("/cases/{index}/assert"),
            &case.assert,
            state.config().allow_private_networks,
        );
    }
    check.finish()?;

    let level = query.level.clone().unwrap_or_else(|| {
        if query.target_key.is_some() {
            "agent".to_owned()
        } else {
            "org".to_owned()
        }
    });
    if !matches!(level.as_str(), "org" | "agent") {
        return Err(AppError::field("level", "Use org or agent."));
    }
    let owner = match query.source.as_deref() {
        None | Some("code") => "code",
        Some("ui") => "ui",
        Some(_) => return Err(AppError::field("source", "Use code or ui.")),
    };

    let mut tx = state.db().tenant(access.org_id).await?;
    let target_id = match level.as_str() {
        "agent" => {
            let target_key = query
                .target_key
                .as_deref()
                .ok_or_else(|| AppError::field("targetKey", "An agent suite names a target."))?;
            let target = targets::by_key(&mut tx, access.org_id, access.project_id, target_key)
                .await?
                .ok_or_else(AppError::not_found)?;
            Some(target.id)
        }
        _ => None,
    };
    let project_id = (level == "agent").then_some(access.project_id);
    let (suite, is_changed) = suites::upsert_from_spec(
        &mut tx,
        Some(access.org_id),
        project_id,
        target_id,
        &level,
        &spec,
        owner,
    )
    .await?;

    if let Some(parent_key) = query.parent_key.as_deref() {
        let parent = match suites::by_key(&mut tx, access.org_id, project_id, parent_key).await? {
            Some(parent) => Some(parent),
            None => suites::by_key(&mut tx, access.org_id, None, parent_key).await?,
        }
        .ok_or_else(AppError::not_found)?;
        suites::set_parent(&mut tx, access.org_id, suite.id, Some(parent.id)).await?;
    }
    let suite = suites::get(&mut tx, access.org_id, suite.id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let count = suites::case_count(&mut tx, access.org_id, suite.id).await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "suite.pushed",
        "suite",
        Some(&suite.id.to_string()),
        &serde_json::json!({"key": suite.key, "isChanged": is_changed}),
    )
    .await?;
    Ok(Json(SourcePushResponse {
        suite: SuiteView::new(suite, count),
        is_changed,
    }))
}

/// A suite the project may read: its own, an org-level one, or a platform one.
pub(crate) async fn visible_suite(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<Suite> {
    let suite = suites::get(conn, access.org_id, id)
        .await?
        .ok_or_else(AppError::not_found)?;
    if suite.org_id.is_none() {
        return Ok(suite);
    }
    if suite.org_id != Some(access.org_id)
        || suite
            .project_id
            .is_some_and(|project| project != access.project_id)
    {
        return Err(AppError::not_found());
    }
    Ok(suite)
}

/// A suite this tenant owns and may change.
pub(crate) async fn own_suite(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<Suite> {
    let suite = visible_suite(conn, access, id).await?;
    if suite.org_id != Some(access.org_id) {
        return Err(AppError::not_found());
    }
    Ok(suite)
}

fn trigger_names(triggers: Vec<TriggerKind>) -> Vec<String> {
    triggers
        .into_iter()
        .map(|trigger| {
            match trigger {
                TriggerKind::Publish => "publish",
                TriggerKind::ModelChange => "model_change",
                TriggerKind::KnowledgeUpdate => "knowledge_update",
                TriggerKind::PromptChange => "prompt_change",
                TriggerKind::Schedule => "schedule",
                TriggerKind::Manual => "manual",
            }
            .to_owned()
        })
        .collect()
}

//! Online evaluators: the assertions that score a sampled share of production traces.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch};
use axum::{Json, Router};
use hyperion_core::Assertion;
use hyperion_db::repo::{judges, online_evaluators};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PathParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::operations::OnlineEvaluatorView;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/online-evaluators",
            get(list_evaluators).post(create_evaluator),
        )
        .route(
            "/v1/projects/{projectId}/online-evaluators/{evaluatorId}",
            patch(update_evaluator).delete(delete_evaluator),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EvaluatorPath {
    evaluator_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewEvaluatorRequest {
    name: String,
    assertion: Value,
    sample_rate: f64,
    #[serde(default)]
    filter: Option<Value>,
    #[serde(default)]
    judge_id: Option<Uuid>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    session_idle_minutes: Option<i32>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EvaluatorPatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    assertion: Option<Value>,
    #[serde(default)]
    sample_rate: Option<f64>,
    #[serde(default)]
    filter: Option<Value>,
    /// `Some(None)` clears the judge; an absent key leaves it alone.
    #[serde(default, deserialize_with = "common::double_option")]
    judge_id: Option<Option<Uuid>>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    session_idle_minutes: Option<i32>,
    #[serde(default)]
    is_enabled: Option<bool>,
}

async fn list_evaluators(
    State(state): State<AppState>,
    access: ProjectAccess,
) -> ApiResult<Json<List<OnlineEvaluatorView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let rows = online_evaluators::list(&mut tx, access.org_id, access.project_id).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(OnlineEvaluatorView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_evaluator(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewEvaluatorRequest>,
) -> ApiResult<(StatusCode, Json<OnlineEvaluatorView>)> {
    access.require(Need::Write)?;
    let name = request.name.trim().to_owned();
    let filter = request.filter.unwrap_or_else(|| serde_json::json!({}));
    let scope = request.scope.as_deref().unwrap_or("trace").to_owned();
    let session_idle_minutes = request.session_idle_minutes.unwrap_or(30);
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    let assertion = check_assertion(
        &mut check,
        "/assertion",
        &request.assertion,
        &scope,
        state.config().allow_private_networks,
    )
    .unwrap_or_else(|| request.assertion.clone());
    check_rate(&mut check, request.sample_rate);
    check_filter(&mut check, &filter);
    check_scope(
        &mut check,
        &scope,
        request.session_idle_minutes.is_some(),
        session_idle_minutes,
    );

    let mut tx = state.db().tenant(access.org_id).await?;
    check_judge(&mut tx, &access, &mut check, request.judge_id).await?;
    check.finish()?;
    let row = online_evaluators::create(
        &mut tx,
        &online_evaluators::NewOnlineEvaluator {
            org_id: access.org_id,
            project_id: access.project_id,
            name: &name,
            assertion: &assertion,
            sample_rate: request.sample_rate,
            filter: &filter,
            judge_id: request.judge_id,
            scope: &scope,
            session_idle_minutes,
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
        "online_evaluator.created",
        "online_evaluator",
        Some(&row.id.to_string()),
        &serde_json::json!({"name": row.name, "scope": row.scope}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(OnlineEvaluatorView::from(row))))
}

async fn update_evaluator(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<EvaluatorPath>,
    JsonBody(request): JsonBody<EvaluatorPatch>,
) -> ApiResult<Json<OnlineEvaluatorView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let existing = online_evaluators::get(&mut tx, access.org_id, path.evaluator_id)
        .await?
        .filter(|row| row.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    let name = request
        .name
        .unwrap_or_else(|| existing.name.clone())
        .trim()
        .to_owned();
    let assertion = request
        .assertion
        .unwrap_or_else(|| existing.assertion.clone());
    let sample_rate = request.sample_rate.unwrap_or(existing.sample_rate);
    let filter = request
        .filter
        .clone()
        .unwrap_or_else(|| existing.filter.clone());
    let scope = request
        .scope
        .clone()
        .unwrap_or_else(|| existing.scope.clone());
    let session_idle_minutes = request
        .session_idle_minutes
        .unwrap_or(existing.session_idle_minutes);
    let judge_id = request.judge_id.unwrap_or(existing.judge_id);
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    let assertion = check_assertion(
        &mut check,
        "/assertion",
        &assertion,
        &scope,
        state.config().allow_private_networks,
    )
    .unwrap_or_else(|| assertion.clone());
    check_rate(&mut check, sample_rate);
    if let Some(filter) = &request.filter {
        check_filter(&mut check, filter);
    }
    check_scope(
        &mut check,
        &scope,
        request.session_idle_minutes.is_some(),
        session_idle_minutes,
    );
    check_judge(&mut tx, &access, &mut check, judge_id).await?;
    check.finish()?;

    let row = online_evaluators::update(
        &mut tx,
        access.org_id,
        existing.id,
        &online_evaluators::OnlineEvaluatorUpdate {
            name: Some(&name),
            assertion: Some(&assertion),
            sample_rate: Some(sample_rate),
            filter: Some(&filter),
            judge_id: request.judge_id,
            scope: Some(&scope),
            session_idle_minutes: Some(session_idle_minutes),
            is_enabled: request.is_enabled,
        },
    )
    .await?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "online_evaluator.updated",
        "online_evaluator",
        Some(&row.id.to_string()),
        &serde_json::json!({"isEnabled": row.is_enabled, "scope": row.scope}),
    )
    .await?;
    Ok(Json(OnlineEvaluatorView::from(row)))
}

async fn delete_evaluator(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<EvaluatorPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let existing = online_evaluators::get(&mut tx, access.org_id, path.evaluator_id)
        .await?
        .filter(|row| row.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    online_evaluators::delete(&mut tx, access.org_id, existing.id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "online_evaluator.deleted",
        "online_evaluator",
        Some(&existing.id.to_string()),
        &serde_json::json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Checks one assertion and returns the value to store. A template reference is stored pinned to
/// the version the catalogue resolves today, so an upgrade never drifts the evaluator to
/// "latest" behind the reader's back. A template that needs evidence a production trace does not
/// carry (`tool_calls`, `context`) is refused, since every score would be a guaranteed fail.
fn check_assertion(
    check: &mut Validation,
    field: &str,
    value: &Value,
    scope: &str,
    allow_private: bool,
) -> Option<Value> {
    let assertion = match serde_json::from_value::<Assertion>(value.clone()) {
        Ok(assertion) => assertion,
        Err(_) => {
            check.push(field, "Use a hyperion assertion object.");
            return None;
        }
    };
    if let Some(threshold) = assertion.threshold
        && !(0.0..=1.0).contains(&threshold)
    {
        check.push(&format!("{field}/threshold"), "Use between 0 and 1.");
    }
    // A trace has one answer; only a session has the conversation these metrics read.
    if scope == "trace" {
        common::check_single_turn_assertion(check, field, &assertion);
    }
    common::check_assertions_for_server(
        check,
        field,
        std::slice::from_ref(&assertion),
        allow_private,
    );
    let hyperion_core::AssertionKind::Template {
        template,
        version,
        language,
    } = &assertion.kind
    else {
        return Some(value.clone());
    };
    let catalogue = hyperion_core::catalogue().ok()?;
    let resolved = hyperion_core::find(catalogue, template, *version).ok()?;
    if resolved.needs.iter().any(|need| {
        matches!(
            need,
            hyperion_core::Need::ToolCalls | hyperion_core::Need::Context
        )
    }) {
        check.push(
            field,
            "This template needs tool calls or retrieved context, which a production trace \
             does not carry.",
        );
        return None;
    }
    if version.is_none() {
        let mut pinned = assertion.clone();
        pinned.kind = hyperion_core::AssertionKind::Template {
            template: template.clone(),
            version: Some(resolved.version),
            language: language.clone(),
        };
        return Some(serde_json::to_value(&pinned).unwrap_or_else(|_| value.clone()));
    }
    Some(value.clone())
}

fn check_rate(check: &mut Validation, rate: f64) {
    if !(0.0..=1.0).contains(&rate) {
        check.push("/sampleRate", "Use between 0 and 1.");
    }
}

/// `trace` or `session`; the idle window belongs to a session evaluator only and is 5–1440 minutes.
fn check_scope(check: &mut Validation, scope: &str, idle_given: bool, session_idle_minutes: i32) {
    if !matches!(scope, "trace" | "session") {
        check.push("/scope", "Use trace or session.");
    }
    if idle_given && scope != "session" {
        check.push(
            "/sessionIdleMinutes",
            "Only a session evaluator has an idle window.",
        );
    } else if !(5..=1440).contains(&session_idle_minutes) {
        check.push("/sessionIdleMinutes", "Use between 5 and 1440 minutes.");
    }
}

/// The worker matches exactly `targetKey` (string), `environment` (string) and `tags` (an array of
/// strings, all of which must be present). Anything else is a typo, not a filter that scores
/// nothing: it is a field error naming the path.
fn check_filter(check: &mut Validation, filter: &Value) {
    let Some(object) = filter.as_object() else {
        check.push("/filter", "Use a JSON object.");
        return;
    };
    for (key, value) in object {
        match key.as_str() {
            "targetKey" | "environment" => {
                if !value.is_string() {
                    check.push(&format!("/filter/{key}"), "Use a string.");
                }
            }
            "tags" => match value.as_array() {
                None => check.push("/filter/tags", "Use an array of strings."),
                Some(tags) => {
                    for (index, tag) in tags.iter().enumerate() {
                        if !tag.is_string() {
                            check.push(&format!("/filter/tags/{index}"), "Use a string.");
                        }
                    }
                }
            },
            _ => check.push(
                &format!("/filter/{key}"),
                "Use targetKey, environment or tags.",
            ),
        }
    }
}

/// The judge must exist in this project; otherwise the evaluator would never score anything.
async fn check_judge(
    conn: &mut sqlx::PgConnection,
    access: &ProjectAccess,
    check: &mut Validation,
    judge_id: Option<Uuid>,
) -> ApiResult<()> {
    if let Some(id) = judge_id
        && judges::get(conn, access.org_id, id)
            .await?
            .is_none_or(|judge| judge.project_id != access.project_id)
    {
        check.push("/judgeId", "No judge with that id in this project.");
    }
    Ok(())
}

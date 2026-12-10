//! Prompts: append-only versions, movable labels, and a line diff between two versions.
use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use hyperion_core::Message;
use hyperion_db::models::library::Prompt;
use hyperion_db::repo::prompts;
use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::Validation;
use crate::resources::prompt_diff::{DiffLine, diff_lines};
use crate::state::AppState;
use crate::views::library::{PromptDetailView, PromptVersionView, PromptView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/prompts",
            get(list_prompts).post(create_prompt),
        )
        .route("/v1/projects/{projectId}/prompts/{key}", get(get_prompt))
        .route(
            "/v1/projects/{projectId}/prompts/{promptId}/versions",
            post(append_version),
        )
        .route(
            "/v1/projects/{projectId}/prompts/{promptId}/labels/{label}",
            put(set_label),
        )
        .route(
            "/v1/projects/{projectId}/prompts/{promptId}/diff",
            get(diff),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewPromptRequest {
    key: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    template: Option<Value>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewVersionRequest {
    template: Value,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LabelRequest {
    version: i32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptPath {
    key: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptIdPath {
    prompt_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptLabelPath {
    prompt_id: Uuid,
    label: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptQuery {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    version: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffQuery {
    from: i32,
    to: i32,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DiffResponse {
    from: i32,
    to: i32,
    lines: Vec<DiffLine>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LabelResponse {
    label: String,
    version: i32,
}

async fn list_prompts(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<PromptView>>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = prompts::list(&mut tx, access.org_id, access.project_id, &request).await?;
    let mut data = Vec::with_capacity(page.data.len());
    for prompt in page.data {
        data.push(prompt_view(&mut tx, access.org_id, &prompt).await?);
    }
    tx.commit().await?;
    Ok(Json(List {
        data,
        next_cursor: page.next_cursor,
    }))
}

async fn create_prompt(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewPromptRequest>,
) -> ApiResult<(StatusCode, Json<PromptDetailView>)> {
    access.require(Need::Write)?;
    let key = request.key.trim().to_owned();
    let name = request.name.trim().to_owned();
    let description = request.description.unwrap_or_default().trim().to_owned();
    let mut check = Validation::new();
    check_key(&mut check, &key);
    check.name("name", &name, 200);
    if let Some(template) = &request.template {
        check_template(&mut check, "template", template);
    }
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    if prompts::by_key(&mut tx, access.org_id, access.project_id, &key)
        .await?
        .is_some()
    {
        return Err(AppError::conflict("A prompt with this key already exists."));
    }
    let prompt = prompts::create(
        &mut tx,
        &prompts::NewPrompt {
            org_id: access.org_id,
            project_id: access.project_id,
            key: &key,
            name: &name,
            description: &description,
        },
    )
    .await?;
    let mut versions = Vec::new();
    if let Some(template) = request.template {
        let config = config_json(request.model.as_deref(), request.params)?;
        let variables = template_variables(&template);
        let version = prompts::append_version(
            &mut tx,
            &prompts::NewPromptVersion {
                org_id: access.org_id,
                prompt_id: prompt.id,
                template: &template,
                variables: &variables,
                config: &config,
                note: request.note.as_deref().unwrap_or_default(),
                created_by: access.caller.user().map(|user| user.user_id),
            },
        )
        .await?;
        versions.push(PromptVersionView::from(version));
    }
    let labels = BTreeMap::new();
    let latest = versions.first().map(|version| version.version);
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(PromptDetailView {
            prompt: PromptView::new(&prompt, latest, labels),
            versions,
        }),
    ))
}

async fn get_prompt(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<PromptPath>,
    QueryParams(query): QueryParams<PromptQuery>,
) -> ApiResult<Json<PromptDetailView>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    if query.label.is_some() && query.version.is_some() {
        return Err(AppError::field(
            "label",
            "Use either label or version, not both.",
        ));
    }
    let mut tx = state.db().tenant(access.org_id).await?;
    let prompt = prompts::by_key(&mut tx, access.org_id, access.project_id, &path.key)
        .await?
        .ok_or_else(AppError::not_found)?;
    let all = prompts::versions(&mut tx, access.org_id, prompt.id).await?;
    let latest = all.first().map(|version| version.version);
    let labels = labels_map(&mut tx, access.org_id, prompt.id).await?;
    let selected = if let Some(label) = query.label.as_deref() {
        prompts::labeled_version(&mut tx, access.org_id, prompt.id, label)
            .await?
            .map(|version| vec![version])
            .ok_or_else(|| AppError::not_found().message("No version carries this label."))?
    } else if let Some(number) = query.version {
        prompts::version(&mut tx, access.org_id, prompt.id, number)
            .await?
            .map(|version| vec![version])
            .ok_or_else(|| AppError::not_found().message("This prompt has no such version."))?
    } else {
        all
    };
    tx.commit().await?;
    Ok(Json(PromptDetailView {
        prompt: PromptView::new(&prompt, latest, labels),
        versions: selected.into_iter().map(PromptVersionView::from).collect(),
    }))
}

async fn append_version(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<PromptIdPath>,
    JsonBody(request): JsonBody<NewVersionRequest>,
) -> ApiResult<(StatusCode, Json<PromptVersionView>)> {
    access.require(Need::Write)?;
    let mut check = Validation::new();
    check_template(&mut check, "template", &request.template);
    check.finish()?;
    let config = config_json(request.model.as_deref(), request.params)?;
    let variables = template_variables(&request.template);

    let mut tx = state.db().tenant(access.org_id).await?;
    let prompt = resolve(&mut tx, &access, path.prompt_id).await?;
    let version = prompts::append_version(
        &mut tx,
        &prompts::NewPromptVersion {
            org_id: access.org_id,
            prompt_id: prompt.id,
            template: &request.template,
            variables: &variables,
            config: &config,
            note: request.note.as_deref().unwrap_or_default(),
            created_by: access.caller.user().map(|user| user.user_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(PromptVersionView::from(version))))
}

async fn set_label(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<PromptLabelPath>,
    JsonBody(request): JsonBody<LabelRequest>,
) -> ApiResult<Json<LabelResponse>> {
    access.require(Need::Write)?;
    let label = path.label.trim().to_owned();
    let mut check = Validation::new();
    check_label(&mut check, &label);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    let prompt = resolve(&mut tx, &access, path.prompt_id).await?;
    let version = prompts::version(&mut tx, access.org_id, prompt.id, request.version)
        .await?
        .ok_or_else(|| AppError::not_found().message("This prompt has no such version."))?;
    prompts::set_label(&mut tx, access.org_id, prompt.id, &label, version.id).await?;
    tx.commit().await?;
    Ok(Json(LabelResponse {
        label,
        version: version.version,
    }))
}

async fn diff(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<PromptIdPath>,
    QueryParams(query): QueryParams<DiffQuery>,
) -> ApiResult<Json<DiffResponse>> {
    access.require(Need::Read)?;
    access.require_not_embed()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let prompt = resolve(&mut tx, &access, path.prompt_id).await?;
    let from = prompts::version(&mut tx, access.org_id, prompt.id, query.from)
        .await?
        .ok_or_else(|| AppError::not_found().message("This prompt has no such version."))?;
    let to = prompts::version(&mut tx, access.org_id, prompt.id, query.to)
        .await?
        .ok_or_else(|| AppError::not_found().message("This prompt has no such version."))?;
    tx.commit().await?;
    let left = template_text(&from.template);
    let right = template_text(&to.template);
    Ok(Json(DiffResponse {
        from: query.from,
        to: query.to,
        lines: diff_lines(&left, &right),
    }))
}

async fn prompt_view(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt: &Prompt,
) -> ApiResult<PromptView> {
    let versions = prompts::versions(conn, org_id, prompt.id).await?;
    let latest = versions.first().map(|version| version.version);
    let labels = labels_map(conn, org_id, prompt.id).await?;
    Ok(PromptView::new(prompt, latest, labels))
}

async fn labels_map(
    conn: &mut PgConnection,
    org_id: Uuid,
    prompt_id: Uuid,
) -> ApiResult<BTreeMap<String, i32>> {
    let rows = prompts::labels(conn, org_id, prompt_id).await?;
    Ok(rows.into_iter().collect())
}

/// The prompt a session may change: its project must be the one in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve(conn: &mut PgConnection, access: &ProjectAccess, id: Uuid) -> ApiResult<Prompt> {
    prompts::get(conn, access.org_id, id)
        .await?
        .filter(|prompt| prompt.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

fn check_key(check: &mut Validation, key: &str) {
    let valid = !key.is_empty()
        && key.chars().count() <= 100
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !valid {
        check.push(
            "key",
            "Use 1 to 100 letters, digits, dashes or underscores.",
        );
    }
}

fn check_label(check: &mut Validation, label: &str) {
    let valid = !label.is_empty()
        && label.chars().count() <= 50
        && label.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        });
    if !valid {
        check.push("label", "Use lower-case letters, digits and dashes.");
    }
}

fn check_template(check: &mut Validation, field: &str, template: &Value) {
    let valid = match template {
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(messages) => {
            !messages.is_empty() && serde_json::from_value::<Vec<Message>>(template.clone()).is_ok()
        }
        _ => false,
    };
    if !valid {
        check.push(field, "A template is a string or a list of chat messages.");
    }
}

fn config_json(model: Option<&str>, params: Option<Value>) -> ApiResult<Value> {
    let mut map = match params {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(AppError::field("params", "Params is a JSON object.")),
    };
    if let Some(model) = model {
        map.insert("model".to_owned(), Value::String(model.to_owned()));
    }
    Ok(Value::Object(map))
}

/// Variable names a template interpolates as `{{ name }}`, deduplicated.
fn template_variables(template: &Value) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    match template {
        Value::String(text) => scan_variables(text, &mut names),
        Value::Array(_) => {
            if let Ok(messages) = serde_json::from_value::<Vec<Message>>(template.clone()) {
                for message in messages {
                    scan_variables(&message.content, &mut names);
                }
            }
        }
        _ => {}
    }
    names.into_iter().collect()
}

fn scan_variables(text: &str, names: &mut std::collections::BTreeSet<String>) {
    for (start, _) in text.match_indices("{{") {
        let rest = text.get(start + 2..).unwrap_or_default();
        let end = rest.find("}}").unwrap_or(rest.len());
        let expression = rest.get(..end).unwrap_or_default().trim();
        let mut parts = expression.split_whitespace();
        if let Some(name) = parts.next()
            && parts.next().is_none()
            && !name.is_empty()
            && name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            names.insert(name.to_owned());
        }
    }
}

/// A template's text: a string as-is, a chat template one `role: content` line per message.
#[must_use]
pub fn template_text(template: &Value) -> String {
    match template {
        Value::String(text) => text.clone(),
        Value::Array(_) => {
            let parsed = serde_json::from_value::<Vec<Message>>(template.clone());
            match parsed {
                Ok(messages) => messages
                    .into_iter()
                    .map(|message| {
                        format!(
                            "{}: {}",
                            hyperion_providers::target::role_name(message.role),
                            message.content
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(_) => template.to_string(),
            }
        }
        other => other.to_string(),
    }
}

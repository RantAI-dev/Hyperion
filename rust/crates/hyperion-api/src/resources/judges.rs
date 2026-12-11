//! Judges: project-scoped LLM graders, the labelled examples they are calibrated against, and the
//! calibration job. A config names a secret; it never carries the value.
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use hyperion_core::{JudgeConfig, JudgeConfigError};
use hyperion_db::models::library::Judge;
use hyperion_db::repo::{jobs, judges, secrets};
use hyperion_providers::EgressPolicy;
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::library::{CalibrationItemView, JudgeView};

const PROVIDERS: [&str; 2] = ["openai", "anthropic"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/judges",
            get(list_judges).post(create_judge),
        )
        .route(
            "/v1/projects/{projectId}/judges/{judgeId}",
            patch(patch_judge),
        )
        .route(
            "/v1/projects/{projectId}/judges/{judgeId}/calibration-items",
            get(list_calibration).post(create_calibration),
        )
        .route(
            "/v1/projects/{projectId}/judges/{judgeId}/calibration-items/{itemId}",
            patch(patch_calibration).delete(delete_calibration),
        )
        .route(
            "/v1/projects/{projectId}/judges/{judgeId}/calibrate",
            post(calibrate),
        )
        .route(
            "/v1/projects/{projectId}/judges/{judgeId}/templates",
            post(install_template),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewJudgeRequest {
    key: String,
    name: String,
    provider: String,
    model: String,
    #[serde(default)]
    config: Option<Value>,
    #[serde(default)]
    is_default: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JudgePatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    config: Option<Value>,
    #[serde(default)]
    is_default: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewCalibrationRequest {
    assertion: Value,
    input: String,
    output: String,
    #[serde(default)]
    context: Option<Value>,
    #[serde(default)]
    expected: Option<String>,
    human_value: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CalibrationPatch {
    #[serde(default)]
    assertion: Option<Value>,
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    context: Option<Value>,
    #[serde(default)]
    expected: Option<String>,
    #[serde(default)]
    human_value: Option<f64>,
    #[serde(default)]
    tool_calls: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JudgePath {
    judge_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalibrationPath {
    judge_id: Uuid,
    item_id: Uuid,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CalibrateResponse {
    job_id: Uuid,
}

async fn list_judges(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<JudgeView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = judges::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page.data.into_iter().map(JudgeView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn create_judge(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewJudgeRequest>,
) -> ApiResult<(StatusCode, Json<JudgeView>)> {
    access.require(Need::Write)?;
    let key = request.key.trim().to_owned();
    let name = request.name.trim().to_owned();
    let config_value = request
        .config
        .unwrap_or_else(|| Value::Object(Default::default()));
    let mut check = Validation::new();
    check_key(&mut check, &key);
    check.name("/name", &name, 200);
    check.one_of("/provider", &request.provider, &PROVIDERS);
    check.name("/model", &request.model, 200);
    let config = check_config(
        &mut check,
        &config_value,
        state.config().allow_private_networks,
    );

    let mut tx = state.db().tenant(access.org_id).await?;
    check_secret(&mut tx, &access, &config, &mut check).await?;
    check.sort_by_field();
    check.finish()?;
    let config_value = judge_config_value(&config)?;
    if judges::by_key(&mut tx, access.org_id, access.project_id, &key)
        .await?
        .is_some()
    {
        return Err(AppError::conflict("A judge with this key already exists."));
    }
    let has_default = judges::has_default(&mut tx, access.org_id, access.project_id).await?;
    let is_default = request.is_default.unwrap_or(false) || !has_default;
    if is_default {
        judges::clear_defaults(&mut tx, access.org_id, access.project_id).await?;
    }
    let judge = judges::create(
        &mut tx,
        &judges::NewJudge {
            org_id: access.org_id,
            project_id: access.project_id,
            key: &key,
            name: &name,
            provider: &request.provider,
            model: request.model.trim(),
            config: &config_value,
            is_default,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(JudgeView::from(judge))))
}

async fn patch_judge(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<JudgePath>,
    JsonBody(request): JsonBody<JudgePatch>,
) -> ApiResult<Json<JudgeView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let name = request
        .name
        .unwrap_or_else(|| judge.name.clone())
        .trim()
        .to_owned();
    let provider = request.provider.unwrap_or_else(|| judge.provider.clone());
    let model = request
        .model
        .unwrap_or_else(|| judge.model.clone())
        .trim()
        .to_owned();
    let mut check = Validation::new();
    check.name("/name", &name, 200);
    check.one_of("/provider", &provider, &PROVIDERS);
    check.name("/model", &model, 200);
    // A config the caller did not send is left exactly as stored: an old unknown key must not make
    // an unrelated edit impossible, and must not be dropped by one either.
    let config_value = match request.config {
        Some(value) => {
            let config = check_config(&mut check, &value, state.config().allow_private_networks);
            check_secret(&mut tx, &access, &config, &mut check).await?;
            judge_config_value(&config)?
        }
        None => judge.config.clone(),
    };
    check.sort_by_field();
    check.finish()?;

    let is_default = request.is_default.unwrap_or(judge.is_default);
    if is_default {
        judges::clear_defaults(&mut tx, access.org_id, access.project_id).await?;
    }
    let updated = judges::update(
        &mut tx,
        access.org_id,
        judge.id,
        &judges::JudgeUpdate {
            name: &name,
            provider: &provider,
            model: &model,
            config: &config_value,
            is_default,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(JudgeView::from(updated)))
}

async fn list_calibration(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<JudgePath>,
) -> ApiResult<Json<List<CalibrationItemView>>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let items = judges::calibration_items(&mut tx, access.org_id, judge.id).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: items.into_iter().map(CalibrationItemView::from).collect(),
        next_cursor: None,
    }))
}

async fn create_calibration(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<JudgePath>,
    JsonBody(request): JsonBody<NewCalibrationRequest>,
) -> ApiResult<(StatusCode, Json<CalibrationItemView>)> {
    access.require(Need::Write)?;
    let context = context_value(request.context)?;
    let mut check = Validation::new();
    check.name("/input", &request.input, 20_000);
    check.name("/output", &request.output, 20_000);
    check_fraction(&mut check, "/humanValue", request.human_value);
    check_calibration_assertion(
        &mut check,
        &request.assertion,
        state.config().allow_private_networks,
    );
    check.finish()?;
    {
        let mut check = Validation::new();
        if let Ok(assertion) =
            serde_json::from_value::<hyperion_core::Assertion>(request.assertion.clone())
        {
            common::check_single_turn_assertion(&mut check, "/assertion", &assertion);
        }
        check.finish()?;
    }

    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let tool_calls = Value::Array(Vec::new());
    let item = judges::create_calibration_item(
        &mut tx,
        &judges::NewCalibrationItem {
            org_id: access.org_id,
            judge_id: judge.id,
            assertion: &request.assertion,
            input: &request.input,
            output: &request.output,
            context: &context,
            expected: request.expected.as_deref(),
            human_value: request.human_value,
            tool_calls: &tool_calls,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(CalibrationItemView::from(item))))
}

async fn patch_calibration(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<CalibrationPath>,
    JsonBody(request): JsonBody<CalibrationPatch>,
) -> ApiResult<Json<CalibrationItemView>> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let item = judges::calibration_item(&mut tx, access.org_id, path.item_id)
        .await?
        .filter(|item| item.judge_id == judge.id)
        .ok_or_else(AppError::not_found)?;
    let assertion_patched = request.assertion.is_some();
    let assertion = request.assertion.unwrap_or(item.assertion);
    let input = request.input.unwrap_or(item.input).trim().to_owned();
    let output = request.output.unwrap_or(item.output).trim().to_owned();
    let context = match request.context {
        Some(value) => context_value(Some(value))?,
        None => item.context,
    };
    let expected = request.expected.or(item.expected);
    let human_value = request.human_value.unwrap_or(item.human_value);
    let tool_calls = match &request.tool_calls {
        Some(value) => tool_calls_value(value.clone())?,
        None => item.tool_calls.clone(),
    };
    let mut check = Validation::new();
    check.name("/input", &input, 20_000);
    check.name("/output", &output, 20_000);
    check_fraction(&mut check, "/humanValue", human_value);
    if let Ok(parsed) = serde_json::from_value::<hyperion_core::Assertion>(assertion.clone()) {
        common::check_single_turn_assertion(&mut check, "/assertion", &parsed);
    }
    if item.template_key.is_some() && assertion_patched {
        check.push(
            "/assertion",
            "The item came from a judge template; its assertion cannot be changed.",
        );
    } else if assertion_patched {
        check_calibration_assertion(
            &mut check,
            &assertion,
            state.config().allow_private_networks,
        );
    }
    check.finish()?;
    let updated = judges::update_calibration_item(
        &mut tx,
        access.org_id,
        item.id,
        &judges::CalibrationUpdate {
            assertion: &assertion,
            input: &input,
            output: &output,
            context: &context,
            expected: expected.as_deref(),
            human_value,
            tool_calls: &tool_calls,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(CalibrationItemView::from(updated)))
}

async fn delete_calibration(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<CalibrationPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let item = judges::calibration_item(&mut tx, access.org_id, path.item_id)
        .await?
        .filter(|item| item.judge_id == judge.id)
        .ok_or_else(AppError::not_found)?;
    judges::delete_calibration_item(&mut tx, access.org_id, item.id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstallTemplateRequest {
    template: String,
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    languages: Option<Vec<String>>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallTemplateResponse {
    job_id: Uuid,
    added: u64,
}

/// Copies a judge template's calibration examples into this judge's calibration items, then
/// enqueues calibration. Installing the same template, version and language again adds nothing
/// but still enqueues.
async fn install_template(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<JudgePath>,
    JsonBody(request): JsonBody<InstallTemplateRequest>,
) -> ApiResult<(StatusCode, Json<InstallTemplateResponse>)> {
    access.require(Need::Write)?;
    let catalogue = hyperion_core::catalogue().map_err(|_| AppError::internal())?;
    let mut check = Validation::new();
    let template = match hyperion_core::find(catalogue, &request.template, request.version) {
        Ok(template) => Some(template),
        Err(hyperion_core::FindError::UnknownTemplate(_)) => {
            check.push("/template", "Must name a known judge template.");
            None
        }
        Err(hyperion_core::FindError::UnknownVersion { .. }) => {
            check.push("/version", "Must name a known version of this template.");
            None
        }
    };
    let languages = request
        .languages
        .unwrap_or_else(|| vec!["en".to_owned(), "id".to_owned()]);
    if languages.is_empty() {
        check.push("/languages", "Use at least one language.");
    }
    for (index, language) in languages.iter().enumerate() {
        check.one_of(&format!("/languages/{index}"), language, &["en", "id"]);
    }
    check.sort_by_field();
    check.finish()?;
    let Some(template) = template else {
        return Err(AppError::internal());
    };

    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let mut added = 0;
    for language in &languages {
        for (ordinal, example) in template
            .calibration
            .iter()
            .filter(|example| &example.language == language)
            .enumerate()
        {
            let assertion = serde_json::json!({
                "type": "template",
                "template": template.key,
                "version": template.version,
                "language": language,
            });
            let context = serde_json::to_value(&example.context).unwrap_or_default();
            let tool_calls = serde_json::to_value(&example.tool_calls).unwrap_or_default();
            let inserted = judges::create_template_calibration_item(
                &mut tx,
                &judges::NewTemplateCalibrationItem {
                    org_id: access.org_id,
                    judge_id: judge.id,
                    assertion: &assertion,
                    input: &example.input,
                    output: &example.output,
                    context: &context,
                    expected: example.expected.as_deref(),
                    human_value: example.human,
                    tool_calls: &tool_calls,
                    template_key: &template.key,
                    template_version: i32::try_from(template.version).unwrap_or(i32::MAX),
                    language,
                    ordinal: i32::try_from(ordinal).unwrap_or(i32::MAX),
                },
            )
            .await?;
            if inserted.is_some() {
                added += 1;
            }
        }
    }
    let job_id = enqueue_calibration(&mut tx, access.org_id, access.project_id, judge.id).await?;
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(InstallTemplateResponse { job_id, added }),
    ))
}

async fn calibrate(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<JudgePath>,
) -> ApiResult<(StatusCode, Json<CalibrateResponse>)> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let judge = resolve(&mut tx, &access, path.judge_id).await?;
    let job_id = enqueue_calibration(&mut tx, access.org_id, access.project_id, judge.id).await?;
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(CalibrateResponse { job_id })))
}

/// Queues the `judge_calibrate` job for one judge, in one place so every caller gets the same
/// behaviour. When a calibrate job for this judge is already running, the shared dedupe key
/// returns the running job — and the newly added items are never scored, because a running
/// calibrate resolved its items before they existed. So one follow-up job is queued under its own
/// dedupe key and returned: it scores everything, and at most one follow-up is ever queued. When
/// the active job is only queued, it will already see the new items, so it is returned instead.
///
/// # Errors
/// A database failure.
async fn enqueue_calibration(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    judge_id: Uuid,
) -> ApiResult<Uuid> {
    let dedupe = format!("judge_calibrate:{judge_id}");
    let job_id = jobs::enqueue(
        conn,
        &jobs::NewJob {
            org_id,
            project_id: Some(project_id),
            kind: "judge_calibrate",
            payload: &serde_json::json!({"judgeId": judge_id}),
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;
    let running = jobs::get(conn, org_id, job_id)
        .await?
        .is_some_and(|job| job.status == "running");
    if !running {
        return Ok(job_id);
    }
    let follow_up = format!("judge_calibrate:{judge_id}:next");
    Ok(jobs::enqueue(
        conn,
        &jobs::NewJob {
            org_id,
            project_id: Some(project_id),
            kind: "judge_calibrate",
            payload: &serde_json::json!({"judgeId": judge_id}),
            dedupe_key: Some(&follow_up),
            run_after: None,
        },
    )
    .await?)
}

/// The judge a session may change: its project must be the one in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
async fn resolve(conn: &mut PgConnection, access: &ProjectAccess, id: Uuid) -> ApiResult<Judge> {
    judges::get(conn, access.org_id, id)
        .await?
        .filter(|judge| judge.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

/// `config.apiKeySecret`, when present, must name a project secret that exists. An empty name or a
/// template is already reported by [`check_config_values`], so it is not looked up again.
async fn check_secret(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    config: &JudgeConfig,
    check: &mut Validation,
) -> ApiResult<()> {
    let Some(name) = config.api_key_secret.as_deref() else {
        return Ok(());
    };
    let name = name.trim();
    if name.is_empty() || name.contains("{{") {
        return Ok(());
    }
    let found = secrets::get_ciphertext(conn, access.org_id, access.project_id, name).await?;
    if found.is_none() {
        check.push("/config/apiKeySecret", "No project secret has this name.");
    }
    Ok(())
}

fn check_key(check: &mut Validation, key: &str) {
    let valid = !key.is_empty()
        && key.chars().count() <= 100
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !valid {
        check.push(
            "/key",
            "Use 1 to 100 letters, digits, dashes or underscores.",
        );
    }
}

/// Parses the config strictly and checks what it names. When a key is unknown or has the wrong
/// type its error is kept, and the known settings are still checked, so one response names every
/// problem rather than stopping at the first.
fn check_config(check: &mut Validation, value: &Value, allow_private: bool) -> JudgeConfig {
    match JudgeConfig::from_wire(value) {
        Ok(config) => {
            check_config_values(check, &config, allow_private);
            config
        }
        Err(errors) => {
            let config = JudgeConfig::from_stored(value);
            for error in errors {
                push_config_error(check, error);
            }
            check_config_values(check, &config, allow_private);
            config
        }
    }
}

fn push_config_error(check: &mut Validation, error: JudgeConfigError) {
    let field = error.key.as_deref().map_or_else(
        || "/config".to_owned(),
        |key| format!("/config/{}", pointer_escape(key)),
    );
    check.push(&field, error.message);
}

/// A JSON Pointer segment escapes `~` and `/` (RFC 6901); a typo may contain either.
fn pointer_escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn check_config_values(check: &mut Validation, config: &JudgeConfig, allow_private: bool) {
    if let Some(base_url) = &config.base_url {
        check_base_url(check, base_url, allow_private);
    }
    if let Some(name) = &config.api_key_secret {
        if name.trim().is_empty() {
            check.push("/config/apiKeySecret", "Name a project secret.");
        } else if name.contains("{{") {
            check.push(
                "/config/apiKeySecret",
                "Name the secret, do not reference it as a template.",
            );
        }
    }
    if let Some(temperature) = config.temperature
        && !(0.0..=2.0).contains(&temperature)
    {
        check.push("/config/temperature", "Use a temperature between 0 and 2.");
    }
}

/// A judge's `config.baseUrl` takes the same egress rules as a target's address: the worker would
/// otherwise call a private or cloud metadata address with the project's judge secret.
fn check_base_url(check: &mut Validation, base_url: &str, allow_private: bool) {
    let text = base_url.trim();
    if text.is_empty() {
        check.push("/config/baseUrl", "Use an http:// or https:// URL.");
        return;
    }
    let policy = EgressPolicy {
        allow_private_networks: allow_private,
        ..EgressPolicy::default()
    };
    if policy.check_url(text).is_err() {
        check.push(
            "/config/baseUrl",
            "This address is private or is a cloud metadata address. Use a public address.",
        );
    }
}

fn judge_config_value(config: &JudgeConfig) -> ApiResult<Value> {
    serde_json::to_value(config).map_err(|error| {
        tracing::error!(error = %error, "serialising a judge config failed");
        AppError::internal()
    })
}

fn check_fraction(check: &mut Validation, field: &str, value: f64) {
    if !(0.0..=1.0).contains(&value) {
        check.push(field, "Use a value between 0 and 1.");
    }
}

fn context_value(context: Option<Value>) -> ApiResult<Value> {
    match context.unwrap_or_else(|| Value::Array(Vec::new())) {
        Value::Array(values) => {
            if values.iter().any(|value| !value.is_string()) {
                return Err(AppError::field("/context", "Context is a list of strings."));
            }
            Ok(Value::Array(values))
        }
        _ => Err(AppError::field("/context", "Context is a list of strings.")),
    }
}

/// A stored assertion is checked exactly like one a suite save runs, so a bad template reference
/// or a script scorer never reaches the calibrate job. Field errors land on `/assertion/…`.
fn check_calibration_assertion(check: &mut Validation, value: &Value, allow_private: bool) {
    match serde_json::from_value::<hyperion_core::Assertion>(value.clone()) {
        Ok(assertion) => common::check_assertions_for_server(
            check,
            "/assertion",
            std::slice::from_ref(&assertion),
            allow_private,
        ),
        Err(_) => check.push("/assertion", "Use a hyperion assertion object."),
    }
}

/// Tool calls on an item are a list, like the
/// [`TargetOutput.tool_calls`](hyperion_core::TargetOutput) a run stores.
fn tool_calls_value(value: Value) -> ApiResult<Value> {
    if value.is_array() {
        Ok(value)
    } else {
        Err(AppError::field("/toolCalls", "Tool calls are a list."))
    }
}
